use super::{
    archiving::archives_along, catches_up, changing::changes_there, deleting::went, delivering,
    follow, is_forgotten, threads_changed, was_left,
};
use crate::{
    Core, GatewayError, Keep, Result, While,
    components::{
        agents, github, spaces,
        threads::{self, Due, Left, Said},
    },
    log_error, now_ms,
    shared::threads::Turned,
    workflows::notifications::dispatch_due_alerts,
};
use meh_link::api::{
    Index, Listed, There, ThreadNews, extensions::has_stopped, gateway_rpc, worker_commands,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::{ActivityLog, Summary, ThreadTarget},
};
use std::collections::{BTreeMap, BTreeSet};

fn is_elsewhere(core: &mut Core, thread: ThreadId, worker: DeviceId) -> bool {
    let view = core.view();
    let listed = view.index().threads.get(&thread);
    listed.is_some_and(|listed| listed.worker != worker)
}

pub fn happened(core: &mut Core, worker: DeviceId, thread: ThreadId, news: ThreadNews) {
    if !is_elsewhere(core, thread, worker) {
        threads::has_news(&mut core.view(), thread, news);
    }
}

pub fn left_a_trail(
    core: &mut Core,
    worker: DeviceId,
    thread: ThreadId,
    trail: &ActivityLog,
) -> Result<()> {
    if is_elsewhere(core, thread, worker) || !core.view().is_listed(thread) {
        return Ok(());
    }
    core.save(While::ItMoves, Keep::Soon, |step| {
        threads::keeps_trail(step, thread, trail)
    })
}

pub fn says(core: &mut Core, thread: ThreadId, mut listed: Listed) -> Result<()> {
    let worker = listed.worker;
    if is_elsewhere(core, thread, worker) {
        let mut view = core.view();
        let copies = &mut view.mine_mut::<threads::State>().listing.copies;
        copies.is_there(thread, listed);
        return Ok(());
    }
    let view = core.view();
    if !view.index().threads.contains_key(&thread) {
        match threads::is_to_delete(&view, worker)?.get(&thread) {
            Some(Due::IsNoted) => {
                threads::deletes_there(&mut core.view(), worker);
                return Ok(());
            }
            Some(Due::HasToBeNoted) => return deletes_them_too(core, worker, &[thread]),
            None => {}
        }
        let mut view = core.view();
        let copies = &mut view.mine_mut::<threads::State>().listing.copies;
        if let Some(copy) = copies.isnt_there(thread, worker) {
            listed.there = copy.there;
        }
    }
    lists(core, vec![(thread, listed)])
}

pub fn folders_are(core: &mut Core, worker: DeviceId, its: Vec<(ThreadId, There)>) -> Result<()> {
    let is_pushed = core.save(While::ItMoves, Keep::Soon, |step| {
        threads::folders_are(step, worker, its)
    })?;
    if is_pushed {
        github::plan(&mut core.view());
        crate::workflows::events::follow_threads(core)?;
    }
    Ok(())
}

fn has_folders(core: &mut Core, worker: DeviceId, has: BTreeMap<ThreadId, There>) -> Result<()> {
    let its = threads::folders_on(&core.view(), worker, has);
    folders_are(core, worker, its)
}

fn deletes_them_too(core: &mut Core, worker: DeviceId, all: &[ThreadId]) -> Result<()> {
    if all.is_empty() {
        return Ok(());
    }
    core.save(While::ItMoves, Keep::ForSure, |step| {
        let mut all = all.iter();
        all.try_for_each(|thread| threads::has_to_delete(step, *thread, worker))
    })?;
    threads::deletes_there(&mut core.view(), worker);
    Ok(())
}

fn lists(core: &mut Core, all: Vec<(ThreadId, Listed)>) -> Result<()> {
    let index = core.view().index().spaces.clone();
    let all = all.into_iter().filter(|(thread, listed)| {
        let space = listed.target.space();
        space.is_none_or(|space| {
            let known = index.get(&space);
            known.is_some_and(|its| its.is_its_thread(*thread, listed.worker))
        })
    });
    let said = all.filter_map(|(thread, listed)| {
        threads::is_as_said(&mut core.view(), thread, &listed);
        threads::whats_new(&core.view(), thread, listed)
    });
    let said: Vec<_> = said.collect();
    lists_as(core, &said)
}

