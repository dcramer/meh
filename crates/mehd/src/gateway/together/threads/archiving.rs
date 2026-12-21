use super::{delivering, reported::has_changed};
use crate::{
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, View, While,
        base::work::Did,
        components::{
            notifications,
            threads::{self, Wanted},
        },
        shared::{
            access::Caller,
            api::{tells, where_it_runs},
        },
    },
    log_error, now_ms,
    worker::WorkerError,
};
use meh_link::{
    answer::{Failure, read},
    api::{
        PutAway, ThreadCommand, UnsavedFolder, family,
        threads::{ArchiveAndDrop, ArchiveThread, RestoreThread},
        work::Kind,
    },
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use meh_thread::TooLate;
use std::collections::BTreeSet;

pub async fn archive_thread(
    gateway: Gateway,
    caller: Caller,
    asked: ArchiveThread,
) -> Result<PutAway> {
    archives(gateway, caller, asked.thread, vec![]).await
}

pub async fn archive_and_drop(
    gateway: Gateway,
    caller: Caller,
    asked: ArchiveAndDrop,
) -> Result<PutAway> {
    archives(gateway, caller, asked.thread, asked.folders).await
}

async fn archives(
    gateway: Gateway,
    caller: Caller,
    thread: ThreadId,
    folders: Vec<UnsavedFolder>,
) -> Result<PutAway> {
    if gateway.with(|core| takes_back_a_start(core, &caller, thread))? {
        return Ok(PutAway::default());
    }
    let archived = since_now(Some(Archived::ByHand));
    let (device, wanted) = gateway.with(|core| {
        let device = where_it_runs(&core.view(), thread)?;
        let along = reopened_below(core, thread, device).into_iter();
        let along = along.map(|id| (id, since_now(Some(Archived::WithParent))));
        let along: Vec<_> = along.collect();
        let wanted = instead_of_what_waits(core, thread, archived)?;
        wants(core, While::ItsTheGateway, along)?;
        Result::Ok((device, wanted))
    })?;
    let (what, within) = archived.order(thread, folders.clone());
    let told = tells(&gateway, &caller, device, what, within).await;
    if told.as_ref().is_err_and(GatewayError::is_off) {
        gateway.with(|core| wants(core, While::ItsTheGateway, vec![(thread, archived)]))?;
        return Ok(PutAway {
            unsaved: folders,
            ..PutAway::default()
        });
    }
    let put_away = read::<ThreadCommand>(told?)?.unwrap_or_default();
    gateway.with(|core| has_done(core, thread, wanted))?;
    Ok(put_away)
}

fn takes_back_a_start(core: &mut Core, caller: &Caller, thread: ThreadId) -> Result<bool> {
    match threads::starting(&core.view(), thread) {
        None => Ok(false),
        Some(its) if its.on.is_some() => {
            let why = "this thread is just starting. Try again in a moment";
            Err(Failure::from(why).into())
        }
        Some(_) => core.act(caller, Keep::ForSure, |step| {
            step.log_anyway(format!("took back new thread {thread}"));
            threads::forget_start(step, thread, None)?;
            Ok(true)
        }),
    }
}

fn since_now(archived: Option<Archived>) -> Wanted {
    let at_ms = now_ms();
    Wanted { archived, at_ms }
}

fn reopened_below(core: &mut Core, thread: ThreadId, on: DeviceId) -> Vec<ThreadId> {
    let view = core.view();
    let threads = &view.index().threads;
    let is_reopened = |id| threads::is_wanted(&view, id).is_some_and(|its| its.archived.is_none());
    let mut its = family(threads, thread);
    its.retain(|id| *id != thread && threads[id].worker == on && is_reopened(*id));
    its
}

fn instead_of_what_waits(
    core: &mut Core,
    thread: ThreadId,
    wanted: Wanted,
) -> Result<Option<Wanted>> {
    if threads::is_wanted(&core.view(), thread).is_none() {
        return Ok(None);
    }
    wants(core, While::ItsTheGateway, vec![(thread, wanted)])?;
    Ok(threads::is_wanted(&core.view(), thread))
}

fn has_done(core: &mut Core, thread: ThreadId, wanted: Option<Wanted>) -> Result<()> {
    let Some(wanted) = wanted else { return Ok(()) };
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        threads::has_done(step, thread, wanted)
    })?;
    delivering::delivers(&mut core.view(), thread);
    Ok(())
}

pub fn archives_there(view: &mut View, on: DeviceId) {
    if !threads::wanted_on(view, on).is_empty() {
        threads::hears_it(view, Kind::Archiving, on, does_whats_wanted);
    }
}

