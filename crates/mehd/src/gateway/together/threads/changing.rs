use super::{delivering, reported};
use crate::{
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, View, While,
        base::work::Did,
        components::{
            notifications,
            threads::{self, Changed},
        },
        shared::{
            access::Caller,
            api::{tells, where_it_runs},
        },
    },
    now_ms,
    worker::WorkerError,
};
use meh_link::{
    answer::Failure,
    api::{
        ThreadCommand, agents, order,
        threads::{AsksAThread as _, ChooseModel, MarkUnread, PinThread, RenameThread},
        work::Kind,
    },
    place,
};
use meh_proto::{
    gist,
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use std::time::Duration;

const CHANGES_WITHIN: Duration = Duration::from_secs(2 * 60);

pub async fn pin_thread(gateway: Gateway, caller: Caller, asked: PinThread) -> Result<()> {
    changes(gateway, caller, asked.thread, asked.command()).await
}

pub async fn rename_thread(gateway: Gateway, caller: Caller, asked: RenameThread) -> Result<()> {
    if gist::given(&asked.title).is_none() {
        return Err(Failure::from(WorkerError::Empty).into());
    }
    gateway.with(|core| {
        let title = asked.title.trim();
        isnt_decided_since(&core.view(), asked.thread, "renamed", |now| {
            let is_new = asked.was.as_ref().is_some_and(|was| *was != now.title);
            is_new && now.title != title
        })
    })?;
    changes(gateway, caller, asked.thread, asked.command()).await
}

pub async fn choose_model(gateway: Gateway, caller: Caller, asked: ChooseModel) -> Result<()> {
    let ChooseModel {
        thread,
        choice,
        was,
    } = asked;
    let choice = gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let device = where_it_runs(&view, thread)?;
        let profile = index.threads[&thread].summary.profile;
        place::takes_model(index, device, profile, &choice.model).map_err(Failure::from)?;
        let choice = agents::resolved(index, device, profile, choice);
        isnt_decided_since(&view, thread, "given another model", |now| {
            let is_new = was.as_ref().is_some_and(|was| *was != now.choice);
            is_new && now.choice != choice
        })?;
        Result::Ok(choice)
    })?;
    changes(gateway, caller, thread, ThreadCommand::Choose { choice }).await
}

fn isnt_decided_since(
    view: &View,
    thread: ThreadId,
    what: &str,
    is_new: impl FnOnce(&Summary) -> bool,
) -> Result<()> {
    let listed = view.index().threads.get(&thread);
    match listed.is_some_and(|listed| is_new(&listed.summary)) {
        true => Err(Failure::from(format!("it was {what} since")).into()),
        false => Ok(()),
    }
}

pub async fn mark_unread(gateway: Gateway, caller: Caller, asked: MarkUnread) -> Result<()> {
    let thread = asked.thread;
    let is_done = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let is_archived = view.index().threads[&thread].summary.archived.is_some();
        if !is_archived && !view.is_linked(device) {
            return Ok(false);
        }
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::owes_no_read(step, thread)?;
            notifications::put_back(step, thread)
        })
    })?;
    match is_done {
        true => Ok(()),
        false => changes(gateway, caller, thread, asked.command()).await,
    }
}

async fn changes(
    gateway: Gateway,
    caller: Caller,
    thread: ThreadId,
    to: ThreadCommand,
) -> Result<()> {
    let at_ms = now_ms();
    let changed = Changed { to, at_ms };
    let device = gateway.with(|core| {
        let device = where_it_runs(&core.view(), thread)?;
        if threads::waits_with(&core.view(), thread, &changed) {
            waits(core, thread, changed.clone())?;
        }
        Result::Ok(device)
    })?;
    let what = order::Thread::new(thread, changed.to.clone()).into();
    let told = tells(&gateway, &caller, device, what, CHANGES_WITHIN).await;
    gateway.with(|core| match told {
        Err(GatewayError::Offline(_) | GatewayError::CutOff(_)) => waits(core, thread, changed),
        told => {
            told?;
            did_change(core, thread, &changed)
        }
    })
}

fn waits(core: &mut Core, thread: ThreadId, changed: Changed) -> Result<()> {
    let turned = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        let is_unread = changed.to == ThreadCommand::Unread;
        let turned = threads::changes(step, thread, changed)?;
        if let Some(its) = &turned {
            let (before, now) = (&its.before, &its.now);
            if is_unread {
                threads::owes_no_read(step, thread)?;
                notifications::is_marked_unread(step, thread, before, now)?;
            } else {
                notifications::thread_changed(step, thread, Some(before), now)?;
            }
        }
        Ok(turned)
    })?;
    if let Some(its) = turned {
        reported::has_changed(core, thread, Some(&its.before), &its.now);
    }
    let device = where_it_runs(&core.view(), thread)?;
    changes_there(&mut core.view(), device);
    Ok(())
}

fn did_change(core: &mut Core, thread: ThreadId, changed: &Changed) -> Result<()> {
    if !threads::still_changes(&core.view(), thread, changed) {
        return Ok(());
    }
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        threads::did_change(step, thread, changed)
    })?;
    let mut view = core.view();
    if let Ok(device) = where_it_runs(&view, thread) {
        delivering::poke(&mut view, device);
    }
    Ok(())
}

pub fn changes_there(view: &mut View, on: DeviceId) {
    if !threads::changes_on(view, on).is_empty() {
        threads::hears_it(view, Kind::Changes, on, does_whats_changed);
    }
}

fn still_changes(core: &mut Core, thread: ThreadId, changed: &Changed) -> bool {
    let view = core.view();
    let listed = view.index().threads.get(&thread);
    let is_archived = listed.is_some_and(|its| its.summary.archived.is_some());
    let is_moot = is_archived && changed.to == ThreadCommand::Unread;
    !is_moot && threads::still_changes(&view, thread, changed)
}

async fn does_whats_changed(gateway: Gateway, on: DeviceId) -> Did {
    let owed = gateway.with(|core| threads::changes_on(&core.view(), on));
    let order = |thread, changed: &Changed| {
        let still = gateway.with(|core| still_changes(core, thread, changed));
        let what = || order::Thread::new(thread, changed.to.clone()).into();
        still.then(|| (what(), CHANGES_WITHIN))
    };
    let did = |thread, changed: &Changed| gateway.with(|core| did_change(core, thread, changed));
    threads::tells_each(&gateway, on, owed, order, did).await
}
