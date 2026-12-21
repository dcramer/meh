use super::{Copies, State, starts, store};
use crate::gateway::{
    GatewayError, Result, Step, View,
    base::{
        Tx,
        kept::{KeptKind, keep, kept},
    },
    shared::{access::is_in, devices::others_on_its_computer},
};
use meh_link::api::{Index, Listed, News, WorkerInfo};
use meh_proto::{
    event::PullRequest,
    id::{DeviceId, ThreadId},
    pr::PrId,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub copies: Copies,
    pub read: BTreeMap<ThreadId, u64>,
}

pub struct Said {
    thread: ThreadId,
    pub listed: Listed,
    knows_its_read: bool,
}

fn said(index: &Index, listing: &Listing, thread: ThreadId, listed: Listed) -> Said {
    let info = index.workers.get(&listed.worker);
    let mut listed = listed.on(thread, info);
    if let Some(pr) = its_pull_request(index, &listed) {
        listed.changes(|summary| summary.pr = Some(pr));
    }
    let unread = listed.summary.unread;
    let read = listing.read.get(&thread);
    let is_owed = read.is_some_and(|read| unread.is_some_and(|unread| unread <= *read));
    if is_owed {
        isnt_unread(&mut listed);
    }
    Said {
        thread,
        listed,
        knows_its_read: read.is_some() && !is_owed,
    }
}

fn its_pull_request(index: &Index, listed: &Listed) -> Option<PullRequest> {
    let said = listed.summary.pr.as_ref()?;
    let card = index.prs.get(&PrId::of_url(&said.url)?)?;
    let known = card.is_now(said);
    (known != *said).then_some(known)
}

pub fn with_news_of_their_pull_request(view: &View) -> Vec<(ThreadId, Listed)> {
    let index = view.index();
    let threads = index.threads.iter();
    threads
        .filter(|(_, listed)| its_pull_request(index, listed).is_some())
        .map(|(thread, listed)| (*thread, listed.clone()))
        .collect()
}

fn isnt_unread(listed: &mut Listed) {
    listed.changes(|summary| (summary.unread, summary.unread_because) = (None, None));
}

pub fn whats_new(view: &View, thread: ThreadId, listed: Listed) -> Option<Said> {
    let (index, listing) = (view.index(), &view.mine::<State>().listing);
    let said = said(index, listing, thread, listed);
    let is_same = index.threads.get(&thread) == Some(&said.listed);
    (!is_same || said.knows_its_read).then_some(said)
}

fn put(step: &mut Step, thread: ThreadId, listed: Listed) -> Result<()> {
    store::put(step.tx(), thread, &listed)?;
    let listed = Box::new(listed);
    step.show(News::Thread { thread, listed });
    Ok(())
}

pub fn is_listed(step: &mut Step, said: Said) -> Result<()> {
    if said.knows_its_read {
        owes_no_read(step, said.thread)?;
    }
    put(step, said.thread, said.listed)
}

pub fn when_device_is(
    index: &Index,
    worker: DeviceId,
    info: &WorkerInfo,
) -> Vec<(ThreadId, Listed)> {
    let its = index.threads.iter().filter(|(_, it)| it.worker == worker);
    let now = its.map(|(thread, was)| (thread, was, was.clone().on(*thread, Some(info))));
    now.filter(|(_, was, now)| now != *was)
        .map(|(thread, _, now)| (*thread, now))
        .collect()
}

pub fn device_is(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    for (thread, listed) in when_device_is(step.index(), worker, info) {
        put(step, thread, listed)?;
    }
    Ok(())
}

pub fn join(index: &mut Index) {
    let Index {
        threads, workers, ..
    } = index;
    for (thread, listed) in threads {
        *listed = listed.clone().on(*thread, workers.get(&listed.worker));
    }
}

pub fn is_read(step: &mut Step, thread: ThreadId, upto: u64) -> Result<()> {
    let listed = step.index().threads.get(&thread);
    let mut listed = listed.ok_or(GatewayError::NoThread)?.clone();
    isnt_unread(&mut listed);
    keep(step.tx(), KeptKind::ReadUpto, &thread, Some(&upto))?;
    step.change(move |state: &mut State| {
        state.listing.read.insert(thread, upto);
    });
    put(step, thread, listed)
}

pub fn owes_no_read(step: &mut Step, thread: ThreadId) -> Result<()> {
    keep(step.tx(), KeptKind::ReadUpto, &thread, None::<&u64>)?;
    step.change(move |state: &mut State| {
        state.listing.read.remove(&thread);
    });
    Ok(())
}

