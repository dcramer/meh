use super::{
    destination::{Sender, Trouble},
    goes_to, store,
    turn::{About, Queued, Turn, told_by_response},
    user_id, user_name,
    wire::Packer,
};
use crate::{
    Gateway, Keep, View, While,
    base::work::{Did, Failed, Next, Then},
    now_ms,
    shared::{api::Reached, streams::passes},
};
use axum::body::to_bytes;
use meh_link::{
    api::{
        GatewayRequest,
        files::{Had, Wanted},
        gateway_rpc,
        usage::TurnUsed,
    },
    rpc::{RpcError, RpcErrorKind, RpcRequest, read},
};
use meh_proto::{
    content::{Block, Data},
    event::{CheckedOut, Event, EventKind},
    id::{BlobId, DeviceId},
    thread::ThreadTarget,
};
use std::{borrow::Cow, collections::BTreeSet, time::Duration};

const AT_ONCE: usize = 50;
const EVENTS: usize = 500;
const TEXT_BYTES: usize = 32 * 1024 * 1024;
const OLDER_TURNS: usize = 5;
const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);
const ASKS_AGAIN_AFTER_MS: u64 = 10 * 60 * 1000;
const LOOKS_AGAIN_AFTER_MS: u64 = 1000;
const KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

enum Unread {
    Silent,
    Gone,
}

enum Unsent {
    GoesElsewhere,
    NotYet,
    Unread(Unread),
    Trouble(Trouble),
}

impl std::convert::From<Unread> for Unsent {
    fn from(why: Unread) -> Self {
        Self::Unread(why)
    }
}

impl std::convert::From<Trouble> for Unsent {
    fn from(trouble: Trouble) -> Self {
        Self::Trouble(trouble)
    }
}

struct Ready {
    worker: DeviceId,
    device: String,
    about: About,
    is_a_chat: bool,
    sender: Result<Sender, Trouble>,
}

pub(super) async fn send(gateway: Gateway) -> Did {
    let batch = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let before = step.now_ms().saturating_sub(KEPT_MS);
            let forgotten = store::forget_before(step.tx(), before)?;
            if forgotten > 0 {
                tracing::warn!(forgotten, "some turns were never sent");
            }
            Ok(())
        })?;
        let view = core.view();
        let Some(to) = goes_to(&view.index().state) else {
            return Ok(None);
        };
        let turns = view.read(|db| store::all_for(db, &to))?;
        crate::Result::Ok(Some((to, turns)))
    })?;
    let Some((to, turns)) = batch else {
        return Ok(Next::Usual);
    };
    let mut silent = BTreeSet::new();
    let mut has_more_soon = false;
    let mut refused = None;
    let mut sent = 0;
    for used in turns {
        if sent == AT_ONCE {
            return Ok(Next::At(now_ms()));
        }
        let ready = gateway.with(|core| {
            let view = core.view();
            still_goes(&view, &to).then(|| ready(&view, &used))
        });
        let Some(ready) = ready else {
            return Ok(Next::At(now_ms()));
        };
        let Some(ready) = ready.filter(|its| !silent.contains(&its.worker)) else {
            continue;
        };
        match send_one(&gateway, &to, &ready).await {
            Ok(()) => {}
            Err(Unsent::GoesElsewhere) => return Ok(Next::At(now_ms())),
            Err(Unsent::NotYet) => {
                has_more_soon = true;
                continue;
            }
            Err(Unsent::Unread(Unread::Gone)) => {}
            Err(Unsent::Unread(Unread::Silent)) => {
                silent.insert(ready.worker);
                continue;
            }
            Err(Unsent::Trouble(trouble @ Trouble::WithThis(_))) => refused = Some(trouble),
            Err(Unsent::Trouble(trouble)) => return Err(trouble.into()),
        }
        sent += 1;
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                Ok(store::is_done(step.tx(), used.thread, used.seq)?)
            })
        })?;
    }
    let next = match silent.is_empty() {
        _ if has_more_soon => Next::At(now_ms() + LOOKS_AGAIN_AFTER_MS),
        false => Next::At(now_ms() + ASKS_AGAIN_AFTER_MS),
        true => Next::Usual,
    };
    match refused {
        None => Ok(next),
        Some(refused) => Err(Failed {
            then: Then::Next(next),
            ..refused.into()
        }),
    }
}

