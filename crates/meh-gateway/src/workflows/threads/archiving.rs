use super::{delivering, threads_changed, worker_reports::have_changed};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::Did,
    components::threads::{self, Wanted},
    log_error,
    shared::{
        access::Caller,
        api::{isnt_expired, tells, where_it_runs},
        threads::Turned,
    },
};
use meh_daemon_common::thread_validation::ThreadValidationError;
use meh_link::{
    api::{
        PutAway, ThreadCommand, Threads, archived_along,
        background_jobs::JobKind,
        family,
        threads::{ArchiveThread, RestoreThread},
    },
    rpc::{RpcError, read},
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use meh_thread::{ArchiveBlocker, StaleReason, archive_blocker};
use std::collections::BTreeSet;

pub async fn archive_thread(
    gateway: Gateway,
    caller: Caller,
    asked: ArchiveThread,
) -> Result<PutAway> {
    let thread = asked.thread;
    if gateway.with(|core| takes_back_a_start(core, &caller, thread))? {
        return Ok(PutAway::default());
    }
    let (device, archived, wanted) = gateway.with(|core| {
        let device = where_it_runs(&core.view(), thread)?;
        let along = reopened_below(core, thread, device).into_iter();
        let view = core.view();
        let along = along.map(|id| (id, since_now(&view, id, Some(Archived::WithParent))));
        let along: Vec<_> = along.collect();
        let archived = since_now(&view, thread, Some(Archived::ByHand));
        let wanted = instead_of_what_waits(core, thread, archived)?;
        wants(core, While::ItsTheGateway, along)?;
        Result::Ok((device, archived, wanted))
    })?;
    let (what, within) = archived.order(thread);
    let told = tells(&gateway, &caller, device, what, within).await;
    if told.as_ref().is_err_and(GatewayError::is_off) {
        gateway.with(|core| wants(core, While::ItsTheGateway, vec![(thread, archived)]))?;
        return Ok(PutAway::default());
    }
    let put_away = read::<ThreadCommand>(told?)?.unwrap_or_default();
    gateway.with(|core| has_done(core, thread, wanted))?;
    Ok(put_away)
}

pub fn stays_open_at_the_gateway(view: &View, thread: ThreadId) -> Option<ArchiveBlocker> {
    let index = view.index();
    let summary = &index.threads.get(&thread)?.summary;
    if summary.archived.is_some() {
        return None;
    }
    let is_open = |id: &ThreadId| {
        let its = index.threads.get(id);
        its.is_none_or(|its| its.summary.archived.is_none())
    };
    let family = threads::with_all_below(view, thread);
    let family: BTreeSet<_> = family.into_iter().map(|(id, _)| id).collect();
    let is_below = |parent: Option<ThreadId>| parent.is_some_and(|id| family.contains(&id));
    let has_open_below = family.iter().any(|id| *id != thread && is_open(id))
        || index
            .starting
            .values()
            .any(|its| is_below(its.start.parent));
    let has_more = index.held_messages.contains_key(&thread)
        || index.held_answers.contains_key(&thread)
        || threads::is_starting(view, thread)
        || index.permissions.values().any(|its| its.thread == thread);
    let is_reopened = threads::is_wanted(view, thread).is_some_and(|its| its.archived.is_none());
    let whys = [
        (is_reopened, ArchiveBlocker::Restored),
        (has_more, ArchiveBlocker::HasMore),
        (has_open_below, ArchiveBlocker::HasOpenBelow),
    ];
    let mut whys = whys.into_iter().filter(|(is_so, _)| *is_so);
    archive_blocker(summary).or_else(|| whys.next().map(|(_, why)| why))
}

fn takes_back_a_start(core: &mut Core, caller: &Caller, thread: ThreadId) -> Result<bool> {
    match threads::starting(&core.view(), thread) {
        None => Ok(false),
        Some(its) if its.on.is_some() => {
            let why = "this thread is just starting. Try again in a moment";
            Err(RpcError::from(why).into())
        }
        Some(_) => core.act(caller, Keep::ForSure, |step| {
            step.log_anyway(format!("took back new thread {thread}"));
            threads::forget_start(step, thread, None)?;
            Ok(true)
        }),
    }
}

fn since_now(view: &View, thread: ThreadId, archived: Option<Archived>) -> Wanted {
    Wanted::since_now(archived, threads::is_wanted(view, thread))
}

pub(super) fn is_a_space(threads: &Threads, thread: ThreadId) -> bool {
    let listed = threads.get(&thread);
    listed.is_some_and(|listed| listed.target.space().is_some())
}

fn reopened_below(core: &mut Core, thread: ThreadId, on: DeviceId) -> Vec<ThreadId> {
    let view = core.view();
    let threads = &view.index().threads;
    let is_reopened = |id| threads::is_wanted(&view, id).is_some_and(|its| its.archived.is_none());
    let mut its = archived_along(threads, thread);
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
        threads::schedule_device_job_after_hello(view, JobKind::Archiving, on, does_whats_wanted);
    }
}