pub fn owed_reads(view: &View, on: DeviceId) -> Vec<(ThreadId, u64)> {
    let threads = &view.index().threads;
    let is_there = |thread: &ThreadId| threads.get(thread).is_some_and(|its| its.worker == on);
    let owed = view.mine::<State>().listing.read.iter();
    let its = owed.filter(|(thread, _)| is_there(thread));
    its.map(|(thread, upto)| (*thread, *upto)).collect()
}

pub fn forget(step: &mut Step, thread: ThreadId) -> Result<()> {
    store::forget(step.tx(), thread)?;
    owes_no_read(step, thread)?;
    super::held::forget_thread(step, thread);
    step.show(News::ThreadGone { thread });
    Ok(())
}

pub fn delete(step: &mut Step, thread: ThreadId, on: DeviceId) -> Result<BTreeSet<DeviceId>> {
    let copies = step.mine::<State>().listing.copies.of(thread);
    let all = copies.chain(step.index().threads.get(&thread));
    let elsewhere: BTreeSet<_> = all.map(|its| its.worker).filter(|its| *its != on).collect();
    let beside = others_on_its_computer(step.index(), on);
    for one in [on].iter().chain(&elsewhere).chain(&beside) {
        store::has_to_delete(step.tx(), thread, *one)?;
    }
    starts::is_deleted(step, thread, on)?;
    let gone = elsewhere.clone();
    step.change(move |state: &mut State| {
        for on in gone {
            state.listing.copies.isnt_there(thread, on);
        }
    });
    forget(step, thread)?;
    Ok(elsewhere)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    Itself,
    AsBesideIt,
}

pub fn is_to_delete(view: &View, on: DeviceId) -> Result<BTreeMap<ThreadId, Due>> {
    let beside = others_on_its_computer(view.index(), on);
    view.read(|db| {
        let mut due = BTreeMap::new();
        for one in beside {
            let its = store::deletions(db, one)?.into_iter();
            due.extend(its.map(|thread| (thread, Due::AsBesideIt)));
        }
        let its = store::deletions(db, on)?.into_iter();
        due.extend(its.map(|thread| (thread, Due::Itself)));
        Ok(due)
    })
}

pub fn has_to_delete(step: &Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    Ok(store::has_to_delete(step.tx(), thread, on)?)
}

pub fn has_deleted(step: &Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    Ok(store::has_deleted(step.tx(), thread, on)?)
}

pub struct Left {
    pub thread: ThreadId,
    pub before: Listed,
    pub now: Option<Listed>,
}

pub fn left(step: &mut Step, thread: ThreadId, by: DeviceId) -> Result<Option<Left>> {
    let Some(before) = step.index().threads.get(&thread).cloned() else {
        return Ok(None);
    };
    let mut copies = step.mine::<State>().listing.copies.of(thread);
    let copy = copies.find(|its| its.worker != by && is_in(step.settings(), its.worker));
    let now = match copy.cloned() {
        Some(copy) => Some(takes_over(step, thread, copy)?),
        None => {
            forget(step, thread)?;
            None
        }
    };
    Ok(Some(Left {
        thread,
        before,
        now,
    }))
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<Vec<Left>> {
    let mut all = vec![];
    for thread in threads_of(step.index(), device) {
        all.extend(left(step, thread, device)?);
    }
    store::forget_deletions(step.tx(), device)?;
    has_no_copies(step, device);
    Ok(all)
}

fn takes_over(step: &mut Step, thread: ThreadId, copy: Listed) -> Result<Listed> {
    let on = copy.worker;
    let said = said(step.index(), &step.mine::<State>().listing, thread, copy);
    let listed = said.listed.clone();
    is_listed(step, said)?;
    step.change(move |state: &mut State| state.listing.copies.isnt_there(thread, on));
    Ok(listed)
}

fn has_no_copies(step: &mut Step, device: DeviceId) {
    step.change(move |state: &mut State| state.listing.copies.went(device));
}

pub fn threads_of(index: &Index, device: DeviceId) -> Vec<ThreadId> {
    let threads = index.threads.iter();
    let its = threads.filter(|(_, listed)| listed.worker == device);
    its.map(|(thread, _)| *thread).collect()
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let index = step.index();
    let info = index.workers.get(&new);
    for thread in threads_of(index, old) {
        let listed = Listed {
            worker: new,
            ..index.threads[&thread].clone()
        };
        put(step, thread, listed.on(thread, info))?;
        step.change(move |state: &mut State| state.listing.copies.isnt_there(thread, new));
    }
    store::hand_over_deletions(step.tx(), old, new)?;
    has_no_copies(step, old);
    Ok(())
}

pub fn load(tx: &Tx) -> Result<Listing> {
    Ok(Listing {
        read: kept(tx, KeptKind::ReadUpto)?,
        ..Listing::default()
    })
}