pub fn asks_again(core: &mut Core, thread: ThreadId) -> Result<()> {
    match threads::was_last_said(&mut core.view(), thread) {
        Some(said) => lists(core, vec![(thread, said)]),
        None => Ok(()),
    }
}

fn lists_as(core: &mut Core, all: &[Said]) -> Result<()> {
    match lists_together(core, all) {
        Err(_) if all.len() > 1 => {
            let mut went_wrong = WentWrong::default();
            for said in all {
                went_wrong.unless(lists_together(core, std::slice::from_ref(said)));
            }
            went_wrong.or_not()
        }
        listed => listed,
    }
}

fn lists_together(core: &mut Core, all: &[Said]) -> Result<()> {
    if all.is_empty() {
        return Ok(());
    }
    let view = core.view();
    let turned = all.iter().map(|said| Turned {
        thread: said.thread,
        before: view.index().threads.get(&said.thread).cloned(),
        now: said.listed.clone(),
    });
    let turned: Vec<_> = turned.collect();
    let started = all
        .iter()
        .filter(|said| threads::is_starting(&view, said.thread));
    let started: BTreeSet<_> = started.map(|said| said.thread).collect();
    core.save(While::ItMoves, Keep::Soon, |step| {
        all.iter()
            .try_for_each(|said| threads::is_listed(step, said))?;
        spaces::mark_begun(step, &all.iter().map(|said| said.thread).collect())?;
        threads_changed(step, &turned)
    })?;
    have_changed(core, &turned);
    let mut view = core.view();
    let there = all.iter().filter(|said| started.contains(&said.thread));
    let there: BTreeSet<_> = there.map(|said| said.listed.worker).collect();
    for device in there {
        changes_there(&mut view, device);
    }
    for said in all {
        if said.is_as_wanted || started.contains(&said.thread) {
            delivering::delivers(&mut view, said.thread);
        }
    }
    Ok(())
}

pub fn follow_their_pull_requests(core: &mut Core) {
    let all = threads::with_news_of_their_pull_request(&core.view());
    let saved = lists_as(core, &all);
    log_error("couldn't save how a thread's pull request is", saved);
}

pub fn have_changed(core: &mut Core, all: &[Turned]) {
    if all.is_empty() {
        return;
    }
    let summaries = all.iter().map(|its| (its.was(), Some(&its.now.summary)));
    github::threads_changed(&mut core.view(), summaries);
    dispatch_due_alerts(core, now_ms());
    agents::threads_changed(&mut core.view(), all);
    crate::workflows::automations::threads_changed(core, all);
    let changed = crate::workflows::events::threads_changed(core, all);
    log_error("couldn't save what threads wait for", changed);
    let mut view = core.view();
    for its in all {
        let Some(its) = has_stopped(view.index(), its.before.as_ref(), &its.now) else {
            continue;
        };
        for device in its.devices {
            let extension = its.extension.clone();
            let command = worker_commands::CheckExtension { extension }.into();
            view.send(device, gateway_rpc::Worker { command });
        }
    }
    let put_away = all.iter().filter(|its| its.was_put_away());
    let put_away: BTreeSet<_> = put_away.map(|its| its.thread).collect();
    let new = all.iter().filter(|its| its.before.is_none());
    let mut along: BTreeSet<_> = new.map(|its| its.thread).collect();
    if !put_away.is_empty() {
        let threads = view.index().threads.iter();
        let is_below = |its: &Listed| its.summary.parent.is_some_and(|it| put_away.contains(&it));
        along.extend(threads.filter(|(_, its)| is_below(its)).map(|(id, _)| *id));
    }
    archives_along(core, &along);
}

pub fn is_gone(core: &mut Core, worker: DeviceId, thread: ThreadId) -> Result<()> {
    let is_its = !is_elsewhere(core, thread, worker);
    let before = core.view().index().threads.get(&thread).cloned();
    let before = before.filter(|_| is_its);
    let has_begun = threads::begun_on(&core.view(), worker).contains(&thread);
    let artifact_devices = core.save(While::ItMoves, Keep::ForSure, |step| {
        threads::has_deleted(step, thread, worker)?;
        let mut artifact_devices = BTreeSet::new();
        if before.is_some() {
            threads::forget(step, thread)?;
            artifact_devices.extend(is_forgotten(step, thread)?);
        }
        if has_begun {
            threads::forget(step, thread)?;
        }
        Ok(artifact_devices)
    })?;
    let mut view = core.view();
    let copies = &mut view.mine_mut::<threads::State>().listing.copies;
    copies.isnt_there(thread, worker);
    if let Some(before) = before {
        went(&mut view, thread, &before);
    }
    for device in artifact_devices {
        crate::workflows::artifacts::reconcile_device(&mut view, device);
    }
    Ok(())
}

