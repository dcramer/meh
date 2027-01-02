use super::polling::{self, LeasedPage, Received};
use crate::{
    Core, Gateway, Result, View,
    base::work::{Did, Every, Job, Next},
    components::{
        connectors,
        events::{
            self, EndedWebhook, LEASE_MS, Leased, Poll, SECRET_PREFIX, State, Subscribed,
            WebhookNews, WebhookSignature, secret_text,
        },
        webhooks::{self, Answer, Delivery, Purpose, Relay, Trouble},
    },
    now_ms,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_daemon_common::mcp::{
    Hidden, Refusal,
    events::{
        EventDescriptor, NOT_FOUND, PollResult, SubscribeRequest, UnsubscribeRequest,
        WebhookMessage,
    },
};
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    rpc::RpcError,
    shared::ToolOwner,
};
use meh_proto::id::{EventSubscriptionId, ThreadId};
use serde_json::json;
use std::{collections::BTreeSet, time::Duration};
use tokio::time::timeout;

const UNSUBSCRIBE_LIMIT: Duration = Duration::from_secs(10 * 60);
const CONNECTED_WITHIN: Duration = Duration::from_secs(20);
const SUBSCRIBE_LIMIT_MS: u64 = 2 * 60 * 1000;
const OFFLINE_AFTER_MS: u64 = 60 * 1000;
const NOT_SAVED_YET_S: u32 = 5;
const UNKNOWN_ACCOUNT_S: u32 = 30;
const THREAD_TAG_BYTES: usize = 12;
const NO_RELAY: &str = "this event requires a webhook relay extension, but none is turned on";
const SIGNED_OUT: &str = "meh is signed out of the webhook relay extension";
const REFUSED: &str = "the webhook relay denied access to the account meh is signed in with";
const NOT_CONNECTED: &str = "meh couldn't connect to the webhook relay. Try again later";

#[derive(Clone)]
pub(super) struct Callback {
    url: String,
    secret: String,
}

pub(super) enum CallbackState {
    Ready(Callback),
    Connecting,
    Unavailable(&'static str),
}

pub(super) fn needs_webhooks(event: &EventDescriptor) -> bool {
    event.has_webhooks() && !event.can_be_polled()
}

pub(super) fn unavailable(view: &View) -> Option<&'static str> {
    match webhooks::relay(view) {
        Relay::Missing => Some(NO_RELAY),
        Relay::SignedOut(_) => Some(SIGNED_OUT),
        Relay::SignedIn { .. } => match view.mine::<webhooks::State>().trouble() {
            Some(Trouble::Refused(_)) => Some(REFUSED),
            Some(Trouble::Unreachable(_)) | None => None,
        },
    }
}

fn purpose_of(owner: ToolOwner, account: &str) -> Purpose {
    Purpose::McpEvents {
        owner,
        account: account.to_owned(),
    }
}

fn secret_of(view: &View, purpose: &Purpose, subscribed: &Subscribed) -> Option<[u8; 32]> {
    let about = json!([subscribed.name, subscribed.arguments, subscribed.thread]).to_string();
    let state = view.mine::<webhooks::State>();
    state.signing_key(purpose, &about)
}

fn url_of(view: &View, purpose: &Purpose, thread: Option<ThreadId>) -> Option<String> {
    let state = view.mine::<webhooks::State>();
    let url = state.url(purpose)?;
    let Some(thread) = thread else {
        return Some(url.to_owned());
    };
    let tag = state.signing_key(purpose, &format!("thread/{thread}"))?;
    let tag = URL_SAFE_NO_PAD.encode(&tag[..THREAD_TAG_BYTES]);
    Some(format!("{url}?subscriber={tag}"))
}

fn callback(view: &View, purpose: &Purpose, subscribed: &Subscribed) -> CallbackState {
    if let Some(why) = unavailable(view) {
        return CallbackState::Unavailable(why);
    }
    let url = url_of(view, purpose, subscribed.thread);
    match url.zip(secret_of(view, purpose, subscribed)) {
        Some((url, secret)) => CallbackState::Ready(Callback {
            url,
            secret: secret_text(&secret),
        }),
        None => CallbackState::Connecting,
    }
}

