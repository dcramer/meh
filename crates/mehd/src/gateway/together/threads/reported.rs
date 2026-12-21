use super::{
    archiving::archives_along, catches_up, changing::changes_there, deleting::went, delivering,
    follow, was_left,
};
use crate::{
    gateway::{
        Core, GatewayError, Keep, Result, While,
        components::{
            github, notifications,
            threads::{self, Due, Left, Said},
        },
        together::notifications::ring,
    },
    log_error, now_ms,
};
use meh_link::api::{Index, Listed, There, ThreadNews, extensions::has_stopped, for_worker, order};
use meh_proto::{
    id::{DeviceId, ProjectId, ThreadId},
    thread::{Summary, Trail},
};
use std::collections::BTreeMap;

fn is_elsewhere(core: &mut Core, thread: ThreadId, worker: DeviceId) -> bool {
    let view = core.view();
    let listed = view.index().threads.get(&thread);
    listed.is_some_and(|listed| listed.worker != worker)
}

pub fn happened(core: &mut Core, worker: DeviceId, thread: ThreadId, news: ThreadNews) {
    if !is_elsewhere(core, thread, worker) {
        threads::has_news(&core.view(), thread, news);
    }
}

pub fn left_a_trail(
    core: &mut Core,
    worker: DeviceId,
    thread: ThreadId,
    trail: &Trail,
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
    lists(core, thread, listed)
}

pub fn folders_are(core: &mut Core, worker: DeviceId, its: Vec<(ThreadId, There)>) -> Result<()> {
    let is_pushed = core.save(While::ItMoves, Keep::Soon, |step| {
        threads::folders_are(step, worker, its)
    })?;
    if is_pushed {
        github::plan(&mut core.view());
    }
    Ok(())
}

pub fn has_folders(
    core: &mut Core,
    worker: DeviceId,
    has: BTreeMap<ThreadId, There>,
) -> Result<()> {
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

fn lists(core: &mut Core, thread: ThreadId, listed: Listed) -> Result<()> {
    threads::is_as_said(&mut core.view(), thread, &listed);
    match threads::whats_new(&core.view(), thread, listed) {
        Some(said) => lists_as(core, said),
        None => Ok(()),
    }
}

pub fn asks_again(core: &mut Core, thread: ThreadId) -> Result<()> {
    match threads::was_last_said(&mut core.view(), thread) {
        Some(said) => lists(core, thread, said),
        None => Ok(()),
    }
}

fn lists_as(core: &mut Core, said: Said) -> Result<()> {
    let (view, thread) = (core.view(), said.thread);
    let before = view.index().threads.get(&thread).cloned();
    let (now, is_settled) = (said.listed.clone(), said.is_as_wanted);
    let has_started = threads::is_starting(&view, thread);
    core.save(While::ItMoves, Keep::Soon, |step| {
        threads::is_listed(step, said)?;
        notifications::thread_changed(step, thread, before.as_ref(), &now)
    })?;
    has_changed(core, thread, before.as_ref(), &now);
    if has_started {
        changes_there(&mut core.view(), now.worker);
    }
    if is_settled || has_started {
        delivering::delivers(&mut core.view(), thread);
    }
    Ok(())
}

pub fn follow_their_pull_requests(core: &mut Core) {
    for said in threads::with_news_of_their_pull_request(&core.view()) {
        let saved = lists_as(core, said);
        log_error("couldn't save how a thread's pull request is", saved);
    }
}

pub fn has_changed(core: &mut Core, thread: ThreadId, before: Option<&Listed>, now: &Listed) {
    let was = before.map(|before| &before.summary);
    github::thread_changed(&mut core.view(), was, Some(&now.summary));
    ring(core, now_ms());
    let stopped = has_stopped(before, now);
    if let Some(its) = stopped.filter(|its| its.is_current(core.view().index())) {
        let extension = its.extension;
        let command = for_worker::CheckExtension { extension }.into();
        core.view().send(its.device, order::Worker { command });
    }
    let was_archived = was.is_some_and(|was| was.archived.is_some());
    if now.summary.archived.is_some() && !was_archived {
        let view = core.view();
        let threads = &view.index().threads;
        let below = threads
            .iter()
            .filter(|(_, its)| its.summary.parent == Some(thread));
        let below: Vec<_> = below.map(|(id, _)| *id).collect();
        archives_along(core, &below);
    }
    if before.is_none() {
        archives_along(core, &[thread]);
    }
}

pub fn is_gone(core: &mut Core, worker: DeviceId, thread: ThreadId) -> Result<()> {
    let is_its = !is_elsewhere(core, thread, worker);
    let before = core.view().index().threads.get(&thread).cloned();
    let before = before.filter(|_| is_its);
    let has_begun = threads::begun_on(&core.view(), worker).contains(&thread);
    core.save(While::ItMoves, Keep::ForSure, |step| {
        threads::has_deleted(step, thread, worker)?;
        if before.is_some() {
            threads::forget(step, thread)?;
            notifications::forget(step, thread)?;
        }
        if has_begun {
            threads::forget(step, thread)?;
        }
        Ok(())
    })?;
    let mut view = core.view();
    let copies = &mut view.mine_mut::<threads::State>().listing.copies;
    copies.isnt_there(thread, worker);
    if let Some(before) = before {
        went(&mut view, thread, &before);
    }
    Ok(())
}

fn isnt_there_now(core: &mut Core, worker: DeviceId, thread: ThreadId) -> Result<()> {
    let left = core.save(While::ItMoves, Keep::Soon, |step| {
        let left = threads::left(step, thread, worker)?;
        if let Some(left) = &left {
            was_left(step, left)?;
        }
        Ok(left)
    })?;
    let Some(Left { before, now, .. }) = left else {
        return Ok(());
    };
    match now {
        Some(now) => {
            has_changed(core, thread, Some(&before), &now);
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

fn went_on_since(index: &Index, has: &BTreeMap<ThreadId, (ProjectId, Summary)>) -> Vec<ThreadId> {
    let went_on = has.iter().filter(|(thread, (_, summary))| {
        let known = index.threads.get(thread);
        known.is_some_and(|known| known.summary.seq < summary.seq)
    });
    went_on.map(|(thread, _)| *thread).collect()
}

pub fn says_hello(
    core: &mut Core,
    worker: DeviceId,
    has: BTreeMap<ThreadId, (ProjectId, Summary)>,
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
    let (mut copies, mut came_back) = (BTreeMap::new(), vec![]);
    for (thread, (project, summary)) in has {
        let listed = Listed::new(worker, project, summary);
        if is_elsewhere(core, thread, worker) {
            copies.insert(thread, listed);
        } else if due.contains_key(&thread) {
            came_back.push(thread);
        } else {
            went_wrong.unless(lists(core, thread, listed));
        }
    }
    went_wrong.unless(deletes_them_too(core, worker, &came_back));
    let mut view = core.view();
    let its = &mut view.mine_mut::<threads::State>().listing.copies;
    its.are_only(worker, copies);
    went_wrong.unless(has_folders(core, worker, there));
    let view = core.view();
    let its = threads::threads_of(view.index(), worker);
    archives_along(core, &its);
    let mut view = core.view();
    catches_up(&mut view, worker);
    github::catch_up(&mut view, worker);
    threads::says_whats_there(&mut view, worker);
    went_on.retain(|thread| view.is_listed(*thread));
    went_wrong.or_not().map(|()| went_on)
}