async fn does_whats_wanted(gateway: Gateway, on: DeviceId) -> Did {
    let owed = gateway.with(|core| threads::wanted_on(&core.view(), on));
    let order = |thread, wanted: &Wanted| {
        let now = gateway.with(|core| threads::is_wanted(&core.view(), thread));
        Ok((now == Some(*wanted)).then(|| wanted.order(thread, vec![])))
    };
    let did = |thread, wanted: &Wanted| gateway.with(|core| has_done(core, thread, Some(*wanted)));
    threads::tells_each(&gateway, on, owed, order, did).await
}

fn wants(core: &mut Core, during: While, all: Vec<(ThreadId, Wanted)>) -> Result<()> {
    let devices: BTreeSet<_> = {
        let view = core.view();
        let devices = all.iter().map(|(thread, _)| where_it_runs(&view, *thread));
        devices.collect::<Result<_>>()?
    };
    if all.is_empty() {
        return Ok(());
    }
    let turned = core.save(during, Keep::ForSure, |step| {
        let mut turned = vec![];
        for (thread, wanted) in all {
            let Some(its) = threads::wants(step, thread, wanted)? else {
                continue;
            };
            notifications::thread_changed(step, thread, Some(&its.before), &its.now)?;
            turned.push(its);
        }
        Ok(turned)
    })?;
    for its in turned {
        has_changed(core, its.thread, Some(&its.before), &its.now);
    }
    let mut view = core.view();
    for device in devices {
        archives_there(&mut view, device);
    }
    Ok(())
}

pub fn archives_along(core: &mut Core, among: &[ThreadId]) {
    let view = core.view();
    let threads = &view.index().threads;
    let due = among.iter().filter_map(|id| {
        let child = threads.get(id)?;
        let parent = threads.get(&child.summary.parent?)?;
        let wanted = Wanted {
            archived: Some(Archived::WithParent),
            at_ms: parent.summary.archived_at_ms?,
        };
        let does_it_itself = parent.worker == child.worker && view.is_linked(child.worker);
        (!does_it_itself && wanted.is_due(&child.summary)).then_some((*id, wanted))
    });
    let due: Vec<_> = due.collect();
    if !due.is_empty() {
        let put_away = wants(core, While::ItMoves, due);
        log_error("couldn't archive subthreads with their parent", put_away);
    }
}

pub fn comes_back_for(
    core: &mut Core,
    thread: ThreadId,
    seen: Option<u64>,
    has_to_wait: bool,
) -> Result<()> {
    let view = core.view();
    let is_archived = view.index().threads[&thread].summary.archived.is_some();
    let wanted = threads::is_wanted(&view, thread);
    let is_wanted_so = wanted.is_some_and(|wanted| wanted.archived.is_some());
    match seen {
        Some(_) if is_wanted_so => {
            Err(Failure::from(WorkerError::TooLate(TooLate::Archived)).into())
        }
        None if is_archived && (is_wanted_so || has_to_wait) => {
            wants(core, While::ItsTheGateway, vec![(thread, since_now(None))])
        }
        _ => Ok(()),
    }
}

fn is_below_an_archived_one(core: &mut Core, thread: ThreadId) -> bool {
    let view = core.view();
    let threads = &view.index().threads;
    let above = threads.get(&thread).and_then(|its| its.summary.parent);
    let above = above.and_then(|above| threads.get(&above));
    above.is_some_and(|above| above.summary.archived.is_some())
}

async fn restores(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    device: DeviceId,
) -> Result<()> {
    let open = since_now(None);
    let wanted = gateway.with(|core| {
        if !core.view().is_linked(device) {
            return Ok(None);
        }
        instead_of_what_waits(core, thread, open)
    })?;
    let (what, within) = open.order(thread, vec![]);
    let told = tells(gateway, caller, device, what, within).await;
    gateway.with(|core| match told {
        Err(error) if error.is_off() && !is_below_an_archived_one(core, thread) => {
            wants(core, While::ItsTheGateway, vec![(thread, open)])
        }
        told => {
            told?;
            has_done(core, thread, wanted)
        }
    })
}

pub async fn restore_thread(gateway: Gateway, caller: Caller, asked: RestoreThread) -> Result<()> {
    let thread = asked.thread;
    let (device, along) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let threads = &view.index().threads;
        let below = family(threads, thread).into_iter();
        let below = below.map(|id| (id, &threads[&id]));
        let along = below.filter(|(_, its)| its.summary.archived == Some(Archived::WithParent));
        let along: Vec<_> = along.map(|(id, its)| (id, its.worker)).collect();
        Result::Ok((device, along))
    })?;
    restores(&gateway, &caller, thread, device).await?;
    for (thread, device) in along {
        if let Err(error) = restores(&gateway, &caller, thread, device).await {
            tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "a subthread didn't follow its parent");
        }
    }
    Ok(())
}