impl Callback {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn reserve(
        core: &mut Core,
        subscribed: &Subscribed,
        account: &str,
    ) -> Result<CallbackState> {
        let purpose = purpose_of(subscribed.owner, account);
        crate::workflows::webhooks::reserve(core, Some(purpose.clone()))?;
        Ok(callback(&core.view(), &purpose, subscribed))
    }

    fn redacted(&self, why: Refusal) -> Refusal {
        let key = self.secret.trim_start_matches(SECRET_PREFIX);
        let hook = self.url.split('?').next().unwrap_or_default();
        let address = hook.rsplit('/').next().unwrap_or_default();
        let hidden = [&self.secret, key, &self.url, hook, address].map(str::to_owned);
        let hidden = Hidden::new(&hidden, None);
        Refusal {
            message: hidden.out_of(&why.message),
            ..why
        }
    }

    pub async fn connect(
        gateway: &Gateway,
        subscribed: &Subscribed,
        account: &str,
    ) -> Result<Self> {
        let mut connections =
            gateway.with(|core| core.view().mine::<webhooks::State>().connections());
        let mut state = gateway.with(|core| Self::reserve(core, subscribed, account))?;
        let purpose = purpose_of(subscribed.owner, account);
        let connects = async {
            loop {
                match state {
                    CallbackState::Ready(callback) => return Ok(callback),
                    CallbackState::Unavailable(why) => return Err(why),
                    CallbackState::Connecting => {}
                }
                connections.changed().await.map_err(|_| NOT_CONNECTED)?;
                state = gateway.with(|core| callback(&core.view(), &purpose, subscribed));
            }
        };
        let connected = timeout(CONNECTED_WITHIN, connects).await;
        let connected = connected.unwrap_or(Err(NOT_CONNECTED));
        Ok(connected.map_err(RpcError::from)?)
    }
}

pub(super) fn has_changed(view: &View, id: EventSubscriptionId) -> bool {
    let book = events::of(view);
    let its = book.subscriptions.get(&id);
    let Some(its) = its.filter(|_| book.is_by_webhook(id)) else {
        return false;
    };
    if unavailable(view).is_some() {
        return book.is_requested(id, now_ms());
    }
    let progress = &its.progress;
    let webhook = progress.webhook.as_ref();
    if webhook.is_some_and(|its| its.was_unavailable) {
        return true;
    }
    if progress.failures > 0 || progress.polled_ms.is_none() {
        return false;
    }
    let Ok(account) = connectors::event_account(view, its.owner) else {
        return false;
    };
    let now = url_of(view, &purpose_of(its.owner, &account), its.thread);
    let leased = book.webhook_url(id);
    account != progress.account || (now.is_some() && leased.is_some() && now.as_deref() != leased)
}

async fn unsubscribe(gateway: &Gateway, ended: EndedWebhook) -> bool {
    let EndedWebhook {
        subscribed,
        parent,
        url,
    } = ended;
    let asked = UnsubscribeRequest {
        name: subscribed.name,
        arguments: subscribed.arguments,
        url,
    };
    let ended = connectors::unsubscribe_from_event(
        gateway,
        subscribed.owner,
        (subscribed.thread, parent),
        &asked,
    )
    .await;
    let Err(why) = ended else { return true };
    tracing::debug!("exception.message" = %why.message, "couldn't end a connector's webhooks");
    why.code == NOT_FOUND
}

