use super::{Core, Gateway, GatewayError, Result, links::ORDER_LIMIT, store::Store};
use crate::now_ms;
use meh_link::{
    answer::Answer,
    api::{News, ThreadCommand, Threads, Why, order, read_with},
    notification::{ForNotifications, Happened, Notification},
    pairing::DeviceKind,
    shared::Device,
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::sync::oneshot;

const LOOK: Duration = Duration::from_secs(5);
const MINUTE_MS: u64 = 60 * 1000;
const DAY_MS: u64 = 24 * 60 * MINUTE_MS;
pub const TIME_TO_READ_MS: u64 = 5 * MINUTE_MS;
pub const AWAY_AFTER_MS: u64 = 5 * MINUTE_MS;
const GATHER_MS: u64 = MINUTE_MS / 2;
const KEEP_MS: u64 = 30 * DAY_MS;
const NEWS_FOR_MS: u64 = DAY_MS;
const MOST: usize = 5000;
const PAGE: usize = 200;

const KIND: &str = "notifications";
const SEEN: &str = "seen";
const CLEARED: &str = "cleared";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub is: Notification,
    pub rang: bool,
}

#[derive(Default)]
pub struct Rows {
    unread: BTreeMap<ThreadId, Row>,
    put_back: BTreeSet<ThreadId>,
}

impl Rows {
    pub fn open(store: &Store) -> Result<Self> {
        let rows = store.unread_notifications()?.into_iter();
        Ok(Self {
            unread: rows.map(|row| (row.is.thread, row)).collect(),
            put_back: BTreeSet::new(),
        })
    }

    pub fn shown(
        &self,
        store: &Store,
        now_ms: u64,
    ) -> Result<meh_link::notification::Notifications> {
        let came = self.unread.values().filter(|row| row.is.came_ms <= now_ms);
        let mut kept = store.kept::<String, u64>(KIND)?;
        Ok(meh_link::notification::Notifications {
            unread: came.map(|row| (row.is.thread, row.is.clone())).collect(),
            seen_ms: kept.remove(SEEN).unwrap_or_default(),
            cleared_ms: kept.remove(CLEARED).unwrap_or_default(),
        })
    }
}

struct Newest {
    id: String,
    at_ms: u64,
    what: Happened,
}

fn newest(thread: ThreadId, summary: &Summary) -> Option<Newest> {
    let is = |id: String, at_ms, what| {
        Some(Newest {
            id: format!("{thread}-{id}"),
            at_ms,
            what,
        })
    };
    if let Some(why) = summary.archived {
        let by_itself = matches!(why, Archived::Merged | Archived::Closed | Archived::Empty);
        let at = summary.archived_at_ms.filter(|_| by_itself)?;
        let pr = summary.pr.as_ref().map(|pr| pr.number);
        return is(format!("archived-{at}"), at, Happened::Archived { why, pr });
    }
    let since = summary.waiting_since_ms.unwrap_or(summary.last_active_ms);
    if let Some(text) = summary.sign_in.clone() {
        let what = Happened::NeedsYou {
            text,
            sign_in: true,
        };
        return is(format!("signed-out-{since}"), since, what);
    }
    if let Some(question) = summary.question {
        let what = Happened::NeedsYou {
            text: summary.said.clone().unwrap_or_default(),
            sign_in: false,
        };
        return is(format!("asked-{question}"), since, what);
    }
    let over = summary.unread.filter(|_| summary.is_unread())?;
    let text = || {
        let said = summary.unread_because.as_ref().or(summary.said.as_ref());
        said.cloned().unwrap_or_default()
    };
    let what = match summary.now().failed || summary.unread_because.is_some() {
        true => Happened::Failed { text: text() },
        false => Happened::Finished,
    };
    is(format!("over-{over}"), summary.last_active_ms, what)
}

#[derive(Debug, PartialEq)]
enum Next {
    Stay,
    Put(Box<Row>),
    Read,
}

#[derive(Clone, Copy, Default)]
struct Around {
    now_ms: u64,
    is_away: bool,
    is_put_back: bool,
    is_put_away_by_you: bool,
}

