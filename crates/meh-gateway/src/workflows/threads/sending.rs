use super::{archiving::comes_back_for, changing::changes_there, delivering};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{
        github::{note_click, note_panel},
        threads::{self, MessageAuthor, NewQueuedMessage, PAGE, list_events},
    },
    log_error, now_ms,
    shared::{
        access::Caller,
        api::{
            LINKS_AGAIN_WITHIN, Reached, comes_back, isnt_expired, may_go_on, tells, where_it_runs,
            words,
        },
        devices::is_up_to_date,
    },
    workflows::{devices::COMES_BACK_WITHIN, permissions},
};
use meh_daemon_common::{
    blob_extraction::extract,
    thread_validation::{ThreadValidationError, parse_goal_action, validate_message},
};
use meh_link::{
    api::{
        GatewayRequest, Index, PutAway, ThreadCommand,
        file_transfer::FileBundle,
        gateway_rpc, thread_rpc,
        threads::{
            AsksAThread, BeginEdit, EditMessage, LeaveEdit, ListEvents, RemoveMessage, SendMessage,
            SendPaused, UsePanel,
        },
    },
    byte_size::MB,
    rpc::{RpcError, RpcErrorKind, read},
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind, ReplyTo, Sender},
    goal::{self, GoalCommand},
    id::{DeviceId, MessageId, ThreadId},
    ui::Shown,
};
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};
use tokio::time::Instant;

pub const GIVES_UP_AFTER: Duration = Duration::from_secs(15 * 60);
const FITS_IN_THAT_BYTES: u64 = 256 * MB;

pub struct Passed {
    pub answer: Result<Value>,
    pub may_have_arrived: bool,
}

pub fn is_restarting(view: &View, device: DeviceId) -> bool {
    let info = view.index().workers.get(&device);
    info.is_some_and(|info| info.update.is_restarting)
}

pub fn hears_once(view: &View, device: DeviceId) -> bool {
    let info = view.index().workers.get(&device);
    info.is_some_and(|info| info.threads.hears_once)
}

pub fn knows_edits(view: &View, device: DeviceId) -> bool {
    let info = view.index().workers.get(&device);
    info.is_some_and(|info| info.threads.knows_edits)
}

pub fn streams_files(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.threads.streams_files)
}

pub fn starts_in_others(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.threads.starts_in_others)
}

pub fn may_get(index: &Index, device: DeviceId, parcel: Option<&FileBundle>) -> Result<()> {
    if parcel.is_none() || streams_files(index, device) {
        return Ok(());
    }
    let name = index.state.device_name(device);
    let why = format!("{name} needs an update before it can get files");
    Err(RpcError::new(RpcErrorKind::TooOld, why).into())
}

pub fn can_run_goal_command(
    index: &Index,
    device: DeviceId,
    content: &[Block],
    sender: Option<&Sender>,
) -> std::result::Result<(), RpcError> {
    let command = goal::command_in(content).filter(|_| sender.is_none());
    let can = index.workers.get(&device).map(|info| &info.threads);
    let (is_able, what) = match command {
        None => return Ok(()),
        Some(GoalCommand::Empty) => return Err(ThreadValidationError::MissingGoal.into()),
        Some(GoalCommand::Set(_)) => (
            can.is_none_or(|can| can.keeps_goals),
            "keep a goal".to_owned(),
        ),
        Some(GoalCommand::Act(action)) => (
            can.is_none_or(|can| match goal::is_read_by_0_4_0(content) {
                true => can.runs_goal_actions,
                false => can.pauses_goals,
            }),
            format!("{} a goal this way", action.word()),
        ),
    };
    if is_able {
        return Ok(());
    }
    let name = index.state.device_name(device);
    let why = format!("{name} needs an update before it can {what}");
    Err(RpcError::new(RpcErrorKind::Other, why))
}