pub(super) async fn subscribe(
    gateway: &Gateway,
    poll: &Poll,
    callback: &Callback,
) -> std::result::Result<LeasedPage, Refusal> {
    let subscribed = poll.asked();
    let unsubscribing = gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        let until_ms = now_ms() + SUBSCRIBE_LIMIT_MS;
        state.begin_subscribe(subscribed.clone(), poll.account.clone(), until_ms);
        state.unsubscribing()
    });
    drop(unsubscribing.lock().await);
    let couldnt_replay = match poll.ends_url.clone() {
        Some(url) => {
            let is_the_same = url == callback.url;
            let ended = EndedWebhook {
                subscribed,
                parent: None,
                url,
            };
            !unsubscribe(gateway, ended).await && is_the_same
        }
        None => false,
    };
    let asked = SubscribeRequest {
        name: poll.name.clone(),
        arguments: poll.arguments.clone(),
        url: callback.url.clone(),
        secret: callback.secret.clone(),
        cursor: poll.cursor.clone(),
        ttl_ms: LEASE_MS,
    };
    let lease = connectors::subscribe_to_event(gateway, poll.owner, poll.thread, &asked).await;
    let lease = lease.map_err(|why| callback.redacted(why));
    lease.map(|lease| {
        let page = PollResult {
            cursor: lease.cursor,
            truncated: lease.is_truncated,
            ..PollResult::default()
        };
        let leased = Leased {
            url: callback.url.clone(),
            expires_ms: lease.expires_ms,
            failing_since_ms: lease.failing_since_ms,
            couldnt_replay,
        };
        (page, Some(leased))
    })
}

pub(super) fn end_subscribe(core: &mut Core, subscribed: &Subscribed, url: Option<String>) {
    let mut view = core.view();
    let state = view.mine_mut::<State>();
    state.end_subscribe(subscribed);
    if let Some(url) = url {
        state.webhook_ended(EndedWebhook {
            subscribed: subscribed.clone(),
            parent: None,
            url,
        });
        schedule_unsubscribes(&mut view);
    }
}

pub(super) fn unsubscribe_key() -> JobKey {
    JobKey::new(JobKind::EventPolls, "unsubscribe")
}

pub fn schedule_unsubscribes(view: &mut View) {
    if !view.mine::<State>().has_ended_webhooks() {
        return;
    }
    let key = unsubscribe_key();
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: UNSUBSCRIBE_LIMIT,
        is_shown: false,
    };
    view.work(|work| {
        work.want(job, |gateway, _| unsubscribe_ended(gateway));
        work.again(&key);
    });
}

pub(in crate::workflows) async fn unsubscribe_ended(gateway: Gateway) -> Did {
    let unsubscribing = gateway.with(|core| core.view().mine::<State>().unsubscribing());
    loop {
        let _held = unsubscribing.lock().await;
        let ended = gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<State>().next_ended_webhook(now_ms())
        });
        let Some(ended) = ended else {
            return Ok(Next::Never);
        };
        unsubscribe(&gateway, ended).await;
    }
}

pub fn webhook_purposes(view: &View) -> BTreeSet<Purpose> {
    let (state, now_ms) = (view.mine::<State>(), now_ms());
    let book = state.book();
    let all = book.subscriptions.iter();
    let used = all.filter(|(id, _)| {
        let goes_on = book.is_active(**id, now_ms) || book.is_automatic(**id);
        book.is_by_webhook(**id) && goes_on
    });
    let used = used.map(|(_, its)| {
        let account = connectors::event_account(view, its.owner);
        purpose_of(
            its.owner,
            &account.unwrap_or_else(|_| its.progress.account.clone()),
        )
    });
    let subscribing = state.subscribing(now_ms);
    let subscribing = subscribing.map(|(its, account)| purpose_of(its.owner, account));
    used.chain(subscribing).collect()
}

pub fn note_webhook_outage(core: &mut Core, since_ms: Option<u64>) -> Result<()> {
    let now_ms = now_ms();
    match since_ms.is_none_or(|at| now_ms > at + OFFLINE_AFTER_MS) {
        true => polling::edit(core, |book| book.has_reconnected(since_ms, now_ms)),
        false => Ok(()),
    }
}