fn still_goes(view: &View, to: &str) -> bool {
    view.is_the_gateway() && goes_to(&view.index().state).as_deref() == Some(to)
}

fn ready(view: &View, used: &TurnUsed) -> Option<Ready> {
    let index = view.index();
    let listed = index.threads.get(&used.thread)?;
    let worker = listed.worker;
    if !view.is_linked(worker) {
        return None;
    }
    let state = &index.state;
    let profile = state.profiles.get(&used.profile);
    let harness = profile.map(|profile| profile.harness);
    Some(Ready {
        worker,
        device: state.device_name(worker),
        about: About {
            used: used.clone(),
            agent: harness.map_or("", |harness| harness.name()),
            provider: harness.map_or("", |harness| harness.provider()),
            project: match used.target {
                ThreadTarget::Project(_) | ThreadTarget::Chat(_) => {
                    state.target_name(used.target).map(Cow::into_owned)
                }
                ThreadTarget::Space(_) => None,
            },
            title: listed.summary.title.clone(),
            user_id: user_id(view),
            user_name: user_name(view),
        },
        is_a_chat: used.target.is_chat(),
        sender: Sender::now(view)?,
    })
}

struct Reader<'a> {
    gateway: &'a Gateway,
    worker: DeviceId,
}

fn unread(why: RpcError) -> Unread {
    match why.kind {
        RpcErrorKind::NoThread | RpcErrorKind::Gone => Unread::Gone,
        _ => {
            tracing::warn!("exception.message" = %why, "couldn't read a turn to send");
            Unread::Silent
        }
    }
}

impl Reader<'_> {
    async fn asks<R: RpcRequest + Into<GatewayRequest>>(
        &self,
        what: R,
    ) -> Result<R::Reply, Unread> {
        let reached = self
            .gateway
            .reaches(None, self.worker, what.into(), ANSWERS_WITHIN);
        let answer = match reached.await {
            Reached::Not | Reached::Lost => return Err(Unread::Silent),
            Reached::Answered(answer) => answer.map_err(RpcError::from),
        };
        answer.and_then(read::<R>).map_err(unread)
    }

    async fn whole(&self, used: &TurnUsed, event: &mut Event) -> Result<(), Unread> {
        let (EventKind::UserMessage { content, .. }
        | EventKind::MessageEdited { content, .. }
        | EventKind::AgentMessage { content, .. }
        | EventKind::Replied { content, .. }
        | EventKind::Shown { content, .. }) = &mut event.kind
        else {
            let EventKind::Step(step) = &mut event.kind else {
                return Ok(());
            };
            return self.texts(used, &mut step.result).await;
        };
        self.texts(used, content).await
    }

    async fn texts(&self, used: &TurnUsed, content: &mut [Block]) -> Result<(), Unread> {
        for block in content {
            let Block::Resource { data, .. } = block else {
                continue;
            };
            if let Data::Blob { id, text: true, .. } = data {
                *data = Data::Text(self.text(used, *id).await?);
            }
        }
        Ok(())
    }

    async fn text(&self, used: &TurnUsed, blob: BlobId) -> Result<String, Unread> {
        let thread = used.thread;
        let wanted = Wanted::Attached { thread, blob };
        let sent = passes(self.gateway, None, self.worker, wanted, Had::default()).await;
        let (_, body) = match sent.map_err(|why| unread(why.into())) {
            Ok(sent) => sent,
            Err(Unread::Gone) => return Ok(String::new()),
            Err(Unread::Silent) => return Err(Unread::Silent),
        };
        let bytes = to_bytes(body, TEXT_BYTES).await;
        let bytes = bytes.map_err(|_| Unread::Silent)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn older(&self, used: &TurnUsed, first: u64) -> Result<Queued, Unread> {
        let (thread, mut first) = (used.thread, first);
        let mut queued = Queued::default();
        for _ in 0..OLDER_TURNS {
            let at = first.saturating_sub(1);
            if at == 0 {
                break;
            }
            let Some(turn) = self.asks(gateway_rpc::Turn { thread, at }).await? else {
                break;
            };
            let mut older = Queued::default();
            for mut event in turn.events {
                self.whole(used, &mut event).await?;
                older.hears(&event);
            }
            queued.is_older(older);
            first = turn.first;
        }
        Ok(queued)
    }
}