fn isnt_there_now(core: &mut Core, worker: DeviceId, thread: ThreadId) -> Result<()> {
    let (left, artifact_devices) = core.save(While::ItMoves, Keep::Soon, |step| {
        let left = threads::left(step, thread, worker)?;
        let artifact_devices = match &left {
            Some(left) => was_left(step, left)?,
            None => BTreeSet::new(),
        };
        Ok((left, artifact_devices))
    })?;
    for device in artifact_devices {
        crate::workflows::artifacts::reconcile_device(&mut core.view(), device);
    }
    let Some(Left { before, now, .. }) = left else {
        return Ok(());
    };
    match now {
        Some(now) => {
            let before = Some(before);
            let turned = Turned {
                thread,
                before,
                now,
            };
            have_changed(core, &[turned]);
            follow(&mut core.view());
        }
        None => went(&mut core.view(), thread, &before),
    }
    Ok(())
}

#[derive(Default)]
struct WentWrong(Option<GatewayError>);

impl WentWrong {
    fn unless(&mut self, done: Result<()>) {
        if let Err(error) = done {
            self.0.get_or_insert(error);
        }
    }

    fn or_not(self) -> Result<()> {
        self.0.map_or(Ok(()), Err)
    }
}

fn went_on_since(
    index: &Index,
    has: &BTreeMap<ThreadId, (ThreadTarget, Summary)>,
) -> Vec<ThreadId> {
    let went_on = has.iter().filter(|(thread, (_, summary))| {
        let known = index.threads.get(thread);
        known.is_some_and(|known| known.summary.seq < summary.seq)
    });
    went_on.map(|(thread, _)| *thread).collect()
}

pub fn says_hello(
    core: &mut Core,
    worker: DeviceId,
    has: BTreeMap<ThreadId, (ThreadTarget, Summary)>,
    there: BTreeMap<ThreadId, There>,
) -> Result<Vec<ThreadId>> {
    let mut went_wrong = WentWrong::default();
    let mut went_on = went_on_since(core.view().index(), &has);
    for thread in threads::threads_of(core.view().index(), worker) {
        if !has.contains_key(&thread) {
            went_wrong.unless(isnt_there_now(core, worker, thread));
        }
    }
    let begun = threads::begun_on(&core.view(), worker).into_iter();
    for thread in begun.filter(|thread| !has.contains_key(thread)) {
        went_wrong.unless(is_gone(core, worker, thread));
    }
    let due = threads::is_to_delete(&core.view(), worker)?;
    went_wrong.unless(core.save(While::ItMoves, Keep::ForSure, |step| {
        let its = due.iter().filter(|(_, due)| **due == Due::IsNoted);
        let mut done = its.filter(|(thread, _)| !has.contains_key(thread));
        done.try_for_each(|(thread, _)| threads::has_deleted(step, *thread, worker))
    }));
    let (mut copies, mut came_back, mut its_own) = (BTreeMap::new(), vec![], vec![]);
    for (thread, (project, summary)) in has {
        let listed = Listed::new(worker, project, summary);
        if is_elsewhere(core, thread, worker) {
            copies.insert(thread, listed);
        } else if due.contains_key(&thread) {
            came_back.push(thread);
        } else {
            its_own.push((thread, listed));
        }
    }
    went_wrong.unless(lists(core, its_own));
    went_wrong.unless(deletes_them_too(core, worker, &came_back));
    let mut view = core.view();
    let its = &mut view.mine_mut::<threads::State>().listing.copies;
    its.are_only(worker, copies);
    went_wrong.unless(has_folders(core, worker, there));
    let view = core.view();
    let its = threads::threads_of(view.index(), worker);
    let its = its.into_iter().collect();
    archives_along(core, &its);
    let mut view = core.view();
    catches_up(&mut view, worker);
    github::catch_up(&mut view, worker);
    threads::says_whats_there(&mut view, worker);
    went_on.retain(|thread| view.is_listed(*thread));
    went_wrong.or_not().map(|()| went_on)
}