pub fn schedule_webhook_renewals(view: &mut View) {
    let book = events::of(view);
    let all = book.subscriptions.keys().copied();
    let by_webhook: Vec<_> = all.filter(|id| book.is_by_webhook(*id)).collect();
    for id in by_webhook {
        polling::schedule(view, id);
    }
}

fn receives_webhooks(view: &View, owner: ToolOwner) -> bool {
    let state = view.mine::<State>();
    let book = state.book();
    let mut all = book.subscriptions.iter();
    all.any(|(id, its)| its.owner == owner && book.is_by_webhook(*id))
        || state
            .subscribing(now_ms())
            .any(|(its, _)| its.owner == owner)
}

fn signed_for(
    view: &View,
    purpose: &Purpose,
    (owner, account): (ToolOwner, &str),
    signature: &WebhookSignature,
    body: &[u8],
) -> Option<(Option<EventSubscriptionId>, Subscribed)> {
    let state = view.mine::<State>();
    let book = state.book();
    let all = book.subscriptions.iter();
    let known = all.filter(|(id, its)| its.owner == owner && book.is_by_webhook(**id));
    let known = known.map(|(id, its)| {
        let is_leased = its.progress.account == account && its.progress.polled_ms.is_some();
        (is_leased.then_some(*id), its.asked())
    });
    let subscribing = state.subscribing(now_ms());
    let subscribing = subscribing.filter(|(its, by)| its.owner == owner && *by == account);
    let subscribing = subscribing.map(|(its, _)| (None, its.clone()));
    known.chain(subscribing).find(|(_, subscribed)| {
        let secret = secret_of(view, purpose, subscribed);
        secret.is_some_and(|secret| signature.is_by(&secret, body))
    })
}

pub fn receive_webhook(
    core: &mut Core,
    owner: ToolOwner,
    account: &str,
    delivery: &Delivery,
) -> Result<Answer> {
    if delivery.method != "POST" {
        return Ok(Answer::status(405));
    }
    let now_ms = now_ms();
    let Some(signature) = WebhookSignature::read(|name| delivery.header(name), now_ms) else {
        return Ok(Answer::status(401));
    };
    let (view, purpose, body) = (core.view(), purpose_of(owner, account), &delivery.body);
    let signed = signed_for(&view, &purpose, (owner, account), &signature, body);
    let Some((id, subscribed)) = signed else {
        return Ok(Answer::status(match receives_webhooks(&view, owner) {
            true => 401,
            false => 410,
        }));
    };
    match connectors::event_account(&view, owner) {
        Ok(now) if now == account => {}
        Ok(_) => return Ok(Answer::status(410)),
        Err(_) => return Ok(Answer::retry_in(UNKNOWN_ACCOUNT_S)),
    }
    let (event, cursor) = match WebhookMessage::read(body) {
        Err(_) => return Ok(Answer::status(400)),
        Ok(WebhookMessage::Verification { challenge }) => {
            return Ok(Answer::json(200, &json!({"challenge": challenge})));
        }
        Ok(WebhookMessage::Unknown) => return Ok(Answer::status(200)),
        Ok(WebhookMessage::Terminated) => {
            let mut subscribing = view.mine::<State>().subscribing(now_ms);
            if subscribing.any(|(its, _)| *its == subscribed) {
                return Ok(Answer::retry_in(NOT_SAVED_YET_S));
            }
            drop(subscribing);
            if let Some(id) = id {
                polling::edit(core, |book| book.is_terminated(id, now_ms))?;
                polling::schedule(&mut core.view(), id);
            }
            return Ok(Answer::status(200));
        }
        Ok(WebhookMessage::Event { event, cursor }) => (Some(event), cursor),
        Ok(WebhookMessage::Gap { cursor }) => (None, cursor),
    };
    let Some(id) = id else {
        return Ok(Answer::retry_in(NOT_SAVED_YET_S));
    };
    let news = WebhookNews {
        message: signature.id.to_owned(),
        event,
        cursor,
    };
    polling::save_received(core, id, &subscribed, Received::Webhook(news))?;
    Ok(Answer::status(200))
}