pub fn check_reply(
    index: &Index,
    device: DeviceId,
    reply_to: &mut Option<ReplyTo>,
) -> std::result::Result<(), RpcError> {
    let Some(reply) = reply_to.as_ref() else {
        return Ok(());
    };
    let can = index.workers.get(&device).map(|info| &info.threads);
    if can.is_none_or(|can| can.knows_replies) {
        return Ok(());
    }
    if reply.is_open_only {
        *reply_to = None;
        return Ok(());
    }
    let name = index.state.device_name(device);
    let why = format!("{name} needs an update before it can reply to a message");
    Err(RpcError::new(RpcErrorKind::TooOld, why))
}

fn can_act_on_goal(
    index: &Index,
    thread: ThreadId,
    content: &[Block],
    sender: Option<&Sender>,
) -> std::result::Result<(), RpcError> {
    let action = parse_goal_action(content, sender.is_none())?;
    let listed = index.threads.get(&thread);
    let is_archived = listed.is_some_and(|its| its.summary.archived.is_some());
    match action.filter(|_| is_archived) {
        Some(action) => Err(ThreadValidationError::NoGoalTo(action).into()),
        None => Ok(()),
    }
}

pub fn long_enough_for(parcel: Option<&FileBundle>) -> Duration {
    let size = parcel.map_or(0, FileBundle::size);
    let more = size.div_ceil(FITS_IN_THAT_BYTES).max(1);
    GIVES_UP_AFTER.saturating_mul(u32::try_from(more).unwrap_or(u32::MAX))
}

pub async fn passes_once_its_back(
    gateway: &Gateway,
    by: Option<DeviceId>,
    device: DeviceId,
    what: GatewayRequest,
    within: Duration,
    is_safe_twice: impl Fn(&View) -> bool,
) -> Passed {
    let gives_up = Instant::now() + within;
    let mut may_have_arrived = false;
    loop {
        let restarts = |view: &View| is_restarting(view, device);
        comes_back(gateway, COMES_BACK_WITHIN, restarts).await;
        let reached = gateway.reaches(by, device, what.clone(), within);
        match reached.await {
            Reached::Not => {}
            Reached::Lost => {
                may_have_arrived = true;
                let is_gone = |view: &View| {
                    let is_away = !restarts(view) && !view.is_linked(device);
                    is_safe_twice(view) && is_away
                };
                comes_back(gateway, LINKS_AGAIN_WITHIN, is_gone).await;
            }
            Reached::Answered(answer) => {
                may_have_arrived = true;
                if answer.is_err() && gateway.with(|core| restarts(&core.view())) {
                    continue;
                }
                return Passed {
                    answer,
                    may_have_arrived,
                };
            }
        }
        let gave_up = gateway.with(|core| {
            let view = core.view();
            let is_away = !restarts(&view) && !view.is_linked(device);
            let may_try_again = !may_have_arrived || is_safe_twice(&view) || restarts(&view);
            let goes_on = !is_away && may_try_again && Instant::now() < gives_up;
            (!goes_on).then(|| view.index().state.device_name(device))
        });
        if let Some(name) = gave_up {
            let why = match may_have_arrived {
                true => GatewayError::CutOff(name),
                false => GatewayError::Offline(name),
            };
            return Passed {
                answer: Err(why),
                may_have_arrived,
            };
        }
    }
}

pub async fn passes_if_its_there(
    gateway: &Gateway,
    by: Option<DeviceId>,
    device: DeviceId,
    what: GatewayRequest,
    within: Duration,
) -> Passed {
    let reached = gateway.reaches(by, device, what, within).await;
    let (name, restarts) = gateway.with(|core| {
        let view = core.view();
        let name = view.index().state.device_name(device);
        (name, is_restarting(&view, device))
    });
    let (answer, may_have_arrived) = match reached {
        Reached::Not => (Err(GatewayError::Offline(name)), false),
        Reached::Answered(answer) if answer.is_ok() || !restarts => (answer, true),
        Reached::Lost | Reached::Answered(_) => (Err(GatewayError::CutOff(name)), true),
    };
    Passed {
        answer,
        may_have_arrived,
    }
}

