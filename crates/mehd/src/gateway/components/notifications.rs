mod flagged;
mod here;
mod news;
pub mod push;
mod requests;
mod ringing;
mod store;
mod updated;

pub use flagged::{found_on, has_flags};
#[cfg(test)]
pub use news::whats_news;
pub use push::{enqueue as enqueue_push, enqueue_clear as enqueue_push_clear};
pub use requests::routes;
#[cfg(test)]
pub use requests::{register_push, say_what_rings};
pub use ringing::{Due, Ringing, due, settle, was_paired, who_rings};
pub use updated::have_updated;

use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        kept::{self, KeptKind},
    },
    shared::threads::Turned,
};
use meh_link::{
    api::{
        Listed, News, Threads,
        notifications::{
            Happened, ListNotifications, Notification, NotificationPage, PushRegistration,
            SayWhatRings,
        },
    },
    keys::DeviceKey,
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use news::{Around, Next, next};
use ringing::{is_away, last_used_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use store::{Asked, Entry, Place, Which};

const MINUTE_MS: u64 = 60 * 1000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const KEEP_MS: u64 = 30 * 24 * HOUR_MS;
const MOST: usize = 5000;
const USUAL: usize = 50;
const MOST_ON_A_PAGE: usize = 200;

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
    rings: BTreeMap<DeviceId, SayWhatRings>,
    push: BTreeMap<DeviceId, PushRegistration>,
    flagged_through: BTreeMap<DeviceId, u64>,
    pending_pushes: BTreeMap<String, push::PendingPush>,
    http: push::Http,
    key: push::Signer,
    is_failing: bool,
}

impl State {
    pub fn is_used(&mut self, client: DeviceId, now_ms: u64) {
        self.used.insert(client, now_ms);
    }

    pub fn says_what_rings(&mut self, client: DeviceId, rings: SayWhatRings) {
        self.rings.insert(client, rings);
    }
}

#[cfg(test)]
impl State {
    pub fn has_heard_of(&self, client: DeviceId) -> bool {
        self.used.contains_key(&client) || self.rings.contains_key(&client)
    }

    pub fn whoever_has_it_open(&self) -> Self {
        Self {
            used: BTreeMap::new(),
            rings: BTreeMap::new(),
            ..self.clone()
        }
    }
}

pub fn load(tx: &Tx, key: DeviceKey) -> Result<State> {
    let is_an_account = |row: &Row| matches!(row.is.what, Happened::NeedsYou { sign_in: true, .. });
    let rows = store::unread(tx)?.into_iter();
    let rows = rows.filter(|row| !is_an_account(row));
    let push = kept::kept::<DeviceId, PushRegistration>(tx, KeptKind::PushRegistration)?;
    Ok(State {
        unread: rows.map(|row| (row.is.thread, row)).collect(),
        push,
        flagged_through: kept::kept(tx, KeptKind::FlaggedThrough)?,
        key: push::Signer::from(key),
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
    here::show(view);
    match view.read(store::unread_flags) {
        Ok(unread) if unread.is_empty() => {}
        Ok(unread) => view.show(News::Flags { unread }),
        Err(error) => meh_telemetry::report!(error, "couldn't read what was flagged"),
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

struct Now<'a> {
    known: &'a Threads,
    turned: BTreeMap<ThreadId, &'a Listed>,
}

impl<'a> Now<'a> {
    fn after(known: &'a Threads, turned: &'a [Turned]) -> Self {
        let turned = turned.iter().map(|its| (its.thread, &its.now)).collect();
        Self { known, turned }
    }

    fn get(&self, thread: ThreadId) -> Option<(ThreadId, &'a Listed)> {
        let turned = self.turned.get(&thread).copied();
        Some((thread, turned.or_else(|| self.known.get(&thread))?))
    }

    fn and_above(&self, thread: ThreadId) -> impl Iterator<Item = (ThreadId, &'a Listed)> {
        let parent = |(_, its): &(ThreadId, &Listed)| self.get(its.summary.parent?);
        let most = self.known.len() + self.turned.len() + 1;
        std::iter::successors(self.get(thread), parent).take(most)
    }

    fn is_put_away_by_you(&self, thread: ThreadId) -> bool {
        let mut line = self.and_above(thread);
        line.any(|(_, its)| is_by_hand(its))
    }
}

fn is_by_hand(listed: &Listed) -> bool {
    listed.summary.archived == Some(Archived::ByHand)
}

pub fn threads_changed(step: &mut Step, turned: &[Turned]) -> Result<()> {
    let put_back = step.mine::<State>().put_back.clone();
    changed(step, turned, &put_back)
}

pub fn is_marked_unread(step: &mut Step, turned: &[Turned]) -> Result<()> {
    let put_back = turned.iter().map(|its| its.thread).collect();
    changed(step, turned, &put_back)
}

fn changed(step: &mut Step, turned: &[Turned], put_back: &BTreeSet<ThreadId>) -> Result<()> {
    let now = Now::after(&step.index().threads, turned);
    let dropped = drop_below_put_away(step, turned, &now)?;
    for its in turned {
        let row = step.mine::<State>().unread.get(&its.thread);
        let row = row.filter(|_| !dropped.contains(&its.thread));
        let is_put_away = now.is_put_away_by_you(its.thread);
        has_changed(step, its, row, put_back.contains(&its.thread), is_put_away)?;
    }
    Ok(())
}

fn drop_below_put_away(
    step: &mut Step,
    turned: &[Turned],
    now: &Now,
) -> Result<BTreeSet<ThreadId>> {
    let by_hand = turned
        .iter()
        .filter(|its| its.was_put_away() && is_by_hand(&its.now));
    let by_hand: BTreeSet<_> = by_hand.map(|its| its.thread).collect();
    if by_hand.is_empty() {
        return Ok(BTreeSet::new());
    }
    let is_below = |thread: &ThreadId| {
        let mut above = now.and_above(*thread).skip(1);
        above.any(|(above, _)| by_hand.contains(&above))
    };
    let unread = step.mine::<State>().unread.keys().copied();
    let below: BTreeSet<_> = unread.filter(is_below).collect();
    for thread in &below {
        drop_or_read(step, *thread)?;
    }
    Ok(below)
}

fn has_changed(
    step: &mut Step,
    turned: &Turned,
    row: Option<&Row>,
    is_put_back: bool,
    is_put_away_by_you: bool,
) -> Result<()> {
    let (thread, before, after) = (turned.thread, turned.before.as_ref(), &turned.now);
    let (state, index, now_ms) = (step.mine::<State>(), step.index(), step.now_ms());
    let summary = &after.summary;
    let around = Around {
        now_ms,
        is_away: is_away(last_used_ms(state, index), now_ms),
        is_put_back,
        is_put_away_by_you,
    };
    match next(row, before, thread, after, around) {
        Next::Stay => {}
        Next::Read => drop_or_read(step, thread)?,
        Next::Put(row) => {
            let known = store::one(step.tx(), &row.is.id)?;
            let was_read = known.is_some_and(|known| known.is.read_ms.is_some());
            let asks_again = summary.asks_something()
                && before.is_some_and(|before| !before.summary.asks_something());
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
    here::forget(step, |last| last.thread == thread)?;
    isnt_unread(step, thread);
    step.change(move |state: &mut State| {
        state.put_back.remove(&thread);
    });
    Ok(())
}

pub fn set_push(
    step: &mut Step,
    device: DeviceId,
    registration: Option<PushRegistration>,
) -> Result<()> {
    kept::keep(
        step.tx(),
        KeptKind::PushRegistration,
        &device,
        registration.as_ref(),
    )?;
    step.change(move |state: &mut State| match registration {
        Some(registration) => {
            state.push.insert(device, registration);
        }
        None => {
            state.push.remove(&device);
        }
    });
    Ok(())
}

pub(super) fn clear_push(step: &mut Step, device: DeviceId) -> Result<()> {
    set_push(step, device, None)
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    flagged::forget_device(step, device)?;
    here::forget(step, |last| last.device == device)?;
    kept::keep(
        step.tx(),
        KeptKind::PushRegistration,
        &device,
        None::<&PushRegistration>,
    )?;
    step.change(move |state: &mut State| {
        state.used.remove(&device);
        state.rings.remove(&device);
        state.push.remove(&device);
        state.pending_pushes.retain(|_, item| item.device != device);
    });
    Ok(())
}

fn see(step: &mut Step) -> Result<()> {
    let at_ms = step.now_ms();
    kept::keep(step.tx(), KeptKind::Notifications, &SEEN, Some(&at_ms))?;
    step.show(News::NotificationsSeen { at_ms });
    Ok(())
}

pub fn clear(step: &mut Step) -> Result<()> {
    let had = &step.index().notifications;
    let at_ms = step.now_ms().max(had.updated_ms).max(had.cleared_ms + 1);
    kept::keep(step.tx(), KeptKind::Notifications, &CLEARED, Some(&at_ms))?;
    step.show(News::NotificationsCleared { at_ms });
    Ok(())
}

pub fn list(view: &View, asked: &ListNotifications) -> Result<NotificationPage> {
    page(
        view,
        asked,
        asked.limit.unwrap_or(USUAL).clamp(1, MOST_ON_A_PAGE),
    )
}

pub fn read_flags(step: &mut Step, ids: &[String], upto_ms: Option<u64>) -> Result<()> {
    flagged::read(step, ids, upto_ms)
}

fn page(view: &View, asked: &ListNotifications, limit: usize) -> Result<NotificationPage> {
    let shown = &view.index().notifications;
    let is_shown = |thread: &ThreadId| shown.unread.contains_key(thread);
    let unread = view.mine::<State>().unread.keys();
    let hidden = unread.filter(|thread| !is_shown(thread)).count();
    let wanted = Asked {
        after: asked.after.as_deref().and_then(Place::read),
        limit: limit + hidden + 1,
        which: match (asked.flags, asked.only_security) {
            (false, _) => Which::WithoutFlags,
            (true, false) => Which::All,
            (true, true) => Which::OnlySecurity,
        },
    };
    let rows = view.read(|db| store::page(db, &wanted, shown.cleared_ms))?;
    let came = rows.into_iter().filter(|entry| match entry {
        Entry::Thread(row) => row.is.read_ms.is_some() || is_shown(&row.is.thread),
        Entry::Update(_) | Entry::Flag(_) => true,
    });
    let mut came: Vec<_> = came.collect();
    let has_more = came.len() > limit;
    came.truncate(limit);
    let next = came.last().filter(|_| has_more);
    let next = next.map(|entry| entry.place().to_string());
    let (mut items, mut updates, mut flags) = (vec![], vec![], vec![]);
    for entry in came {
        match entry {
            Entry::Thread(row) => items.push(row.is),
            Entry::Update(logged) => updates.push(logged.shown()),
            Entry::Flag(flagged) => flags.push(flagged.is),
        }
    }
    let of_flags = flags.iter().filter_map(|is| is.flag.thread);
    let threads = items.iter().map(|is| is.thread).chain(of_flags);
    let not_on_the_list = view.not_on_the_list(threads);
    Ok(NotificationPage {
        items,
        updates,
        flags,
        copied_keys: BTreeMap::new(),
        next,
        not_on_the_list,
    })
}

pub fn starts_to_fail(view: &mut View, is_failing: bool) -> bool {
    let was_failing = std::mem::replace(&mut view.mine_mut::<State>().is_failing, is_failing);
    is_failing && !was_failing
}

pub fn drop_old(step: &mut Step) -> Result<()> {
    let before_ms = step.now_ms().saturating_sub(KEEP_MS);
    store::drop_old(step.tx(), before_ms, MOST)?;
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
