mod stream;
#[cfg(test)]
mod tests;

use crate::{
    Core, Gateway, Keep, Result, View, While,
    base::work::{Did, Every, Job, Next},
    components::webhooks::{
        self, ANSWERS, Answer, CONNECT, Connect, Delivery, Purpose, Relay, State, StreamEvent,
        Target, Trouble,
    },
    now_ms,
    shared::extension_http::ExtensionHttp,
};
use meh_link::api::background_jobs::{JobKey, JobKind};
use rand::RngExt as _;
use reqwest::StatusCode;
use std::{
    collections::{BTreeMap, BTreeSet},
    future::pending,
    pin::Pin,
    time::Duration,
};
use stream::EventStream;
use tokio::{
    task::JoinSet,
    time::{Instant, sleep_until, timeout},
};

const RUN_LIMIT: Duration = Duration::from_secs(365 * 24 * 60 * 60);
const SETTLES_AFTER: Duration = Duration::from_millis(100);
const READY_WITHIN: Duration = Duration::from_secs(30);
const DRAINED_FOR: Duration = Duration::from_secs(5);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(5 * 60);
const AFTER_REPLACED: Duration = Duration::from_secs(60);
const MOST_ANSWERS_AT_ONCE: usize = 16;

struct Connection {
    stream: EventStream,
    target: Target,
}

struct Failed {
    why: Trouble,
    retry_after: Option<Duration>,
}

type Opening = Pin<Box<dyn Future<Output = std::result::Result<Connection, Failed>> + Send>>;

pub(super) fn reserve(core: &mut Core, also: Option<Purpose>) -> Result<()> {
    let view = core.view();
    let Relay::SignedIn { host, .. } = webhooks::relay(&view) else {
        return Ok(());
    };
    let mut used = super::events::webhook_purposes(&view);
    used.extend(also);
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        webhooks::keep(step, &used, &host)
    })?;
    follow(&mut core.view());
    Ok(())
}

pub fn follow(view: &mut View) {
    let key = JobKey::new(JobKind::WebhookRelay, "");
    if !webhooks::aim(view) {
        view.work(|work| work.keep_only(JobKind::WebhookRelay, &BTreeSet::new()));
        if view.mine::<State>().is_connected() {
            view.mine_mut::<State>().rests();
        }
        return;
    }
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: RUN_LIMIT,
        is_shown: false,
    };
    view.work(|work| {
        work.want(job, |gateway, _| stay_connected(gateway));
        if work.joins(&key).is_none() {
            work.again(&key);
        }
    });
}

fn http(gateway: &Gateway, target: &Target) -> ExtensionHttp {
    let (id, host) = (target.extension.to_string(), target.host.clone());
    let signed_in_for = Some(target.signed_in_for.clone());
    ExtensionHttp::new(gateway.clone(), id, vec![host], signed_in_for)
}