async fn is_settled_already(
    gateway: &Gateway,
    writer: &Caller,
    thread: ThreadId,
    message: MessageId,
    seen: u64,
) -> Result<bool> {
    let mut since = vec![];
    let mut after = seen;
    loop {
        let asked = ListEvents {
            thread,
            after,
            limit: Some(PAGE),
            whole: false,
            widgets: false,
        };
        let page = list_events(gateway.clone(), writer.clone(), asked).await?;
        let Some(last) = page.items.last() else { break };
        after = last.seq;
        since.extend(page.items);
    }
    let is_it =
        |event: &Event| matches!(&event.kind, EventKind::UserMessage { id, .. } if *id == message);
    if since.iter().any(is_it) {
        return Ok(true);
    }
    let summary = gateway.with(|core| {
        let view = core.view();
        let its = view.index().threads.get(&thread);
        its.map(|its| its.summary.clone())
    });
    let still_asks = |kind: &EventKind| summary.as_ref().is_some_and(|its| its.still_asks(kind));
    match meh_thread::check_stale(&since, writer.device(), &BTreeSet::new(), still_asks) {
        Some(why) => Err(RpcError::from(ThreadValidationError::TooLate(why)).into()),
        None => Ok(false),
    }
}

async fn waits_its_turn(gateway: &Gateway, message: MessageId) -> tokio::sync::OwnedMutexGuard<()> {
    let sending = gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<threads::State>().sending.get(message)
    });
    sending.lock_owned().await
}

pub fn notes(
    gateway: &Gateway,
    by: &Caller,
    device: DeviceId,
    what: &GatewayRequest,
) -> Result<()> {
    gateway.with(|core| {
        let words = words(core.view().index(), device, what);
        core.act(by, Keep::Soon, |step| {
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            Ok(())
        })
    })
}

pub(super) async fn sends(
    gateway: &Gateway,
    by: Option<&Caller>,
    thread: ThreadId,
    sent: &Sent,
    parcel: Option<FileBundle>,
) -> Result<Option<PutAway>> {
    let (device, hears_it_once) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        Result::Ok((device, hears_once(&view, device)))
    })?;
    let _alone = waits_its_turn(gateway, sent.id).await;
    let is_settled = match by.zip(sent.seen).filter(|_| !hears_it_once) {
        Some((writer, seen)) => is_settled_already(gateway, writer, thread, sent.id, seen).await,
        None => Ok(false),
    };
    if matches!(is_settled, Ok(true)) {
        return Ok(None);
    }
    let within = long_enough_for(parcel.as_ref());
    let what = gateway_rpc::Thread {
        thread,
        command: sent.command().into(),
        parcel,
    }
    .into();
    if let Some(by) = by {
        notes(gateway, by, device, &what)?;
    }
    is_settled?;
    let is_a_person = by.is_some();
    let is_safe_twice = |view: &View| is_a_person || hears_once(view, device);
    let by = by.map(Caller::device);
    let passed = passes_once_its_back(gateway, by, device, what, within, is_safe_twice);
    Ok(read::<ThreadCommand>(passed.await.answer?)?)
}

pub struct Sent {
    pub id: MessageId,
    pub content: Vec<Block>,
    pub from: Option<Sender>,
    pub asked_by: Option<DeviceId>,
    pub seen: Option<u64>,
    pub reply_to: Option<ReplyTo>,
}

impl Sent {
    fn command(&self) -> ThreadCommand {
        ThreadCommand::Send {
            id: Some(self.id),
            content: self.content.clone(),
            from: self.from.clone(),
            seen: self.seen,
            saw: BTreeSet::new(),
            reply_to: self.reply_to.clone(),
        }
    }
}

pub fn is_too_old_to_send(view: &View, thread: ThreadId) -> Result<()> {
    is_up_to_date(&view.index().state, where_it_runs(view, thread)?)
}

struct Goes {
    to: DeviceId,
    has_to_wait: bool,
    is_starting: bool,
    latest_seq: u64,
}