fn next(
    row: Option<&Row>,
    before: Option<&Summary>,
    thread: ThreadId,
    summary: &Summary,
    around: Around,
) -> Next {
    let Some(new) = newest(thread, summary) else {
        let still_needs_you = row.is_some_and(|row| row.is.what.needs_you());
        let goes_on_unread = summary.unread.is_some() && !still_needs_you;
        let went_along =
            summary.archived == Some(Archived::WithParent) && !around.is_put_away_by_you;
        return match row {
            Some(_) if !goes_on_unread && !went_along => Next::Read,
            _ => Next::Stay,
        };
    };
    if let Some(row) = row.filter(|row| row.is.id == new.id) {
        if row.is.what == new.what {
            return Next::Stay;
        }
        let mut row = row.clone();
        row.is.what = new.what;
        return Next::Put(Box::new(row));
    }
    let was_there = match before {
        Some(before) => newest(thread, before).is_some_and(|old| old.id == new.id),
        None => around.now_ms.saturating_sub(new.at_ms) > NEWS_FOR_MS,
    };
    if was_there {
        return Next::Stay;
    }
    let finished = new.what == Happened::Finished;
    let came = row.is_some_and(|row| row.is.came_ms <= around.now_ms);
    let came_ms = match finished {
        _ if around.is_put_back => new.at_ms,
        true if !around.is_away && !came => around.now_ms + TIME_TO_READ_MS,
        _ => around.now_ms,
    };
    let is_told_later = summary.unread_because.is_some() && before.is_some();
    let at_ms = match is_told_later {
        true => around.now_ms,
        false => new.at_ms,
    };
    let rang_for_this =
        row.is_some_and(|row| row.rang && row.is.what == Happened::Finished) && finished;
    let is_silent = matches!(new.what, Happened::Archived { .. });
    Next::Put(Box::new(Row {
        rang: around.is_put_back || rang_for_this || is_silent,
        is: Notification {
            id: new.id,
            thread,
            at_ms,
            came_ms,
            read_ms: None,
            what: new.what,
        },
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hearing {
    WasSeen,
    MayBeSeen,
    Rings,
}

impl Hearing {
    fn of(came_ms: u64, last_used_ms: u64, now_ms: u64) -> Self {
        if last_used_ms >= came_ms {
            Self::WasSeen
        } else if is_away(last_used_ms, now_ms) {
            Self::Rings
        } else {
            Self::MayBeSeen
        }
    }
}

fn is_away(last_used_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_used_ms) >= AWAY_AFTER_MS
}

fn is_put_away_by_you(all: &Threads, thread: ThreadId) -> bool {
    let above = |id: &ThreadId| all.get(id)?.summary.parent;
    let mut line = std::iter::successors(Some(thread), above).take(all.len());
    line.any(|id| {
        all.get(&id)
            .is_some_and(|its| its.summary.archived == Some(Archived::ByHand))
    })
}

impl Core {
    fn is_shown(&self, thread: ThreadId) -> bool {
        self.index.notifications.unread.contains_key(&thread)
    }

    fn last_used_ms(&self) -> u64 {
        let devices = &self.index.state.devices;
        let used = self.used.iter();
        let used = used.filter(|(id, _)| devices.get(id).is_some_and(has_a_screen));
        used.map(|(_, at_ms)| *at_ms).max().unwrap_or_default()
    }

    fn is_away(&self, now_ms: u64) -> bool {
        is_away(self.last_used_ms(), now_ms)
    }

    fn who_rings(&self, now_ms: u64) -> Option<DeviceId> {
        let devices = &self.index.state.devices;
        let is_away = self.is_away(now_ms);
        let connected = self.open_apps.keys().filter_map(|id| {
            let device = devices.get(id).filter(|device| has_a_screen(device))?;
            let is_with_you = is_away && device.kind == DeviceKind::Phone;
            Some((is_with_you, self.used.get(id), *id))
        });
        connected.max().map(|(_, _, id)| id)
    }
}

impl Gateway {
    pub(super) fn thread_changed(
        &self,
        core: &mut Core,
        thread: ThreadId,
        before: Option<&Summary>,
    ) -> Result<()> {
        let Some(listed) = core.index.threads.get(&thread) else {
            return Ok(());
        };
        let (summary, worker) = (&listed.summary, listed.worker);
        let around = Around {
            now_ms: now_ms(),
            is_away: core.is_away(now_ms()),
            is_put_back: core.rows.put_back.contains(&thread),
            is_put_away_by_you: is_put_away_by_you(&core.index.threads, thread),
        };
        let unread = summary.unread;
        let is_by_hand = summary.archived == Some(Archived::ByHand)
            && before.is_none_or(|before| before.archived.is_none());
        let row = core.rows.unread.get(&thread);
        match next(row, before, thread, summary, around) {
            Next::Stay => {}
            Next::Read => self.mark_read(core, thread)?,
            Next::Put(row) => {
                let known = core.store.notification(&row.is.id)?;
                if let Some(upto) =
                    unread.filter(|_| known.is_some_and(|it| it.is.read_ms.is_some()))
                {
                    let command = ThreadCommand::Read { upto }.into();
                    let _ = core.send(worker, None, order::Thread { thread, command });
                    return Ok(());
                }
                let last = match core.rows.put_back.remove(&thread) {
                    true => core.store.last_notification(thread)?,
                    false => None,
                };
                let same = last.filter(|last| last.is.at_ms >= row.is.at_ms);
                self.put(core, same.unwrap_or(*row))?;
            }
        }
        if is_by_hand {
            let below = meh_link::api::family(&core.index.threads, thread);
            for thread in below {
                self.mark_read(core, thread)?;
            }
        }
        self.ring(core, now_ms());
        Ok(())
    }

    fn put(&self, core: &mut Core, mut row: Row) -> Result<()> {
        row.is.read_ms = None;
        let thread = row.is.thread;
        if let Some(old) = core.rows.unread.get(&thread)
            && old.is.id != row.is.id
        {
            core.store.remove_notification(&old.is.id)?;
        }
        core.store.put_notification(&row)?;
        core.rows.unread.insert(thread, row);
        self.show(core, thread, now_ms());
        Ok(())
    }

    fn show(&self, core: &mut Core, thread: ThreadId, now_ms: u64) {
        let row = core.rows.unread.get(&thread);
        let is = row.filter(|row| row.is.came_ms <= now_ms);
        let is = is.map(|row| row.is.clone());
        let shown = &mut core.index.notifications.unread;
        let was = match &is {
            Some(is) => shown.insert(thread, is.clone()),
            None => shown.remove(&thread),
        };
        if was != is {
            self.tell(News::Notified {
                thread,
                notification: is.map(Box::new),
            });
        }
    }

    fn mark_read(&self, core: &mut Core, thread: ThreadId) -> Result<()> {
        if core.is_shown(thread) {
            return self.keep_as_read(core, thread);
        }
        if let Some(row) = core.rows.unread.remove(&thread) {
            core.store.remove_notification(&row.is.id)?;
        }
        Ok(())
    }

    fn keep_as_read(&self, core: &mut Core, thread: ThreadId) -> Result<()> {
        if let Some(mut row) = core.rows.unread.remove(&thread) {
            let now = now_ms();
            row.is.came_ms = row.is.came_ms.min(now);
            row.is.read_ms = Some(now);
            core.store.put_notification(&row)?;
            self.show(core, thread, now);
        }
        Ok(())
    }

    pub(super) fn forget_notifications(&self, core: &mut Core, thread: ThreadId) {
        core.rows.put_back.remove(&thread);
        core.rows.unread.remove(&thread);
        if let Err(error) = core.store.remove_notifications_of(thread) {
            meh_telemetry::report!(error, "couldn't forget a thread's notifications");
        }
        self.show(core, thread, now_ms());
    }

    fn read_here(
        &self,
        core: &mut Core,
        device: DeviceId,
        thread: ThreadId,
        upto: u64,
    ) -> Result<Option<oneshot::Receiver<Answer>>> {
        let listed = core.index.threads.get(&thread);
        let mut listed = listed.ok_or(GatewayError::NoThread)?.clone();
        let unread = listed.summary.unread;
        let row = core.rows.unread.get(&thread);
        if unread.is_some_and(|seq| seq > upto) {
            return Ok(None);
        }
        let may_read = row.is_some_and(|row| !row.is.what.needs_you());
        let command = ThreadCommand::Read { upto }.into();
        let read = order::Thread { thread, command };
        let asked = unread.map(|_| core.send(listed.worker, Some(device), read));
        match asked.transpose() {
            Ok(answer) => {
                if may_read {
                    self.mark_read(core, thread)?;
                }
                Ok(answer)
            }
            Err(_) => {
                if may_read {
                    self.keep_as_read(core, thread)?;
                }
                (listed.summary.unread, listed.summary.unread_because) = (None, None);
                core.store.put_thread(thread, &listed)?;
                core.index.threads.insert(thread, listed.clone());
                self.tell(News::Thread {
                    thread,
                    listed: Box::new(listed),
                });
                Ok(None)
            }
        }
    }

    pub(super) async fn read_thread(
        &self,
        device: DeviceId,
        thread: ThreadId,
        upto: u64,
    ) -> Result<()> {
        let asked = {
            let mut core = self.changing()?;
            let below = read_with(&core.index, thread).into_iter();
            let below: Vec<_> = below.filter(|(id, _)| *id != thread).collect();
            let mut asked = vec![self.read_here(&mut core, device, thread, upto)?];
            for (child, upto) in below {
                asked.push(self.read_here(&mut core, device, child, upto)?);
            }
            asked
        };
        hear_back(asked.into_iter().flatten()).await;
        Ok(())
    }

    pub(super) fn put_back(&self, thread: ThreadId) -> Result<bool> {
        let mut core = self.changing()?;
        let listed = core.index.threads.get(&thread);
        if listed.is_none_or(|listed| listed.summary.archived.is_none()) {
            core.rows.put_back.insert(thread);
            return Ok(false);
        }
        if let Some(last) = core.store.last_notification(thread)? {
            self.put(&mut core, last)?;
        }
        Ok(true)
    }

    pub async fn change_notifications(
        &self,
        device: DeviceId,
        change: ForNotifications,
    ) -> Result<()> {
        match change {
            ForNotifications::Seen => {
                let at_ms = now_ms();
                let mut core = self.changing()?;
                core.store.keep(KIND, &SEEN, Some(&at_ms))?;
                core.index.notifications.seen_ms = at_ms;
                self.tell(News::NotificationsSeen { at_ms });
                Ok(())
            }
            ForNotifications::Read { ids } => {
                let asked = self.read_these(&mut *self.changing()?, device, &ids)?;
                hear_back(asked).await;
                Ok(())
            }
            ForNotifications::Clear { ids } => {
                let asked = {
                    let mut core = self.changing()?;
                    let asked = self.read_these(&mut core, device, &ids)?;
                    self.clear(&mut core)?;
                    asked
                };
                hear_back(asked).await;
                Ok(())
            }
        }
    }

    fn read_these(
        &self,
        core: &mut Core,
        device: DeviceId,
        ids: &[String],
    ) -> Result<Vec<oneshot::Receiver<Answer>>> {
        let rows = core.rows.unread.values();
        let its = rows
            .filter(|row| !row.is.what.needs_you() && ids.contains(&row.is.id))
            .map(|row| row.is.thread);
        let mut asked = vec![];
        for thread in its.collect::<Vec<_>>() {
            let listed = core.index.threads.get(&thread);
            let upto = listed.and_then(|its| its.summary.unread);
            asked.extend(self.read_here(core, device, thread, upto.unwrap_or_default())?);
        }
        Ok(asked)
    }

    fn clear(&self, core: &mut Core) -> Result<()> {
        let at_ms = now_ms().max(core.index.notifications.cleared_ms + 1);
        core.store.keep(KIND, &CLEARED, Some(&at_ms))?;
        core.index.notifications.cleared_ms = at_ms;
        self.tell(News::NotificationsCleared { at_ms });
        Ok(())
    }

    pub fn notifications(&self, before: Option<&str>, limit: usize) -> Result<Vec<Notification>> {
        let core = self.core();
        let limit = limit.clamp(1, PAGE);
        let unread = &core.rows.unread;
        let hidden = unread.keys().filter(|id| !core.is_shown(**id)).count();
        let cleared_ms = core.index.notifications.cleared_ms;
        let rows = core
            .store
            .notifications(before, limit + hidden, cleared_ms)?;
        let came = rows
            .into_iter()
            .map(|row| row.is)
            .filter(|is| is.read_ms.is_some() || core.is_shown(is.thread));
        Ok(came.take(limit).collect())
    }

    pub fn is_here(&self, device: DeviceId) {
        self.core().used.insert(device, now_ms());
    }

    fn ring(&self, core: &mut Core, now_ms: u64) {
        let rows = core.rows.unread.values();
        let due = rows.filter(|row| !row.rang && row.is.came_ms <= now_ms);
        let (finished, others): (Vec<_>, Vec<_>) =
            due.partition(|row| row.is.what == Happened::Finished);
        let last_used_ms = core.last_used_ms();
        let due = |hearing| {
            let rows = finished.iter();
            rows.filter(move |row| Hearing::of(row.is.came_ms, last_used_ms, now_ms) == hearing)
        };
        let threads = |hearing| due(hearing).map(|row| row.is.thread).collect::<Vec<_>>();
        let gathered = due(Hearing::Rings).map(|row| row.is.came_ms).min();
        let (seen, finished) = (threads(Hearing::WasSeen), threads(Hearing::Rings));
        let others: Vec<_> = others.iter().map(|row| row.is.clone()).collect();
        let app = core.who_rings(now_ms);
        for is in others {
            let is_told = is_sign_in(&is.what) && core.has_rung_for_the_same_account(is.thread);
            if !is_told {
                let Some(app) = app else { continue };
                let (why, text) = match is.what {
                    Happened::NeedsYou { text, .. } => (Why::NeedsYou, text),
                    Happened::Failed { text } => (Why::Failed, text),
                    _ => continue,
                };
                self.alert(app, why, text, vec![is.thread]);
            }
            self.rang(core, is.thread);
        }
        for thread in seen {
            self.rang(core, thread);
        }
        let has_gathered = gathered.is_some_and(|since| now_ms.saturating_sub(since) >= GATHER_MS);
        if let Some(app) = app.filter(|_| has_gathered) {
            let text = finished_words(core, &finished);
            self.alert(app, Why::Finished, text, finished.clone());
            for thread in finished {
                self.rang(core, thread);
            }
        }
    }

    fn rang(&self, core: &mut Core, thread: ThreadId) {
        let Some(row) = core.rows.unread.get_mut(&thread) else {
            return;
        };
        row.rang = true;
        if let Err(error) = core.store.put_notification(row) {
            meh_telemetry::report!(error, "couldn't save that a notification rang");
        }
    }

    fn alert(&self, app: DeviceId, why: Why, text: String, threads: Vec<ThreadId>) {
        let Some(&thread) = threads.first() else {
            return;
        };
        tracing::info!(%app, ?why, threads = threads.len(), "told an app to ring");
        let threads = match threads.len() {
            1 => vec![],
            _ => threads,
        };
        let alert = News::Alert {
            thread,
            why,
            text,
            threads,
        };
        let _ = self.0.news.send((Some(app), alert));
    }

    pub async fn watch_notifications(self) {
        let mut pruned = None;
        loop {
            let now = now_ms();
            self.look_at_notifications(now);
            if pruned.is_none_or(|at| now.saturating_sub(at) >= DAY_MS / 24) {
                pruned = Some(now);
                self.prune_notifications(now);
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    pub fn look_at_notifications(&self, now_ms: u64) {
        let Ok(mut core) = self.changing() else {
            return;
        };
        let rows = core.rows.unread.iter();
        let came =
            rows.filter(|(thread, row)| row.is.came_ms <= now_ms && !core.is_shown(**thread));
        for thread in came.map(|(thread, _)| *thread).collect::<Vec<_>>() {
            self.show(&mut core, thread, now_ms);
        }
        self.ring(&mut core, now_ms);
    }

    pub fn prune_notifications(&self, now_ms: u64) {
        let Ok(mut core) = self.changing() else {
            return;
        };
        let oldest = now_ms.saturating_sub(KEEP_MS);
        let pruned = core.store.prune_notifications(oldest, MOST);
        let left = pruned.and_then(|()| core.store.unread_notifications());
        let left: BTreeSet<_> = match left {
            Ok(left) => left.into_iter().map(|row| row.is.thread).collect(),
            Err(error) => {
                meh_telemetry::report!(error, "couldn't clear old notifications");
                return;
            }
        };
        let gone = core.rows.unread.keys().filter(|id| !left.contains(id));
        for thread in gone.copied().collect::<Vec<_>>() {
            core.rows.unread.remove(&thread);
            self.show(&mut core, thread, now_ms);
        }
    }
}

async fn hear_back(asked: impl IntoIterator<Item = oneshot::Receiver<Answer>>) {
    for answer in asked {
        let _ = tokio::time::timeout(ORDER_LIMIT, answer).await;
    }
}

fn is_sign_in(what: &Happened) -> bool {
    matches!(what, Happened::NeedsYou { sign_in: true, .. })
}

fn finished_words(core: &Core, threads: &[ThreadId]) -> String {
    let title = |id| core.index.threads.get(id).map(|its| &*its.summary.title);
    match threads {
        [_] => "Finished".to_owned(),
        _ => threads
            .iter()
            .filter_map(title)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

impl Core {
    fn has_rung_for_the_same_account(&self, thread: ThreadId) -> bool {
        let account = |id: &ThreadId| {
            let listed = self.index.threads.get(id)?;
            Some((listed.worker, listed.summary.profile))
        };
        let own = account(&thread);
        let mut rung = self.rows.unread.iter().filter(|(_, row)| row.rang);
        rung.any(|(id, row)| is_sign_in(&row.is.what) && account(id) == own)
    }
}

fn has_a_screen(device: &Device) -> bool {
    matches!(device.kind, DeviceKind::App | DeviceKind::Phone)
}

#[cfg(test)]
mod tests;