async fn open(gateway: Gateway, target: Target) -> std::result::Result<Connection, Failed> {
    let keys = target.keys.values().cloned().collect();
    let asked = serde_json::to_vec(&Connect { keys }).expect("it's only text");
    let url = format!("https://{}{CONNECT}", target.host);
    let failed = |why: String| Failed {
        why: Trouble::Unreachable(why),
        retry_after: None,
    };
    let sent = http(&gateway, &target).post_to_resource(&url, asked).await;
    let response = sent.map_err(|error| failed(error.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        let after = response.headers().get("retry-after");
        let after = after.and_then(|its| its.to_str().ok()?.parse().ok());
        let why = format!("{} returned HTTP {}", target.host, status.as_u16());
        return Err(Failed {
            why: match status {
                StatusCode::FORBIDDEN => Trouble::Refused(why),
                _ => Trouble::Unreachable(why),
            },
            retry_after: after.map(Duration::from_secs),
        });
    }
    let mut stream = EventStream::new(response);
    let urls = match timeout(READY_WITHIN, stream.next()).await {
        Ok(Some(StreamEvent::Ready { urls })) => urls,
        _ => {
            return Err(failed(format!(
                "{} didn't accept the connection",
                target.host
            )));
        }
    };
    let hooks = format!("https://{}/", target.host);
    let are_ours = target.keys.values().zip(&urls).all(|(key, url)| {
        url.starts_with(&hooks) && url.ends_with(&format!("/{}", webhooks::address_of(key)))
    });
    if urls.len() != target.keys.len() || !are_ours {
        return Err(failed(format!("{} sent invalid addresses", target.host)));
    }
    let connected = gateway.with(|core| is_connected(core, &target, urls));
    connected.map_err(|error| failed(error.to_string()))?;
    Ok(Connection { stream, target })
}

fn is_connected(core: &mut Core, target: &Target, urls: Vec<String>) -> Result<()> {
    let urls: BTreeMap<_, _> = target.keys.keys().cloned().zip(urls).collect();
    let since_ms = core.view().mine::<State>().last_connected_ms();
    super::events::note_webhook_outage(core, since_ms)?;
    core.view().mine_mut::<State>().connected(urls);
    note_connected(core);
    super::events::schedule_webhook_renewals(&mut core.view());
    Ok(())
}

fn note_connected(core: &mut Core) {
    if !core.view().mine_mut::<State>().is_to_note(now_ms()) {
        return;
    }
    let noted = core.save(While::ItsTheGateway, Keep::Soon, webhooks::note_connected);
    if let Err(error) = noted {
        tracing::warn!("exception.message" = %error, "couldn't note that the webhook relay is connected");
    }
}

fn receive(core: &mut Core, delivery: &Delivery) -> Result<Option<Answer>> {
    let mut view = core.view();
    view.still_works()?;
    let state = view.mine_mut::<State>();
    if !delivery.has_valid_id() || !state.is_new(&delivery.id) {
        return Ok(None);
    }
    let answer = match state.whose(&delivery.address) {
        None => Answer::status(410),
        Some(Purpose::McpEvents { owner, account }) => {
            super::events::receive_webhook(core, owner, &account, delivery)?
        }
    };
    Ok(Some(answer))
}

async fn answer(gateway: Gateway, target: Target, delivery: Delivery) {
    let answer = match gateway.with(|core| receive(core, &delivery)) {
        Ok(Some(answer)) => answer,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't take a webhook");
            return;
        }
    };
    let url = format!("https://{}{ANSWERS}{}", target.host, delivery.id);
    let body = serde_json::to_vec(&answer).expect("it's only text");
    let sent = http(&gateway, &target).post_to_resource(&url, body).await;
    if let Err(error) = sent {
        tracing::warn!("exception.message" = %error, "couldn't answer a webhook");
    }
}

struct Retry {
    next: Duration,
}

impl Retry {
    fn new() -> Self {
        Self { next: FIRST_RETRY }
    }

    fn after(&mut self, asked: Option<Duration>) -> Instant {
        let wait = self.next.max(asked.unwrap_or_default()).min(LONGEST_RETRY);
        self.next = (self.next * 2).min(LONGEST_RETRY);
        Instant::now() + wait.mul_f64(1.0 + rand::rng().random::<f64>() / 4.0)
    }
}

async fn next_of(connection: &mut Option<Connection>) -> Option<StreamEvent> {
    match connection {
        Some(connection) => connection.stream.next().await,
        None => pending().await,
    }
}

async fn opened(opening: &mut Option<Opening>) -> std::result::Result<Connection, Failed> {
    match opening {
        Some(opening) => opening.await,
        None => pending().await,
    }
}

async fn is_time(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => pending().await,
    }
}

fn disconnected(gateway: &Gateway, why: Option<Trouble>) {
    gateway.with(|core| {
        let is_refused = matches!(why, Some(Trouble::Refused(_)));
        core.view().mine_mut::<State>().disconnected(why);
        if is_refused {
            super::events::follow(&mut core.view());
        }
    });
}

