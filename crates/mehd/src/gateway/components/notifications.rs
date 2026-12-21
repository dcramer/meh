mod news;
mod requests;
mod ringing;
mod store;

#[cfg(test)]
pub use news::whats_news;
#[cfg(test)]
pub use requests::list_notifications;
pub use requests::routes;
pub use ringing::{Due, due, settle, who_rings};

use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        kept::{self, KeptKind},
    },
};
use meh_link::api::{
    Listed, News, Threads, family,
    notifications::{Happened, Notification, NotificationPage},
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use news::{Around, Next, next};
use ringing::{is_away, last_used_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MINUTE_MS: u64 = 60 * 1000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const KEEP_MS: u64 = 30 * 24 * HOUR_MS;
const MOST: usize = 5000;

const SEEN: &str = "seen";
const CLEARED: &str = "cleared";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Row {
    is: Notification,
    rang: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    unread: BTreeMap<ThreadId, Row>,
    put_back: BTreeSet<ThreadId>,
    used: BTreeMap<DeviceId, u64>,
    dropped_old_ms: Option<u64>,
    is_failing: bool,
}

impl State {
    pub fn is_used(&mut self, client: DeviceId, now_ms: u64) {
        self.used.insert(client, now_ms);
    }
}

#[cfg(test)]
impl State {
    pub fn has_used(&self, client: DeviceId) -> bool {
        self.used.contains_key(&client)
    }

    pub fn whoever_used_it(&self) -> Self {
        Self {
            used: BTreeMap::new(),
            ..self.clone()
        }
    }
}

pub fn load(tx: &Tx) -> Result<State> {
    let is_an_account = |row: &Row| matches!(row.is.what, Happened::NeedsYou { sign_in: true, .. });
    let rows = store::unread(tx)?.into_iter();
    let rows = rows.filter(|row| !is_an_account(row));
    Ok(State {
        unread: rows.map(|row| (row.is.thread, row)).collect(),
        ..State::default()
    })
}

pub fn show(view: &mut View, now_ms: u64) {
    match view.read(|db| kept::kept::<String, u64>(db, KeptKind::Notifications)) {
        Ok(kept) => {
            if let Some(at_ms) = kept.get(SEEN).copied() {
                view.show(News::NotificationsSeen { at_ms });
            }
            if let Some(at_ms) = kept.get(CLEARED).copied() {
                view.show(News::NotificationsCleared { at_ms });
            }
        }
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read when notifications were cleared");
        }
    }
    show_what_came(view, now_ms);
}

pub fn show_what_came(view: &mut View, now_ms: u64) {
    let shown = &view.index().notifications.unread;
    let rows = view.mine::<State>().unread.values();
    let came = rows.filter(|row| row.is.came_ms <= now_ms && !shown.contains_key(&row.is.thread));
    let came: Vec<_> = came.map(|row| row.is.clone()).collect();
    for is in came {
        view.show(News::Notified {
            thread: is.thread,
            notification: Some(Box::new(is)),
        });
    }
}

fn is_put_away_by_you(all: &Threads, thread: ThreadId, listed: &Listed) -> bool {
    let above = |id: ThreadId| all.get(&id).filter(|_| id != thread);
    let parent = |its: &&Listed| its.summary.parent.and_then(above);
    let mut line = std::iter::successors(Some(listed), parent).take(all.len() + 1);
    line.any(|its| its.summary.archived == Some(Archived::ByHand))
}

pub fn thread_changed(
    step: &mut Step,
    thread: ThreadId,
    before: Option<&Listed>,
    after: &Listed,
) -> Result<()> {
    let is_put_back = step.mine::<State>().put_back.contains(&thread);
    changed(step, thread, before, after, is_put_back)
}

pub fn is_marked_unread(
    step: &mut Step,
    thread: ThreadId,
    before: &Listed,
    after: &Listed,
) -> Result<()> {
    changed(step, thread, Some(before), after, true)
}

fn changed(
    step: &mut Step,
    thread: ThreadId,
    before: Option<&Listed>,
    after: &Listed,
    is_put_back: bool,
) -> Result<()> {
    let (state, index, now_ms) = (step.mine::<State>(), step.index(), step.now_ms());
    let summary = &after.summary;
    let around = Around {
        now_ms,
        is_away: is_away(last_used_ms(state, index), now_ms),
        is_put_back,
        is_put_away_by_you: is_put_away_by_you(&index.threads, thread, after),
    };
    match next(state.unread.get(&thread), before, thread, after, around) {
        Next::Stay => {}
        Next::Read => drop_or_read(step, thread)?,
        Next::Put(row) => {
            let known = store::one(step.tx(), &row.is.id)?;
            let was_read = known.is_some_and(|known| known.is.read_ms.is_some());
            let asks_again = summary.question.is_some()
                && before.is_some_and(|before| before.summary.question.is_none());
            if was_read && summary.unread.is_some() && !asks_again {
                return Ok(());
            }
            let last = match is_put_back {
                true => store::last(step.tx(), thread)?,
                false => None,
            };
            let same = last.filter(|last| last.is.at_ms >= row.is.at_ms);
            put(step, same.unwrap_or(*row))?;
            step.change(move |state: &mut State| {
                state.put_back.remove(&thread);
            });
        }
    }
    let is_by_hand = summary.archived == Some(Archived::ByHand)
        && before.is_none_or(|before| before.summary.archived.is_none());
    if is_by_hand {
        for below in family(&index.threads, thread) {
            drop_or_read(step, below)?;
        }
    }
    Ok(())
}

fn keep(step: &mut Step, row: Row) -> Result<()> {
    store::put(step.tx(), &row)?;
    step.change(move |state: &mut State| {
        state.unread.insert(row.is.thread, row);
    });
    Ok(())
}

fn put(step: &mut Step, mut row: Row) -> Result<()> {
    row.is.read_ms = None;
    let old = step.mine::<State>().unread.get(&row.is.thread);
    if let Some(old) = old.filter(|old| old.is.id != row.is.id) {
        store::remove(step.tx(), &old.is.id)?;
    }
    let is = Some(&row.is).filter(|is| is.came_ms <= step.now_ms());
    tell(step, row.is.thread, is.cloned());
    keep(step, row)
}

fn tell(step: &mut Step, thread: ThreadId, is: Option<Notification>) {
    if step.index().notifications.unread.get(&thread) != is.as_ref() {
        step.show(News::Notified {
            thread,
            notification: is.map(Box::new),
        });
    }
}

fn isnt_unread(step: &mut Step, thread: ThreadId) {
    tell(step, thread, None);
    step.change(move |state: &mut State| {
        state.unread.remove(&thread);
    });
}

fn drop_or_read(step: &mut Step, thread: ThreadId) -> Result<()> {
    if step.index().notifications.unread.contains_key(&thread) {
        return keep_as_read(step, thread);
    }
    if let Some(row) = step.mine::<State>().unread.get(&thread) {
        store::remove(step.tx(), &row.is.id)?;
        isnt_unread(step, thread);
    }
    Ok(())
}

fn keep_as_read(step: &mut Step, thread: ThreadId) -> Result<()> {
    let Some(mut row) = step.mine::<State>().unread.get(&thread).cloned() else {
        return Ok(());
    };
    row.is.came_ms = row.is.came_ms.min(step.now_ms());
    row.is.read_ms = Some(step.now_ms());
    store::put(step.tx(), &row)?;
    isnt_unread(step, thread);
    Ok(())
}

pub fn read(step: &mut Step, thread: ThreadId) -> Result<()> {
    let row = step.mine::<State>().unread.get(&thread);
    if row.is_none_or(|row| row.is.what.needs_you()) {
        return Ok(());
    }
    drop_or_read(step, thread)
}

pub fn threads_of(step: &Step, ids: &[String]) -> Vec<ThreadId> {
    let ids: BTreeSet<_> = ids.iter().collect();
    let rows = step.mine::<State>().unread.values();
    let its = rows.filter(|row| !row.is.what.needs_you() && ids.contains(&row.is.id));
    its.map(|row| row.is.thread).collect()
}

pub fn put_back(step: &mut Step, thread: ThreadId) -> Result<bool> {
    let listed = step.index().threads.get(&thread);
    if listed.is_none_or(|listed| listed.summary.archived.is_none()) {
        step.change(move |state: &mut State| {
            state.put_back.insert(thread);
        });
        return Ok(false);
    }
    if let Some(last) = store::last(step.tx(), thread)? {
        put(step, last)?;
    }
    Ok(true)
}

pub fn forget(step: &mut Step, thread: ThreadId) -> Result<()> {
    store::forget(step.tx(), thread)?;
    isnt_unread(step, thread);
    step.change(move |state: &mut State| {
        state.put_back.remove(&thread);
    });
    Ok(())
}

pub fn forget_device(step: &mut Step, device: DeviceId) {
    step.change(move |state: &mut State| {
        state.used.remove(&device);
    });
}

fn see(step: &mut Step) -> Result<()> {
    let at_ms = step.now_ms();
    kept::keep(step.tx(), KeptKind::Notifications, &SEEN, Some(&at_ms))?;
    step.show(News::NotificationsSeen { at_ms });
    Ok(())
}

pub fn clear(step: &mut Step) -> Result<()> {
    let before = step.index().notifications.cleared_ms;
    let at_ms = step.now_ms().max(before + 1);
    kept::keep(step.tx(), KeptKind::Notifications, &CLEARED, Some(&at_ms))?;
    step.show(News::NotificationsCleared { at_ms });
    Ok(())
}

fn page(view: &View, after: Option<&str>, limit: usize) -> Result<NotificationPage> {
    let shown = &view.index().notifications;
    let is_shown = |thread: &ThreadId| shown.unread.contains_key(thread);
    let unread = view.mine::<State>().unread.keys();
    let hidden = unread.filter(|thread| !is_shown(thread)).count();
    let rows = view.read(|db| store::page(db, after, limit + hidden + 1, shown.cleared_ms))?;
    let came = rows.into_iter().map(|row| row.is);
    let came = came.filter(|is| is.read_ms.is_some() || is_shown(&is.thread));
    let mut items: Vec<_> = came.collect();
    let has_more = items.len() > limit;
    items.truncate(limit);
    let next = items.last().filter(|_| has_more).map(|is| is.id.clone());
    let not_on_the_list = view.not_on_the_list(items.iter().map(|is| is.thread));
    Ok(NotificationPage {
        items,
        next,
        not_on_the_list,
    })
}

pub fn may_have_old(view: &mut View, now_ms: u64) -> bool {
    let last = &mut view.mine_mut::<State>().dropped_old_ms;
    let is_due = last.is_none_or(|last| now_ms.abs_diff(last) >= HOUR_MS);
    if is_due {
        *last = Some(now_ms);
    }
    is_due
}

pub fn starts_to_fail(view: &mut View, is_failing: bool) -> bool {
    let was_failing = std::mem::replace(&mut view.mine_mut::<State>().is_failing, is_failing);
    is_failing && !was_failing
}

pub fn drop_old(step: &mut Step, now_ms: u64) -> Result<()> {
    store::drop_old(step.tx(), now_ms.saturating_sub(KEEP_MS), MOST)?;
    let left = store::unread(step.tx())?;
    let left: BTreeSet<_> = left.into_iter().map(|row| row.is.thread).collect();
    let unread = step.mine::<State>().unread.keys();
    for thread in unread.filter(|thread| !left.contains(thread)) {
        isnt_unread(step, *thread);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