fn goes(
    core: &mut Core,
    thread: ThreadId,
    sent: &mut Sent,
    parcel: Option<&FileBundle>,
) -> Result<Goes> {
    let view = core.view();
    if let Some(its) = threads::starting(&view, thread) {
        may_go_on(&view, thread)?;
        return match parcel {
            Some(_) => Err(where_it_runs(&view, thread)
                .err()
                .unwrap_or(GatewayError::NoThread)),
            None => Ok(Goes {
                to: its.on.unwrap_or(view.own()),
                has_to_wait: true,
                is_starting: true,
                latest_seq: 0,
            }),
        };
    }
    let to = where_it_runs(&view, thread)?;
    is_up_to_date(&view.index().state, to)?;
    may_go_on(&view, thread)?;
    may_get(view.index(), to, parcel)?;
    check_reply(view.index(), to, &mut sent.reply_to)?;
    can_run_goal_command(view.index(), to, &sent.content, sent.from.as_ref())?;
    can_act_on_goal(view.index(), thread, &sent.content, sent.from.as_ref())?;
    let is_away = !view.has_said_hello(to);
    if parcel.is_some() && is_away && !is_restarting(&view, to) {
        let name = view.index().state.device_name(to);
        return Err(GatewayError::Offline(name));
    }
    let author = match sent.from {
        Some(_) => MessageAuthor::Agent,
        None => MessageAuthor::User,
    };
    let can_queue = parcel.is_none();
    let has_to_wait = can_queue && (is_away || threads::has_queued_ahead(&view, thread, author));
    comes_back_for(core, thread, sent.seen, has_to_wait)?;
    let view = core.view();
    let has_blocking_changes = threads::has_blocking_changes(&view, thread);
    Ok(Goes {
        to,
        has_to_wait: has_to_wait || (can_queue && has_blocking_changes),
        is_starting: false,
        latest_seq: threads::latest_seq(view.index(), thread),
    })
}

fn queued_result() -> Option<PutAway> {
    Some(PutAway {
        is_held: true,
        ..PutAway::default()
    })
}

fn is_known(view: &View, thread: ThreadId, message: MessageId) -> Option<Option<PutAway>> {
    let queued = threads::queued_message(view, thread, message).map(|_| queued_result());
    queued.or_else(|| threads::is_taken_back(view, thread, message).then_some(None))
}

pub async fn send_message(gateway: Gateway, caller: Caller, asked: SendMessage) -> Result<()> {
    let sent = Sent {
        id: asked.id,
        content: asked.content,
        from: None,
        asked_by: None,
        seen: asked.seen,
        reply_to: asked.reply_to,
    };
    let answer = send_or_queue(&gateway, Some(&caller), asked.thread, sent, None);
    answer.await.map(drop)
}

pub async fn send_or_queue(
    gateway: &Gateway,
    by: Option<&Caller>,
    thread: ThreadId,
    mut sent: Sent,
    parcel: Option<FileBundle>,
) -> Result<Option<PutAway>> {
    let can_queue = parcel.is_none();
    let message = sent.id;
    let goes = gateway.with(|core| {
        if let Some(answer) = is_known(&core.view(), thread, message) {
            return Ok(Err(answer));
        }
        let goes = goes(core, thread, &mut sent, parcel.as_ref());
        if by.is_some() && goes.is_ok() {
            permissions::message_arrives(core, thread, message)?;
        }
        goes.map(Ok)
    })?;
    let goes = match goes {
        Ok(goes) => goes,
        Err(answer) => return Ok(answer),
    };
    if !goes.has_to_wait {
        let error = match sends(gateway, by, thread, &sent, parcel).await {
            Err(error) if can_queue && error.is_off() => error,
            answer => {
                if by.is_some() && answer.is_ok() {
                    let lifts =
                        |core: &mut Core| permissions::message_is_delivered(core, thread, message);
                    log_error("couldn't note that the person wrote", gateway.with(lifts));
                }
                return answer;
            }
        };
        let may_be_there = !matches!(error, GatewayError::Offline(_));
        let hears_once = gateway.with(|core| hears_once(&core.view(), goes.to));
        if may_be_there && !hears_once {
            return Err(error);
        }
    }
    let mut sent = sent;
    describes(gateway, &mut sent.content).await;
    let files = extract(&mut sent.content, now_ms());
    gateway.with(|core| {
        let view = core.view();
        if let Some(answer) = is_known(&view, thread, sent.id) {
            return Ok(answer);
        }
        if !threads::is_starting(&view, thread) {
            where_it_runs(&view, thread)?;
        }
        let what = gateway_rpc::Thread::new(thread, sent.command()).into();
        let words = words(view.index(), goes.to, &what).filter(|_| goes.has_to_wait);
        let written = NewQueuedMessage {
            by: by.map(Caller::device),
            from: sent.from,
            asked_by: sent.asked_by,
            content: sent.content,
            files,
            seen: by.map(|_| sent.seen.unwrap_or(goes.latest_seq)),
            saw_earlier: by.is_some() && (sent.seen.is_none() || goes.is_starting),
            reply_to: sent.reply_to,
        };
        let enqueue = |step: &mut Step| threads::enqueue_message(step, thread, sent.id, written);
        match by {
            Some(by) => core.act(by, Keep::ForSure, |step| {
                enqueue(step)?;
                permissions::message_is_accepted(step, thread, message)?;
                words.into_iter().for_each(|it| step.log_anyway(it.did));
                Ok(())
            }),
            None => core.save(While::ItsTheGateway, Keep::ForSure, enqueue),
        }?;
        delivering::delivers(&mut core.view(), thread);
        Ok(queued_result())
    })
}

