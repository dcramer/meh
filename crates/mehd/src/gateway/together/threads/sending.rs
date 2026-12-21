use super::{archiving::comes_back_for, changing::changes_there, delivering};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View,
        components::{
            github::{note_click, note_panel},
            threads::{self, PAGE, Written, list_events},
        },
        shared::{
            access::Caller,
            api::{LINKS_AGAIN_WITHIN, Reached, comes_back, tells, where_it_runs, words},
            devices::is_up_to_date,
        },
        together::devices::COMES_BACK_WITHIN,
    },
    worker::WorkerError,
};
use meh_link::{
    answer::{Failure, FailureKind, read},
    api::{
        Index, PutAway, ThreadCommand, What, for_thread, order,
        parcels::Parcel,
        threads::{
            AsksAThread, BeginEdit, EditMessage, LeaveEdit, ListEvents, RemoveMessage, SendMessage,
            SendPaused, UsePanel,
        },
    },
    size::MB,
};
use meh_proto::{
    event::{Event, EventKind},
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

pub fn takes_files(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.threads.takes_files)
}

pub fn may_get(index: &Index, device: DeviceId, parcel: Option<&Parcel>) -> Result<()> {
    if parcel.is_none() || takes_files(index, device) {
        return Ok(());
    }
    let name = index.state.device_name(device);
    let why = format!("{name} needs an update before it can get files");
    Err(Failure::new(FailureKind::TooOld, why).into())
}

pub fn long_enough_for(parcel: Option<&Parcel>) -> Duration {
    let size = parcel.map_or(0, Parcel::size);
    let more = size.div_ceil(FITS_IN_THAT_BYTES).max(1);
    GIVES_UP_AFTER.saturating_mul(u32::try_from(more).unwrap_or(u32::MAX))
}

pub async fn passes_once_its_back(
    gateway: &Gateway,
    by: Option<DeviceId>,
    device: DeviceId,
    what: What,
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
    let open = gateway.with(|core| {
        let view = core.view();
        let its = view.index().threads.get(&thread);
        its.and_then(|its| its.summary.question)
    });
    match meh_thread::too_late(&since, writer.device(), &BTreeSet::new(), open) {
        Some(why) => Err(Failure::from(WorkerError::TooLate(why)).into()),
        None => Ok(false),
    }
}

async fn waits_its_turn(gateway: &Gateway, message: MessageId) -> tokio::sync::OwnedMutexGuard<()> {
    let sending = gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<threads::State>().sending.of(message)
    });
    sending.lock_owned().await
}

pub fn notes(gateway: &Gateway, by: &Caller, device: DeviceId, what: &What) -> Result<()> {
    gateway.with(|core| {
        let words = words(core.view().index(), device, what);
        core.act(by, Keep::Soon, |step| {
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            Ok(())
        })
    })
}

pub async fn sends(
    gateway: &Gateway,
    by: Option<&Caller>,
    thread: ThreadId,
    command: ThreadCommand,
    parcel: Option<Parcel>,
) -> Result<Option<PutAway>> {
    let (device, hears_it_once) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        may_get(view.index(), device, parcel.as_ref())?;
        Result::Ok((device, hears_once(&view, device)))
    })?;
    let (message, seen) = match &command {
        ThreadCommand::Send {
            id: Some(id), seen, ..
        } => (*id, *seen),
        _ => return Err(Failure::from("a message needs an ID").into()),
    };
    let _alone = waits_its_turn(gateway, message).await;
    let is_settled = match by.zip(seen).filter(|_| !hears_it_once) {
        Some((writer, seen)) => is_settled_already(gateway, writer, thread, message, seen).await,
        None => Ok(false),
    };
    if matches!(is_settled, Ok(true)) {
        return Ok(None);
    }
    let command = command.into();
    let within = long_enough_for(parcel.as_ref());
    let what = order::Thread {
        thread,
        command,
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

fn is_known(view: &View, thread: ThreadId, message: MessageId) -> bool {
    threads::held(view, thread, message).is_some() || threads::is_taken_back(view, thread, message)
}

pub async fn send_message(gateway: Gateway, caller: Caller, asked: SendMessage) -> Result<()> {
    let thread = asked.thread;
    let goes = gateway.with(|core| {
        let view = core.view();
        if is_known(&view, thread, asked.id) {
            return Result::Ok(None);
        }
        let device = where_it_runs(&view, thread)?;
        is_up_to_date(&view.index().state, device)?;
        comes_back_for(core, thread, asked.seen)?;
        let view = core.view();
        let has_to_wait =
            threads::has_held(&view, thread) || threads::has_to_change_first(&view, thread);
        let hold_now = !view.is_linked(device) || has_to_wait;
        let seen_by_now = threads::seen_by_now(view.index(), thread);
        Ok(Some((device, hold_now, seen_by_now)))
    })?;
    let Some((device, hold_now, seen_by_now)) = goes else {
        return Ok(());
    };
    let command = asked.clone().command();
    if !hold_now {
        let sent = sends(&gateway, Some(&caller), thread, command.clone(), None);
        let Err(error) = sent.await else {
            return Ok(());
        };
        let may_be_there = !matches!(error, GatewayError::Offline(_));
        let hears_once = gateway.with(|core| hears_once(&core.view(), device));
        if !error.is_off() || (may_be_there && !hears_once) {
            return Err(error);
        }
    }
    let what: What = order::Thread::new(thread, command).into();
    gateway.with(|core| {
        if is_known(&core.view(), thread, asked.id) {
            return Ok(());
        }
        let device = where_it_runs(&core.view(), thread)?;
        let words = words(core.view().index(), device, &what).filter(|_| hold_now);
        core.act(&caller, Keep::ForSure, |step| {
            let written = Written {
                by: caller.device(),
                content: asked.content,
                seen: asked.seen.unwrap_or(seen_by_now),
                saw_those_ahead: asked.seen.is_none(),
            };
            threads::hold(step, thread, asked.id, written)?;
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            Ok(())
        })?;
        delivering::delivers(&mut core.view(), thread);
        Ok(())
    })
}

pub async fn passes(
    gateway: &Gateway,
    thread: ThreadId,
    command: ThreadCommand,
) -> Result<Option<PutAway>> {
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let what = order::Thread::new(thread, command).into();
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
        Result::Ok((device, hears_once(&view, device)))
    })?;
    if !hears_it_once {
        drop(waits_its_turn(&gateway, message).await);
    }
    let what: What = order::Thread::new(thread, asked.command()).into();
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
        Err(Failure::new(FailureKind::TooOld, why).into())
    })
}