async fn does_whats_wanted(gateway: Gateway, on: DeviceId) -> Did {
    let pending = gateway.with(|core| threads::wanted_on(&core.view(), on));
    let order = |thread, wanted: &Wanted| {
        let now = gateway.with(|core| threads::is_wanted(&core.view(), thread));
        Ok((now == Some(*wanted)).then(|| wanted.order(thread)))
    };
    let did = |thread, wanted: &Wanted| gateway.with(|core| has_done(core, thread, Some(*wanted)));
    threads::dispatch_each(&gateway, (None, on), pending, order, did).await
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
    for (thread, _) in all.iter().filter(|(_, wanted)| wanted.archived.is_none()) {
        isnt_expired(&core.view(), *thread)?;
    }
    let turned = core.save(during, Keep::ForSure, |step| {
        let mut turned = vec![];
        for (thread, wanted) in all {
            turned.extend(threads::wants(step, thread, wanted)?);
        }
        threads_changed(step, &turned)?;
        Ok(turned)
    })?;
    have_changed(core, &turned);
    let mut view = core.view();
    for device in devices {
        archives_there(&mut view, device);
    }
    Ok(())
}

pub fn archives_along(core: &mut Core, among: &BTreeSet<ThreadId>) {
    let view = core.view();
    let threads = &view.index().threads;
    let due = among.iter().filter_map(|id| {
        let child = threads.get(id)?;
        let parent = threads.get(&child.summary.parent?)?;
        let wanted = Wanted {
            archived: Some(Archived::WithParent),
            at_ms: parent.summary.archived_at_ms?,
        };
        let is_alone =
            parent.summary.archived == Some(Archived::ByThread) || parent.target.space().is_some();
        let does_it_itself = parent.worker == child.worker && view.is_linked(child.worker);
        (!is_alone && !does_it_itself && wanted.is_due(&child.summary)).then_some((*id, wanted))
    });
    let due: Vec<_> = due.collect();
    if !due.is_empty() {
        let put_away = wants(core, While::ItMoves, due);
        log_error("couldn't archive subthreads with their parent", put_away);
    }
}

pub fn comes_back_along(step: &mut Step, thread: ThreadId) -> Result<Option<Turned>> {
    let listed = step.index().threads.get(&thread);
    match listed.is_some_and(|its| its.summary.archived.is_some()) {
        true => threads::wants_now(step, thread, None),
        false => Ok(None),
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
            Err(RpcError::from(ThreadValidationError::TooLate(StaleReason::Archived)).into())
        }
        None if is_archived && (is_wanted_so || has_to_wait) => {
            let open = Wanted::since_now(None, wanted);
            wants(core, While::ItsTheGateway, vec![(thread, open)])
        }
        _ => Ok(()),
    }
}

fn is_below_an_archived_one(core: &mut Core, thread: ThreadId) -> bool {
    let view = core.view();
    let threads = &view.index().threads;
    let above = threads.get(&thread).and_then(|its| its.summary.parent);
    let above = above.and_then(|above| threads.get(&above));
    above.is_some_and(|above| above.summary.archived.is_some() && above.target.space().is_none())
}

async fn restores(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    device: DeviceId,
) -> Result<()> {
    let (open, wanted) = gateway.with(|core| {
        let view = core.view();
        let open = since_now(&view, thread, None);
        if !view.is_linked(device) {
            return Ok((open, None));
        }
        Result::Ok((open, instead_of_what_waits(core, thread, open)?))
    })?;
    let (what, within) = open.order(thread);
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
        isnt_expired(&view, thread)?;
        let threads = &view.index().threads;
        let below = family(threads, thread).into_iter();
        let below = below.map(|id| (id, &threads[&id]));
        let along = below.filter(|(_, its)| {
            its.summary.archived == Some(Archived::WithParent) && !its.summary.has_expired()
        });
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