pub async fn describes(gateway: &Gateway, content: &mut [Block]) {
    let media = gateway.with(|core| core.view().mine::<threads::State>().media.clone());
    media.describe(content).await;
}

pub async fn passes(
    gateway: &Gateway,
    thread: ThreadId,
    command: ThreadCommand,
) -> Result<Option<PutAway>> {
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let what = gateway_rpc::Thread::new(thread, command).into();
    let told = gateway.ask_device(None, device, None, what, GIVES_UP_AFTER);
    Ok(read::<ThreadCommand>(told.await?)?)
}

async fn changes_it<R>(gateway: Gateway, caller: Caller, asked: R, message: MessageId) -> Result<()>
where
    R: AsksAThread<Command = ThreadCommand>,
{
    let thread = asked.thread();
    let (device, hears_it_once) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        isnt_expired(&view, thread)?;
        Result::Ok((device, hears_once(&view, device)))
    })?;
    if !hears_it_once {
        drop(waits_its_turn(&gateway, message).await);
    }
    let what: GatewayRequest = gateway_rpc::Thread::new(thread, asked.command()).into();
    notes(&gateway, &caller, device, &what)?;
    let is_safe_twice = |view: &View| knows_edits(view, device);
    let passed = passes_once_its_back(
        &gateway,
        Some(caller.device()),
        device,
        what,
        GIVES_UP_AFTER,
        is_safe_twice,
    );
    passed.await.answer.map(drop)
}

fn can_pause(gateway: &Gateway, thread: ThreadId) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        if knows_edits(&view, device) {
            return Ok(());
        }
        let name = view.index().state.device_name(device);
        let why = format!("{name} needs an update before it can pause a message");
        Err(RpcError::new(RpcErrorKind::TooOld, why).into())
    })
}

fn update_if_queued<R, T: Default>(
    gateway: &Gateway,
    caller: &Caller,
    asked: &R,
    message: MessageId,
    is_sent_anew: bool,
    change: impl FnOnce(&mut Step) -> Result<T>,
) -> Result<Option<T>>
where
    R: AsksAThread<Command = ThreadCommand>,
{
    let thread = asked.thread();
    gateway.with(|core| {
        let view = core.view();
        if threads::is_taken_back(&view, thread, message) {
            return match asked.clone().command() {
                ThreadCommand::Remove { .. } | ThreadCommand::LeaveEdit { .. } => {
                    Ok(Some(T::default()))
                }
                _ => Err(RpcError::from(ThreadValidationError::NoMessage).into()),
            };
        }
        if threads::queued_message(&view, thread, message).is_none() {
            return Ok(None);
        }
        let runs_on = match threads::is_starting(&view, thread) {
            true => None,
            false => Some(where_it_runs(&view, thread)?),
        };
        let what = gateway_rpc::Thread::new(thread, asked.clone().command()).into();
        let words = words(view.index(), runs_on.unwrap_or(view.own()), &what);
        if is_sent_anew && runs_on.is_some() {
            comes_back_for(core, thread, None, true)?;
        }
        let changed = core.act(caller, Keep::ForSure, |step| {
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            change(step)
        })?;
        let mut view = core.view();
        if let Some(device) = runs_on {
            changes_there(&mut view, device);
        }
        delivering::delivers(&mut view, thread);
        Ok(Some(changed))
    })
}