fn changes_held<R>(
    gateway: &Gateway,
    caller: &Caller,
    asked: &R,
    message: MessageId,
    is_sent_anew: bool,
    change: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<bool>
where
    R: AsksAThread<Command = ThreadCommand>,
{
    let thread = asked.thread();
    gateway.with(|core| {
        let view = core.view();
        if threads::is_taken_back(&view, thread, message) {
            return match asked.clone().command() {
                ThreadCommand::Remove { .. } | ThreadCommand::LeaveEdit { .. } => Ok(true),
                _ => Err(Failure::from(WorkerError::NoMessage).into()),
            };
        }
        if threads::held(&view, thread, message).is_none() {
            return Ok(false);
        }
        let device = where_it_runs(&view, thread)?;
        let what = order::Thread::new(thread, asked.clone().command()).into();
        let words = words(view.index(), device, &what);
        if is_sent_anew {
            comes_back_for(core, thread, None)?;
        }
        core.act(caller, Keep::ForSure, |step| {
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            change(step)
        })?;
        let mut view = core.view();
        changes_there(&mut view, device);
        delivering::delivers(&mut view, thread);
        Ok(true)
    })
}

pub async fn begin_edit(gateway: Gateway, caller: Caller, asked: BeginEdit) -> Result<()> {
    let BeginEdit {
        thread,
        message,
        edit,
    } = asked;
    let change = |step: &mut Step| threads::begin_edit(step, thread, message, edit);
    if changes_held(&gateway, &caller, &asked, message, false, change)? {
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
    let change = |step: &mut Step| threads::leave_edit(step, thread, message, edit);
    if changes_held(&gateway, &caller, &asked, message, false, change)? {
        return Ok(());
    }
    can_pause(&gateway, thread)?;
    changes_it(gateway, caller, asked, message).await
}

pub async fn send_paused(gateway: Gateway, caller: Caller, asked: SendPaused) -> Result<()> {
    let (SendPaused { thread, message }, by) = (asked, caller.device());
    let change = |step: &mut Step| threads::send_paused(step, thread, message, by);
    if changes_held(&gateway, &caller, &asked, message, true, change)? {
        return Ok(());
    }
    can_pause(&gateway, thread)?;
    changes_it(gateway, caller, asked, message).await
}

pub async fn edit_message(gateway: Gateway, caller: Caller, asked: EditMessage) -> Result<()> {
    let (thread, message, by) = (asked.thread, asked.message, caller.device());
    let content = asked.content.clone();
    let change = |step: &mut Step| threads::edit(step, thread, message, content, by);
    if changes_held(&gateway, &caller, &asked, message, true, change)? {
        return Ok(());
    }
    changes_it(gateway, caller, asked, message).await
}

pub async fn remove_message(gateway: Gateway, caller: Caller, asked: RemoveMessage) -> Result<()> {
    let RemoveMessage { thread, message } = asked;
    let change = |step: &mut Step| threads::remove(step, thread, message);
    if changes_held(&gateway, &caller, &asked, message, false, change)? {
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
        note_panel(&mut view, &asked);
        Result::Ok(device)
    })?;
    let what = order::Thread::new(thread, asked.command()).into();
    let told = tells(&gateway, &caller, device, what, GIVES_UP_AFTER);
    Ok(read::<for_thread::Panel>(told.await?)?)
}
