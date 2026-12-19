use crate::words::sentence;
use meh_link::{
    api::{Index, Listed, StartThread, ThreadCommand, WorkerInfo},
    place,
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    gist,
    id::{DeviceId, MessageId, ThreadId},
    thread::{Need, Summary},
};
use serde::{Deserialize, Serialize};
use shelf::Shelf;
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    path::{Path, PathBuf},
};

mod errand;
mod shelf;
#[cfg(test)]
mod tests;

pub use errand::{Errand, Outcome};

const GOES_BY_ITSELF_FOR_MS: u64 = 10 * 60 * 1000;
const MAY_STILL_START_FOR_MS: u64 = 60 * 60 * 1000;
const SENT_AT_ONCE_MS: u64 = 10 * 1000;
const SHOWN_ONCE_ARRIVED_MS: u64 = 10 * 1000;
const ELSEWHERE_FOR_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const SAYS_WHAT_IT_HAS_WITHIN_MS: u64 = 30 * 1000;
const TRIES_AFTER_MS: [u64; 5] = [2_000, 5_000, 15_000, 30_000, 60_000];

pub fn folder(home: &Path) -> PathBuf {
    home.join("outbox")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum To {
    Thread {
        thread: ThreadId,
        after: u64,
        seen: u64,
    },
    NewThread(Box<StartThread>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotSent {
    TooLate,
    Archived,
    Asked,
    MovedOn,
    Held,
    Alone,
    Refused(String),
}

impl NotSent {
    pub fn why(&self) -> String {
        match self {
            Self::TooLate => "It waited over 10 minutes.".into(),
            Self::Archived => "This thread was archived.".into(),
            Self::Asked => "There's a question first.".into(),
            Self::MovedOn => "There's a newer message.".into(),
            Self::Held => "The one before it wasn't sent.".into(),
            Self::Alone => "The one before it was removed.".into(),
            Self::Refused(why) => sentence(why),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owed {
    Edit,
    Remove,
    Archive,
    Delete,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Now {
    is_new: bool,
    queued: bool,
    is_going: bool,
    arrived_ms: Option<u64>,
    tries: usize,
    next_ms: u64,
    version: u32,
    unsaved: Option<String>,
    is_told: bool,
    is_changed: bool,
    may_be_there: bool,
    cant_since_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    pub id: MessageId,
    gateway: DeviceId,
    at_ms: u64,
    pub to: To,
    pub content: Vec<Block>,
    #[serde(default)]
    pub chosen: Option<Where>,
    #[serde(default)]
    not_sent: Option<NotSent>,
    #[serde(default)]
    owed: Option<Owed>,
    #[serde(skip)]
    now: Now,
}

impl Unsent {
    pub fn thread(&self) -> ThreadId {
        match &self.to {
            To::Thread { thread, .. } => *thread,
            To::NewThread(start) => start.id,
        }
    }

    fn starts(&self) -> Option<&StartThread> {
        match &self.to {
            To::NewThread(start) => Some(start),
            To::Thread { .. } => None,
        }
    }

    fn worker(&self, index: &Index) -> Option<DeviceId> {
        match &self.to {
            To::Thread { thread, .. } => index.threads.get(thread).map(|it| it.worker),
            To::NewThread(start) => match start.on {
                Where::Computer { id } => Some(id),
                Where::Anywhere | Where::Tag { .. } => None,
            },
        }
    }

    fn is_reachable(&self, index: &Index) -> bool {
        let worker = self.worker(index).and_then(|id| index.workers.get(&id));
        worker.is_none_or(WorkerInfo::takes_messages)
    }

    fn can_be_taken(&self, index: &Index) -> bool {
        match self.starts() {
            Some(start) if !is_there(index, start.id) => {
                place::pick(index, start.project, start.profile, None, &start.on).is_ok()
            }
            _ => self.is_reachable(index),
        }
    }

    fn will_be_answered(&mut self, index: &Index, now_ms: u64) -> bool {
        if self.can_be_taken(index) || !self.is_reachable(index) {
            self.now.cant_since_ms = None;
            return true;
        }
        let since = *self.now.cant_since_ms.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= SAYS_WHAT_IT_HAS_WITHIN_MS
    }

    fn is_taken_away(&self) -> bool {
        self.owed.is_some_and(|owed| owed != Owed::Edit)
    }

    fn goes_at_once(&mut self) {
        (self.now.tries, self.now.next_ms) = (0, 0);
    }

    fn is_waiting(&self) -> bool {
        self.now.arrived_ms.is_none() && self.not_sent.is_none()
    }

    fn belongs_in(&self, index: &Index) -> bool {
        match &self.to {
            To::Thread { thread, .. } => index.threads.contains_key(thread),
            To::NewThread(start) => {
                index.threads.contains_key(&start.id)
                    || index.state.projects.contains_key(&start.project)
            }
        }
    }

    fn listed(&self) -> Option<Listed> {
        let start = self.starts()?;
        let Where::Computer { id } = start.on else {
            return None;
        };
        let goes = self.not_sent.is_none();
        listed(start, &self.content, id, self.at_ms, goes)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Row {
    pub id: MessageId,
    pub at_ms: u64,
    pub queued: bool,
    pub starts: bool,
    pub goes_back: bool,
    pub busy: bool,
    pub waits: Option<String>,
    pub not_sent: Option<String>,
    #[serde(skip)]
    pub version: u32,
}

fn will_queue(summary: &Summary) -> bool {
    let now = summary.now();
    now.is_in_a_turn()
        || summary.your_message_goes_out_at_ms().is_some()
        || now.needs == Some(Need::SignIn)
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Sending"))]
pub struct Item<'a> {
    #[serde(flatten)]
    pub row: &'a Row,
    pub content: &'a [Block],
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    NotSent(ThreadId, NotSent),
    NotChanged(ThreadId, ThreadCommand, String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Gone {
    Thread,
    Project,
    Gateway,
}

pub struct Before {
    pub gateway: DeviceId,
    pub id: MessageId,
    pub at_ms: u64,
    pub to: To,
    pub content: Vec<Block>,
    pub is_yours_to_send: bool,
}

pub struct Outbox {
    shelf: Shelf,
    all: Vec<Unsent>,
    shown: BTreeMap<ThreadId, Listed>,
    marked: BTreeSet<ThreadId>,
}

impl Outbox {
    pub fn open(folder: PathBuf) -> Self {
        let shelf = Shelf::at(folder);
        let mut all = shelf.read();
        for unsent in &mut all {
            unsent.now.may_be_there = match &unsent.not_sent {
                None | Some(NotSent::Held) => true,
                Some(NotSent::Refused(_)) => false,
                Some(_) => unsent.starts().is_some(),
            };
        }
        Self {
            all,
            shelf,
            shown: BTreeMap::new(),
            marked: BTreeSet::new(),
        }
    }

    pub fn say(
        &mut self,
        gateway: DeviceId,
        thread: ThreadId,
        summary: &Summary,
        content: Vec<Block>,
        now_ms: u64,
    ) -> MessageId {
        let queued = will_queue(summary);
        let to = To::Thread {
            thread,
            after: summary.seq,
            seen: summary.seq,
        };
        self.add(gateway, to, None, content, queued, now_ms)
    }

    pub fn start(
        &mut self,
        gateway: DeviceId,
        mut start: StartThread,
        worker: DeviceId,
        now_ms: u64,
    ) -> MessageId {
        let content = std::mem::take(&mut start.content);
        let chosen = std::mem::replace(&mut start.on, Where::Computer { id: worker });
        let to = To::NewThread(Box::new(start));
        self.add(gateway, to, Some(chosen), content, false, now_ms)
    }

    pub fn take_over(&mut self, before: Before, now_ms: u64) -> Result<(), String> {
        let too_late = now_ms.saturating_sub(GOES_BY_ITSELF_FOR_MS + 1);
        let at_ms = match before.is_yours_to_send {
            true => before.at_ms.min(too_late),
            false => before.at_ms,
        };
        let mut unsent = Unsent {
            id: before.id,
            gateway: before.gateway,
            at_ms,
            to: before.to,
            content: before.content,
            chosen: None,
            not_sent: None,
            owed: None,
            now: Now {
                may_be_there: true,
                ..Now::default()
            },
        };
        let starts = |unsent: &Unsent| unsent.starts().map(|start| start.id);
        let is_known = |known: &Unsent| {
            let is_same_start = starts(known).is_some() && starts(known) == starts(&unsent);
            known.id == unsent.id || is_same_start
        };
        if self.all.iter().any(is_known) {
            return Ok(());
        }
        keep(&self.shelf, &mut unsent);
        if let Some(error) = unsent.now.unsaved {
            return Err(error);
        }
        self.all.push(unsent);
        Ok(())
    }

    fn add(
        &mut self,
        gateway: DeviceId,
        to: To,
        chosen: Option<Where>,
        content: Vec<Block>,
        queued: bool,
        now_ms: u64,
    ) -> MessageId {
        let mut unsent = Unsent {
            id: MessageId::made_at(now_ms),
            gateway,
            at_ms: now_ms,
            to,
            content,
            chosen,
            not_sent: None,
            owed: None,
            now: Now {
                is_new: true,
                queued,
                ..Now::default()
            },
        };
        keep(&self.shelf, &mut unsent);
        self.try_now();
        let id = unsent.id;
        self.all.push(unsent);
        id
    }

    fn find(&mut self, id: MessageId) -> Option<&mut Unsent> {
        let mut all = self.all.iter_mut();
        all.find(|unsent| unsent.id == id && unsent.now.arrived_ms.is_none())
    }

    pub fn get(&self, id: MessageId) -> Option<&Unsent> {
        let mut all = self.all.iter();
        all.find(|unsent| unsent.id == id && !unsent.is_taken_away())
    }

    pub fn holds(&self, id: MessageId) -> bool {
        let its = self.get(id);
        its.is_some_and(|unsent| unsent.now.arrived_ms.is_none())
    }

    pub fn is_unsent(&self, id: MessageId) -> bool {
        self.holds(id) && self.get(id).is_some_and(|unsent| unsent.owed.is_none())
    }

    pub fn is_kept(&self, id: MessageId) -> bool {
        let its = self.get(id);
        its.is_some_and(|unsent| unsent.now.unsaved.is_none())
    }

    pub fn is_going(&self, id: MessageId) -> bool {
        self.get(id).is_some_and(|unsent| unsent.now.is_going)
    }

    pub fn reword(&mut self, id: MessageId, text: &str, now_ms: u64) {
        let shelf = self.shelf.clone();
        let Some(unsent) = self.find(id) else { return };
        let is_text = |block: &Block| matches!(block, Block::Text { .. });
        let mut content: Vec<_> = unsent.content.clone();
        content.retain(|block| !is_text(block));
        if !text.trim().is_empty() {
            content.push(Block::text(text.trim()));
        }
        if content.is_empty() {
            return self.remove(id, now_ms);
        }
        unsent.content = content;
        unsent.now.is_changed = unsent.now.is_going;
        unsent.now.version += 1;
        keep(&shelf, unsent);
    }

    pub fn remove(&mut self, id: MessageId, now_ms: u64) {
        let Some(unsent) = self.find(id) else { return };
        let owed = match unsent.to {
            To::Thread { .. } => Owed::Remove,
            To::NewThread(_) => Owed::Archive,
        };
        self.take_away(id, owed, now_ms);
    }

    pub fn put_away(
        &mut self,
        thread: ThreadId,
        command: &ThreadCommand,
        index: &Index,
        now_ms: u64,
    ) -> bool {
        let owed = match command {
            ThreadCommand::Archive { .. } => Owed::Archive,
            ThreadCommand::Delete => Owed::Delete,
            _ => return false,
        };
        let mut all = self.all.iter();
        let start = all.find(|unsent| {
            unsent.starts().is_some_and(|start| start.id == thread)
                && unsent.now.arrived_ms.is_none()
        });
        let Some(id) = start.map(|unsent| unsent.id) else {
            return false;
        };
        if is_there(index, thread) {
            self.drop(id);
            return false;
        }
        self.take_away(id, owed, now_ms);
        true
    }

    fn take_away(&mut self, id: MessageId, owed: Owed, now_ms: u64) {
        let shelf = self.shelf.clone();
        let Some(thread) = self.find(id).map(|unsent| unsent.thread()) else {
            return;
        };
        let after = self.all.iter_mut().skip_while(|unsent| unsent.id != id);
        let mut after = after.skip(1).filter(|unsent| unsent.thread() == thread);
        let next = after.next();
        if let Some(next) = next.filter(|next| next.not_sent == Some(NotSent::Held)) {
            next.not_sent = Some(NotSent::Alone);
            keep(&shelf, next);
        }
        let Some(unsent) = self.find(id) else { return };
        if unsent.now.may_be_there {
            (unsent.owed, unsent.not_sent) = (Some(owed), None);
            (unsent.content, unsent.at_ms) = (vec![], now_ms);
            unsent.goes_at_once();
            keep(&shelf, unsent);
        } else {
            self.drop(id);
        }
    }

    fn drop(&mut self, id: MessageId) {
        self.shelf.forget(id);
        self.all.retain(|unsent| unsent.id != id);
    }

    pub fn send_now(&mut self, id: MessageId, index: &Index, now_ms: u64) {
        let shelf = self.shelf.clone();
        let Some(unsent) = self.find(id) else { return };
        (unsent.at_ms, unsent.not_sent) = (now_ms, None);
        unsent.goes_at_once();
        let may_be_there = unsent.now.may_be_there;
        if let To::Thread {
            thread,
            after,
            seen,
        } = &mut unsent.to
            && let Some(listed) = index.threads.get(thread)
        {
            *seen = listed.summary.seq;
            if !may_be_there {
                *after = *seen;
            }
        }
        keep(&shelf, unsent);
    }

    fn try_now(&mut self) {
        for unsent in &mut self.all {
            unsent.now.next_ms = 0;
        }
    }

    pub fn is_back(&mut self) {
        for unsent in &mut self.all {
            unsent.now.is_new = false;
        }
        self.try_now();
    }

    pub fn is_waiting(&self) -> bool {
        self.all.iter().any(|unsent| unsent.not_sent.is_none())
    }

    pub fn waiting(&self, gateway: DeviceId) -> usize {
        let its = self.all.iter().filter(|unsent| {
            unsent.gateway == gateway && unsent.is_waiting() && unsent.owed.is_none()
        });
        its.count()
    }

    pub fn not_sent(&self) -> BTreeSet<ThreadId> {
        let all = self.all.iter().filter(|unsent| unsent.not_sent.is_some());
        all.map(Unsent::thread).collect()
    }

    pub fn next(&mut self, index: &Index, own: DeviceId, now_ms: u64) -> Vec<Errand> {
        self.all.retain(|unsent| {
            let arrived = unsent.now.arrived_ms;
            arrived.is_none_or(|at| now_ms.saturating_sub(at) < SHOWN_ONCE_ARRIVED_MS)
        });
        for unsent in &mut self.all {
            let has_started = unsent
                .starts()
                .is_some_and(|start| is_there(index, start.id));
            if has_started && unsent.not_sent.take().is_some() {
                unsent.goes_at_once();
                keep(&self.shelf, unsent);
            }
        }
        let mut before = BTreeSet::new();
        let mut errands = vec![];
        for unsent in self.all.iter_mut().filter(|unsent| unsent.is_waiting()) {
            let is_its_turn = unsent.owed.is_some() || before.insert(unsent.thread());
            let age = now_ms.saturating_sub(unsent.at_ms);
            let is_late = age > GOES_BY_ITSELF_FOR_MS;
            let can_go = if unsent.owed.is_some() {
                is_there(index, unsent.thread()) && unsent.is_reachable(index)
            } else {
                let will_be_answered = unsent.will_be_answered(index, now_ms);
                unsent.belongs_in(index)
                    && unsent.is_reachable(index)
                    && (is_late || will_be_answered)
            };
            let is_free = !unsent.now.is_going && unsent.now.next_ms <= now_ms;
            if !(is_its_turn && is_free && can_go) {
                continue;
            }
            unsent.now.may_be_there = true;
            unsent.now.is_going = true;
            let real = index.threads.get(&unsent.thread());
            let real = real.filter(|listed| !is_starting(listed));
            errands.push(Errand {
                id: unsent.id,
                to: unsent.to.clone(),
                content: unsent.content.clone(),
                own,
                written_ms: unsent.at_ms,
                looks_first: !unsent.now.is_new || age > SENT_AT_ONCE_MS,
                owed: unsent.owed,
                is_late,
                is_there: real.is_some(),
                question: real.and_then(|listed| listed.summary.question),
            });
        }
        errands
    }

    pub fn went(&mut self, id: MessageId, outcome: Outcome, now_ms: u64) -> Option<Notice> {
        let shelf = self.shelf.clone();
        let unsent = self.find(id)?;
        let thread = unsent.thread();
        let is_as_it_went = !unsent.now.is_changed;
        (unsent.now.is_going, unsent.now.is_changed) = (false, false);
        match outcome {
            Outcome::Unsure => {
                let wait = TRIES_AFTER_MS[unsent.now.tries.min(TRIES_AFTER_MS.len() - 1)];
                unsent.now.tries += 1;
                unsent.now.next_ms = now_ms + wait;
                unsent.now.is_new = false;
                if unsent.now.unsaved.is_some() {
                    keep(&shelf, unsent);
                }
                None
            }
            Outcome::NotSent(_) if unsent.is_taken_away() => {
                self.drop(id);
                None
            }
            Outcome::NotSent(why) => {
                let may_still_start =
                    unsent.starts().is_some() && !matches!(why, NotSent::Refused(_));
                unsent.not_sent = Some(why.clone());
                (unsent.now.is_new, unsent.now.may_be_there) = (false, may_still_start);
                keep(&shelf, unsent);
                self.hold_what_follows(id, thread);
                Some(Notice::NotSent(thread, why))
            }
            Outcome::Arrived { as_written } => {
                if unsent.is_taken_away() {
                    unsent.goes_at_once();
                } else if as_written && is_as_it_went {
                    unsent.now.arrived_ms = Some(now_ms);
                    shelf.forget(id);
                } else {
                    unsent.owed = Some(Owed::Edit);
                    unsent.goes_at_once();
                    keep(&shelf, unsent);
                }
                self.let_go_what_was_held(id, thread);
                None
            }
            Outcome::Told { owed, refused } => {
                if unsent.owed != Some(owed) || !is_as_it_went {
                    unsent.goes_at_once();
                    return None;
                }
                if owed == Owed::Edit {
                    unsent.now.arrived_ms = Some(now_ms);
                    shelf.forget(id);
                } else {
                    self.drop(id);
                }
                refused.map(|(command, why)| Notice::NotChanged(thread, command, why))
            }
        }
    }

    fn let_go_what_was_held(&mut self, id: MessageId, thread: ThreadId) {
        let after = self.all.iter_mut().skip_while(|unsent| unsent.id != id);
        let after = after.skip(1).filter(|unsent| unsent.thread() == thread);
        for unsent in after.take_while(|unsent| unsent.not_sent == Some(NotSent::Held)) {
            unsent.not_sent = None;
            keep(&self.shelf, unsent);
        }
    }

    fn hold_what_follows(&mut self, id: MessageId, thread: ThreadId) {
        let after = self.all.iter_mut().skip_while(|unsent| unsent.id != id);
        let its = after.filter(|unsent| {
            unsent.thread() == thread && unsent.is_waiting() && unsent.owed.is_none()
        });
        for unsent in its {
            unsent.not_sent = Some(NotSent::Held);
            keep(&self.shelf, unsent);
        }
    }

    pub fn couldnt_keep(&mut self) -> Option<String> {
        let mut all = self.all.iter_mut();
        let its = all.find(|unsent| {
            unsent.now.unsaved.is_some()
                && !unsent.is_taken_away()
                && !unsent.now.is_told
                && !unsent.now.is_going
                && unsent.now.arrived_ms.is_none()
        })?;
        its.now.is_told = true;
        its.now.unsaved.clone()
    }

    pub fn tidy(&mut self, index: &Index, gateway: DeviceId, now_ms: u64) -> Vec<Gone> {
        for unsent in &mut self.all {
            let has_moved = unsent.gateway != gateway && unsent.belongs_in(index);
            if has_moved && unsent.now.arrived_ms.is_none() {
                unsent.gateway = gateway;
                keep(&self.shelf, unsent);
            }
        }
        let starting: BTreeSet<_> = self
            .all
            .iter()
            .filter_map(|unsent| Some(unsent.starts()?.id))
            .collect();
        let gone: Vec<_> = self
            .all
            .extract_if(.., |unsent| {
                let is_here = unsent.belongs_in(index)
                    || (unsent.starts().is_none() && starting.contains(&unsent.thread()));
                let is_old = now_ms.saturating_sub(unsent.at_ms) > ELSEWHERE_FOR_MS;
                let never_came = unsent.is_taken_away()
                    && !is_there(index, unsent.thread())
                    && unsent.is_reachable(index)
                    && now_ms.saturating_sub(unsent.at_ms) > MAY_STILL_START_FOR_MS;
                if never_came && !unsent.now.is_going {
                    return true;
                }
                let is_kept = is_here || unsent.now.is_going || unsent.now.arrived_ms.is_some();
                !is_kept && (unsent.gateway == gateway || is_old)
            })
            .collect();
        let mut told = vec![];
        for unsent in gone {
            self.shelf.forget(unsent.id);
            if unsent.owed.is_some() {
                continue;
            }
            told.push(match unsent.to {
                _ if unsent.gateway != gateway => Gone::Gateway,
                To::Thread { .. } => Gone::Thread,
                To::NewThread(_) => Gone::Project,
            });
        }
        told
    }

    pub fn show(&mut self, index: &mut Index) -> bool {
        let before = (
            std::mem::take(&mut self.shown),
            std::mem::take(&mut self.marked),
        );
        for thread in before.0.keys() {
            if index.threads.get(thread).is_some_and(is_starting) {
                index.threads.remove(thread);
            }
        }
        for unsent in self.all.iter().filter(|unsent| !unsent.is_taken_away()) {
            let Some(listed) = unsent.listed().filter(|_| unsent.belongs_in(index)) else {
                continue;
            };
            let thread = unsent.thread();
            if let Entry::Vacant(free) = index.threads.entry(thread) {
                free.insert(listed.clone());
                self.shown.insert(thread, listed);
            }
        }
        self.marked = self.not_sent();
        (&self.shown, &self.marked) != (&before.0, &before.1)
    }

    pub fn rows(
        &self,
        thread: ThreadId,
        index: &Index,
        gateway: &str,
        is_online: bool,
    ) -> Vec<Row> {
        let all = self.all.iter().filter(|unsent| !unsent.is_taken_away());
        let its = all.filter(|unsent| unsent.thread() == thread);
        its.map(|unsent| {
            let is_away = |id: &DeviceId| index.workers.get(id).is_some_and(|info| !info.online);
            let device = unsent.worker(index);
            let device = device.filter(|id| is_away(id) || !unsent.can_be_taken(index));
            let device = device.and_then(|id| index.state.devices.get(&id));
            let who = match device {
                Some(device) if is_online => Some(&*device.name),
                _ => (!is_online || !unsent.now.is_new).then_some(gateway),
            };
            Row {
                id: unsent.id,
                at_ms: unsent.at_ms,
                queued: unsent.now.queued,
                starts: unsent.starts().is_some(),
                goes_back: unsent.starts().is_some_and(was_typed_as_new),
                busy: unsent.now.is_going
                    || unsent.now.arrived_ms.is_some()
                    || unsent.owed.is_some(),
                waits: who
                    .filter(|_| unsent.not_sent.is_none())
                    .map(|who| format!("Waiting for {who}")),
                not_sent: unsent.not_sent.as_ref().map(NotSent::why),
                version: unsent.now.version,
            }
        })
        .collect()
    }

    pub fn was_refused_by(&mut self, gateway: DeviceId) {
        self.all.retain(|unsent| unsent.gateway != gateway);
        self.shelf.forget_all_but(&self.all);
    }

    pub fn forget_all(&mut self) {
        self.all.clear();
        self.shelf.forget_all_but(&self.all);
    }
}

fn keep(shelf: &Shelf, unsent: &mut Unsent) {
    unsent.now.unsaved = shelf.keep(unsent).err().map(|error| error.to_string());
    if unsent.now.unsaved.is_some() && unsent.is_taken_away() {
        shelf.forget(unsent.id);
    }
    if let Some(error) = &unsent.now.unsaved {
        tracing::warn!(
            "exception.message" = error,
            "couldn't keep an unsent message"
        );
    }
}

fn was_typed_as_new(start: &StartThread) -> bool {
    start.title.is_none() && start.notes.is_empty()
}

fn says(content: &[Block]) -> Vec<&str> {
    let texts = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.trim()),
        _ => None,
    });
    texts.collect()
}

fn is_there(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| !is_starting(listed))
}

pub fn is_starting(listed: &Listed) -> bool {
    listed.summary.seq == 0
}

fn listed(
    start: &StartThread,
    content: &[Block],
    worker: DeviceId,
    now_ms: u64,
    goes: bool,
) -> Option<Listed> {
    let created = Event {
        seq: 1,
        at_ms: now_ms,
        kind: EventKind::Created {
            title: (start.title.clone()).unwrap_or_else(|| gist::title(content)),
            profile: start.profile,
            choice: start.choice.clone(),
            parent: start.parent,
        },
    };
    let mut summary = Summary::not_created_yet(&created, goes).ok()?;
    summary.notes.clone_from(&start.notes);
    Some(Listed {
        worker,
        project: start.project,
        summary,
    })
}