pub async fn begin_edit(gateway: Gateway, caller: Caller, asked: BeginEdit) -> Result<()> {
    let BeginEdit {
        thread,
        message,
        edit,
    } = asked;
    let change = |step: &mut Step| threads::begin_message_edit(step, thread, message, edit);
    if update_if_queued(&gateway, &caller, &asked, message, false, change)?.is_some() {
        return Ok(());
    }
    can_pause(&gateway, thread)?;
    changes_it(gateway, caller, asked, message).await
}

pub async fn leave_edit(gateway: Gateway, caller: Caller, asked: LeaveEdit) -> Result<()> {
    let LeaveEdit {
        thread,
        message,
        edit,
    } = asked;
    let change = |step: &mut Step| threads::leave_message_edit(step, thread, message, edit);
    if update_if_queued(&gateway, &caller, &asked, message, false, change)?.is_some() {
        return Ok(());
    }
    can_pause(&gateway, thread)?;
    changes_it(gateway, caller, asked, message).await
}

pub async fn send_paused(gateway: Gateway, caller: Caller, asked: SendPaused) -> Result<()> {
    let (SendPaused { thread, message }, by) = (asked, caller.device());
    gateway.with(|core| {
        let view = core.view();
        may_go_on(&view, thread)?;
        match threads::queued_message(&view, thread, message) {
            Some(its) => {
                can_act_on_goal(view.index(), thread, &its.content, its.from.as_ref())?;
                Ok(())
            }
            None => Ok::<_, GatewayError>(()),
        }
    })?;
    let change = |step: &mut Step| threads::requeue_for_delivery(step, thread, message, by);
    if update_if_queued(&gateway, &caller, &asked, message, true, change)?.is_some() {
        return Ok(());
    }
    can_pause(&gateway, thread)?;
    changes_it(gateway, caller, asked, message).await
}

pub async fn edit_message(gateway: Gateway, caller: Caller, asked: EditMessage) -> Result<()> {
    let (thread, message, by) = (asked.thread, asked.message, caller.device());
    let content = asked.content.clone();
    validate_message(&content, true).map_err(RpcError::from)?;
    gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let runs_on = index.threads.get(&thread).map(|its| its.worker);
        let starts_on = || index.starting.get(&thread).and_then(|its| its.on);
        let device = runs_on.or_else(starts_on);
        device.map_or(Ok(()), |device| {
            can_run_goal_command(index, device, &content, None).map_err(GatewayError::from)
        })
    })?;
    let change = |step: &mut Step| threads::edit_queued_message(step, thread, message, content, by);
    if update_if_queued(&gateway, &caller, &asked, message, true, change)?.is_some() {
        return Ok(());
    }
    changes_it(gateway, caller, asked, message).await
}

pub async fn remove_message(gateway: Gateway, caller: Caller, asked: RemoveMessage) -> Result<()> {
    let RemoveMessage { thread, message } = asked;
    let change = |step: &mut Step| threads::remove_queued_message(step, thread, message);
    if let Some(devices) = update_if_queued(&gateway, &caller, &asked, message, false, change)? {
        gateway.with(|core| {
            let mut view = core.view();
            for device in devices {
                threads::deletes_there(&mut view, device);
            }
        });
        return Ok(());
    }
    changes_it(gateway, caller, asked, message).await
}

pub async fn use_panel(gateway: Gateway, caller: Caller, asked: UsePanel) -> Result<Shown> {
    let thread = asked.thread;
    let device = gateway.with(|core| {
        let mut view = core.view();
        let device = where_it_runs(&view, thread)?;
        note_click(&mut view, device, &asked);
        note_panel(&mut view, thread, &asked.panel);
        Result::Ok(device)
    })?;
    let what = gateway_rpc::Thread::new(thread, asked.command()).into();
    let told = tells(&gateway, &caller, device, what, GIVES_UP_AFTER);
    Ok(read::<thread_rpc::Panel>(told.await?)?)
}