fn drop_unused(gateway: &Gateway) {
    if let Err(error) = gateway.with(|core| reserve(core, None)) {
        tracing::warn!("exception.message" = %error, "couldn't drop unused webhook addresses");
    }
}

async fn stay_connected(gateway: Gateway) -> Did {
    let mut targets = gateway.with(|core| core.view().mine::<State>().targets());
    let (mut live, mut old): (Option<Connection>, Option<Connection>) = (None, None);
    let mut old_ends: Option<Instant> = None;
    let mut opening: Option<Opening> = None;
    let mut opens_at = Some(Instant::now());
    let mut retry = Retry::new();
    let mut answers = JoinSet::new();
    targets.mark_unchanged();
    loop {
        tokio::select! {
            changed = targets.changed() => {
                let target = targets.borrow_and_update().clone();
                let Some(target) = target.filter(|_| changed.is_ok()) else {
                    disconnected(&gateway, None);
                    return Ok(Next::Never);
                };
                let is_another = |its: &Connection| {
                    (&its.target.host, &its.target.signed_in_for)
                        != (&target.host, &target.signed_in_for)
                };
                if live.as_ref().is_some_and(is_another) {
                    (live, old) = (None, None);
                    disconnected(&gateway, None);
                }
                (opening, retry) = (None, Retry::new());
                opens_at = Some(Instant::now() + SETTLES_AFTER);
            }
            () = is_time(opens_at), if opening.is_none() => {
                opens_at = None;
                drop_unused(&gateway);
                let target = targets.borrow().clone();
                if let Some(target) = target {
                    opening = Some(Box::pin(open(gateway.clone(), target)));
                }
            }
            connected = opened(&mut opening) => {
                opening = None;
                match connected {
                    Ok(connection) => {
                        old = live.replace(connection);
                        old_ends = Some(Instant::now() + DRAINED_FOR);
                    }
                    Err(Failed { why, retry_after }) => {
                        tracing::warn!(?why, "couldn't connect to the webhook relay");
                        opens_at = Some(retry.after(retry_after));
                        if matches!(why, Trouble::Refused(_)) {
                            live = None;
                        }
                        if live.is_none() {
                            disconnected(&gateway, Some(why));
                        }
                    }
                }
            }
            () = is_time(old_ends) => (old, old_ends) = (None, None),
            event = next_of(&mut old), if answers.len() < MOST_ANSWERS_AT_ONCE => match event {
                Some(StreamEvent::Delivery(delivery)) => {
                    let target = old.as_ref().expect("it said that").target.clone();
                    answers.spawn(answer(gateway.clone(), target, delivery));
                }
                Some(_) => {}
                None => old = None,
            },
            event = next_of(&mut live), if answers.len() < MOST_ANSWERS_AT_ONCE => match event {
                Some(StreamEvent::Delivery(delivery)) => {
                    let target = live.as_ref().expect("it said that").target.clone();
                    answers.spawn(answer(gateway.clone(), target, delivery));
                }
                Some(StreamEvent::Ping) => {
                    retry = Retry::new();
                    gateway.with(note_connected);
                }
                Some(StreamEvent::Reconnect) => {
                    opens_at = opens_at.or_else(|| Some(retry.after(None)));
                }
                Some(StreamEvent::Replaced) => {
                    live = None;
                    disconnected(&gateway, None);
                    opens_at = Some(Instant::now() + AFTER_REPLACED);
                }
                Some(StreamEvent::Ready { .. } | StreamEvent::Unknown) => {}
                None => {
                    live = None;
                    if opening.is_none() {
                        opens_at = opens_at.or_else(|| Some(retry.after(None)));
                    }
                    disconnected(&gateway, None);
                }
            },
            Some(_) = answers.join_next() => {}
        }
    }
}