fn may_still_hear_where_it_ended(used: &TurnUsed, checked_out: Option<&[CheckedOut]>) -> bool {
    let is_soon = now_ms().abs_diff(used.ended_ms) < CheckedOut::KNOWN_WITHIN_MS;
    let is_known = |all: &[CheckedOut]| all.iter().any(|found| found.at == used.seq);
    is_soon && checked_out.is_some_and(|all| !is_known(all))
}

async fn send_one(gateway: &Gateway, to: &str, ready: &Ready) -> Result<(), Unsent> {
    let Ready {
        worker,
        device,
        about,
        is_a_chat,
        sender,
    } = ready;
    let sender = match sender {
        Ok(sender) => sender,
        Err(trouble) => return Err(trouble.clone().into()),
    };
    let reader = Reader {
        gateway,
        worker: *worker,
    };
    let used = &about.used;
    let (thread, at) = (used.thread, used.seq);
    let turn = reader.asks(gateway_rpc::Turn { thread, at }).await?;
    let turn = turn.ok_or(Unread::Gone)?;
    if !is_a_chat && may_still_hear_where_it_ended(used, turn.checked_out.as_deref()) {
        return Err(Unsent::NotYet);
    }
    let first = turn.first;
    let told = told_by_response(&turn.events);
    let checked_out = turn.checked_out.unwrap_or_default();
    let mut packer = Packer::new(sender.dialect, device);
    let mut turn = Turn::new(about.clone(), first, told);
    let mut has_looked_back = false;
    let mut after = first - 1;
    let mut refused = None;
    while after < used.seq {
        let page = gateway_rpc::Read {
            thread,
            after,
            limit: EVENTS,
            brief: false,
        };
        let page = reader.asks(page).await?;
        let Some(last) = page.last().map(|event| event.seq) else {
            break;
        };
        after = last;
        for mut event in page.into_iter().filter(|event| event.seq <= used.seq) {
            if !has_looked_back && turn.queued().lacks(&event) {
                has_looked_back = true;
                let older = reader.older(used, first).await?;
                turn.queued().is_older(older);
            }
            reader.whole(used, &mut event).await?;
            turn.saw(&event);
        }
        for pack in packer.takes(turn.done()) {
            post(gateway, to, sender, pack, &mut refused).await?;
        }
    }
    turn.was_between(&checked_out);
    let packs = packer.takes(turn.ends()).into_iter();
    for pack in packs.chain(packer.packs()) {
        post(gateway, to, sender, pack, &mut refused).await?;
    }
    refused.map_or(Ok(()), |trouble| Err(Unsent::Trouble(trouble)))
}

async fn post(
    gateway: &Gateway,
    to: &str,
    sender: &Sender,
    pack: Vec<u8>,
    refused: &mut Option<Trouble>,
) -> Result<(), Unsent> {
    if !gateway.with(|core| still_goes(&core.view(), to)) {
        return Err(Unsent::GoesElsewhere);
    }
    match sender.post(pack).await {
        Err(trouble @ Trouble::WithThis(_)) => {
            tracing::warn!(?trouble, "a part of a turn was refused");
            *refused = Some(trouble);
            Ok(())
        }
        did => Ok(did?),
    }
}
