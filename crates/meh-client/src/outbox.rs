use crate::{to_thread::ToThread, words::sentence};
use meh_link::{
    api::{HeldMessage, Index, Listed, StartThread},
    place,
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    gist,
    id::{DeviceId, EditId, MessageId, ThreadId},
    thread::{Needs, Status, Summary},
};
use serde::{Deserialize, Serialize};
use shelf::Shelf;
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
};

mod errand;
mod shelf;
#[cfg(test)]
mod tests;

pub use errand::{Errand, Outcome};

const MAY_STILL_START_FOR_MS: u64 = 60 * 60 * 1000;
const STARTS_ARE_KNOWN_FOR_MS: u64 = 30 * 24 * 60 * 60 * 1000;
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
        #[serde(default)]
        after: u64,
        seen: u64,
    },
    NewThread(Box<StartThread>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotSent {
    #[serde(rename = "too_late")]
    LeftOver,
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
            Self::LeftOver => "An older version of meh didn't send it.".into(),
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
    #[serde(rename = "edit")]
    WordsOfAnOlderApp,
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
    had_gone_before: bool,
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
    shown_on: Option<DeviceId>,
    #[serde(default)]
    may_be_there: bool,
    #[serde(default)]
    is_reworded: bool,
    #[serde(default, rename = "is_left_over", skip_serializing)]
    was_left_over: bool,
    #[serde(default)]
    not_sent: Option<NotSent>,
    #[serde(default)]
    edits: BTreeSet<EditId>,
    #[serde(default)]
    reworded_by: Option<EditId>,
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
            To::NewThread(start) => {
                let real = index.threads.get(&start.id).filter(|its| !is_starting(its));
                real.map(|its| its.worker).or_else(|| self.shows_on())
            }
        }
    }

    fn shows_on(&self) -> Option<DeviceId> {
        match self.starts()?.on {
            Where::Computer { id } => Some(id),
            Where::Anywhere | Where::Tag { .. } => self.shown_on,
        }
    }

    fn may_run_on(&self, index: &Index) -> Option<Vec<DeviceId>> {
        let start = self.starts().filter(|start| !is_there(index, start.id))?;
        place::may(index, start.project, &start.on).ok()
    }

    fn would_be_listed(&self, index: &Index) -> bool {
        let may = self.may_run_on(index);
        may.is_none_or(|may| may.iter().all(|id| index.device(*id).is_online()))
    }

    fn is_reachable(&self, index: &Index) -> bool {
        if let Some(may) = self.may_run_on(index) {
            return may.iter().any(|id| index.device(*id).is_there());
        }
        let worker = self.worker(index);
        let worker = worker.filter(|id| index.workers.contains_key(id));
        worker.is_none_or(|id| index.device(id).is_there())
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

    fn is_held(&self) -> bool {
        !self.edits.is_empty()
    }

    fn is_taken_away(&self) -> bool {
        self.owed.is_some()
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
        let goes = self.not_sent.is_none();
        listed(start, &self.content, self.shows_on()?, self.at_ms, goes)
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
    pub held: bool,
    #[serde(skip)]
    pub version: u32,
}

fn will_queue(status: &Status) -> bool {
    status.is_in_a_turn()
        || status.your_message_goes_out_ms.is_some()
        || status.needs == Some(Needs::SignIn)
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
    NotChanged(ToThread, String),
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
    pub fn memory() -> Self {
        Self {
            all: vec![],
            shelf: Shelf::memory(),
            shown: BTreeMap::new(),
            marked: BTreeSet::new(),
        }
    }

    pub fn open(folder: PathBuf) -> Self {
        let shelf = Shelf::at(folder);
        let mut all = shelf.read();
        for unsent in &mut all {
            unsent.is_reworded |= unsent.owed == Some(Owed::WordsOfAnOlderApp);
            unsent.owed = unsent.owed.filter(|owed| *owed != Owed::WordsOfAnOlderApp);
            if unsent.was_left_over && unsent.not_sent.is_none() {
                unsent.not_sent = Some(NotSent::LeftOver);
            }
            unsent.may_be_there |= match &unsent.not_sent {
                None | Some(NotSent::Held | NotSent::Alone | NotSent::LeftOver) => true,
                Some(
                    NotSent::Archived | NotSent::Asked | NotSent::MovedOn | NotSent::Refused(_),
                ) => false,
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
        listed: &Listed,
        content: Vec<Block>,
        now_ms: u64,
    ) -> MessageId {
        let queued = will_queue(&listed.status);
        let seq = listed.summary.seq;
        let to = To::Thread {
            thread,
            after: seq,
            seen: seq,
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
        let to = To::NewThread(Box::new(start));
        self.add(gateway, to, Some(worker), content, false, now_ms)
    }

    pub fn take_over(&mut self, before: Before) -> Result<(), String> {
        let mut unsent = Unsent {
            id: before.id,
            gateway: before.gateway,
            at_ms: before.at_ms,
            to: before.to,
            content: before.content,
            shown_on: None,
            may_be_there: true,
            is_reworded: false,
            was_left_over: false,
            not_sent: before.is_yours_to_send.then_some(NotSent::LeftOver),
            edits: BTreeSet::new(),
            reworded_by: None,
            owed: None,
            now: Now::default(),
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
        shown_on: Option<DeviceId>,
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
            shown_on,
            may_be_there: false,
            is_reworded: false,
            was_left_over: false,
            not_sent: None,
            edits: BTreeSet::new(),
            reworded_by: None,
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
        self.holds(id)
    }

    pub fn is_kept(&self, id: MessageId) -> bool {
        let its = self.get(id);
        its.is_some_and(|unsent| unsent.now.unsaved.is_none())
    }

    pub fn is_going(&self, id: MessageId) -> bool {
        self.get(id).is_some_and(|unsent| unsent.now.is_going)
    }

    pub fn reword(&mut self, id: MessageId, text: &str, edit: Option<EditId>, now_ms: u64) {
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
        unsent.is_reworded |= unsent.may_be_there;
        unsent.reworded_by = edit;
        unsent.now.is_changed = unsent.now.is_going;
        unsent.now.version += 1;
        keep(&shelf, unsent);
    }

    pub fn begin_edit(&mut self, id: MessageId, edit: EditId) {
        let shelf = self.shelf.clone();
        let Some(unsent) = self.find(id) else { return };
        unsent.edits.insert(edit);
        keep(&shelf, unsent);
    }

    pub fn leave_edit(&mut self, id: MessageId, edit: EditId) {
        let shelf = self.shelf.clone();
        let Some(unsent) = self.find(id) else { return };
        unsent.edits.remove(&edit);
        unsent.goes_at_once();
        keep(&shelf, unsent);
    }

    pub fn is_held(&self, id: MessageId) -> bool {
        self.get(id).is_some_and(Unsent::is_held)
    }

    pub fn may_be_in_its_thread(&self, id: MessageId) -> bool {
        let its = self.get(id);
        its.is_some_and(|unsent| unsent.may_be_there && unsent.starts().is_none())
    }

    pub fn has_arrived(&mut self, id: MessageId, now_ms: u64) {
        let shelf = self.shelf.clone();
        let its = self.find(id);
        let is_all = |unsent: &&mut Unsent| !unsent.is_reworded && !unsent.is_taken_away();
        let Some(unsent) = its.filter(is_all) else {
            return;
        };
        unsent.now.arrived_ms = Some(now_ms);
        let thread = unsent.thread();
        shelf.forget(id);
        self.let_go_what_was_held(id, thread);
    }

    pub fn remove(&mut self, id: MessageId, now_ms: u64) {
        let Some(unsent) = self.find(id) else { return };
        let owed = match unsent.to {
            To::Thread { .. } => Owed::Remove,
            To::NewThread(_) => Owed::Archive,
        };
        self.take_away(id, owed, now_ms);
    }

    pub fn put_away(&mut self, told: &ToThread, index: &Index, now_ms: u64) -> bool {
        let owed = match told {
            ToThread::ArchiveThread(_) | ToThread::ArchiveAndDrop(_) => Owed::Archive,
            ToThread::DeleteThread(_) => Owed::Delete,
            _ => return false,
        };
        let thread = told.thread();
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
        if unsent.may_be_there {
            (unsent.owed, unsent.not_sent) = (Some(owed), None);
            unsent.edits.clear();
            (unsent.content, unsent.is_reworded) = (vec![], false);
            unsent.at_ms = now_ms;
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
        let was_held = !std::mem::take(&mut unsent.edits).is_empty();
        unsent.is_reworded |= was_held && unsent.may_be_there;
        unsent.now.is_changed |= was_held && unsent.now.is_going;
        (unsent.at_ms, unsent.not_sent, unsent.reworded_by) = (now_ms, None, None);
        unsent.goes_at_once();
        if let To::Thread { thread, seen, .. } = &mut unsent.to
            && let Some(listed) = index.threads.get(thread)
        {
            *seen = listed.summary.seq;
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

    pub fn is_to_send(&self, thread: ThreadId, before_ms: u64) -> bool {
        self.all.iter().any(|unsent| {
            unsent.thread() == thread
                && unsent.at_ms <= before_ms
                && unsent.is_waiting()
                && !unsent.is_held()
                && !unsent.is_taken_away()
        })
    }

    pub fn next(
        &mut self,
        index: &Index,
        now_ms: u64,
        is_held_up: impl Fn(ThreadId, u64) -> bool,
    ) -> Vec<Errand> {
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
            if unsent.is_held() {
                if unsent.starts().is_some() {
                    before.insert(unsent.thread());
                }
                continue;
            }
            let is_its_turn = unsent.owed.is_some() || before.insert(unsent.thread());
            let age = now_ms.saturating_sub(unsent.at_ms);
            let gateway_holds = index.holds_messages && unsent.starts().is_none();
            let can_go = if unsent.owed.is_some() {
                is_there(index, unsent.thread()) && (gateway_holds || unsent.is_reachable(index))
            } else if gateway_holds {
                unsent.belongs_in(index)
            } else {
                let will_be_answered = unsent.will_be_answered(index, now_ms);
                unsent.belongs_in(index) && unsent.is_reachable(index) && will_be_answered
            };
            let is_free = !unsent.now.is_going && unsent.now.next_ms <= now_ms;
            let is_held_up = is_held_up(unsent.thread(), unsent.at_ms);
            if !(is_its_turn && is_free && can_go) || is_held_up {
                continue;
            }
            unsent.now.had_gone_before = unsent.may_be_there;
            unsent.may_be_there = true;
            unsent.now.is_going = true;
            errands.push(Errand {
                id: unsent.id,
                to: unsent.to.clone(),
                content: unsent.content.clone(),
                has_waited: !unsent.now.is_new || age > SENT_AT_ONCE_MS,
                is_reworded: unsent.is_reworded,
                reworded_by: unsent.reworded_by,
                owed: unsent.owed,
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
                let may_be_there = unsent.now.had_gone_before;
                (unsent.not_sent, unsent.now.is_new) = (Some(why.clone()), false);
                unsent.may_be_there = may_be_there;
                unsent.is_reworded &= may_be_there;
                keep(&shelf, unsent);
                self.hold_what_follows(id, thread);
                Some(Notice::NotSent(thread, why))
            }
            Outcome::Arrived { not_reworded } => {
                let is_done = !unsent.is_taken_away() && is_as_it_went;
                if is_done {
                    unsent.now.arrived_ms = Some(now_ms);
                    shelf.forget(id);
                } else {
                    unsent.goes_at_once();
                }
                self.let_go_what_was_held(id, thread);
                let not_reworded = not_reworded.filter(|_| is_done);
                not_reworded.map(|(told, why)| Notice::NotChanged(told, why))
            }
            Outcome::Told { owed, refused } => {
                if unsent.owed != Some(owed) {
                    unsent.goes_at_once();
                    return None;
                }
                self.drop(id);
                refused.map(|(told, why)| Notice::NotChanged(told, why))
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

    pub fn threads(&self) -> impl Iterator<Item = ThreadId> {
        let to_one = self.all.iter().filter(|unsent| unsent.starts().is_none());
        to_one.map(Unsent::thread)
    }

    pub fn tidy(
        &mut self,
        index: &Index,
        not_known: &BTreeSet<ThreadId>,
        gateway: DeviceId,
        now_ms: u64,
    ) -> Vec<Gone> {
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
                let age = now_ms.saturating_sub(unsent.at_ms);
                let would_show = unsent.would_be_listed(index) && unsent.is_reachable(index);
                let never_came = unsent.is_taken_away()
                    && !is_there(index, unsent.thread())
                    && (would_show && age > MAY_STILL_START_FOR_MS
                        || age > STARTS_ARE_KNOWN_FOR_MS);
                if never_came && !unsent.now.is_going {
                    return true;
                }
                let may_be_here = unsent.gateway == gateway && not_known.contains(&unsent.thread());
                let is_kept = is_here
                    || may_be_here
                    || unsent.now.is_going
                    || unsent.now.arrived_ms.is_some();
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

    pub fn stopped(&mut self, thread: ThreadId) {
        for unsent in &mut self.all {
            if unsent.thread() == thread && unsent.now.queued {
                unsent.now.queued = false;
                unsent.now.version += 1;
            }
        }
    }

    pub fn rows(
        &self,
        thread: ThreadId,
        index: &Index,
        gateway: &str,
        is_online: bool,
    ) -> Vec<Row> {
        let still_queues = index
            .threads
            .get(&thread)
            .is_some_and(|listed| will_queue(&listed.status));
        let mut rows = Vec::new();
        let mut seen_ids = BTreeSet::new();
        if let Some(held) = index.held_messages.get(&thread) {
            let worker = index.threads.get(&thread).map(|listed| listed.worker);
            let worker_name = worker
                .and_then(|id| index.state.devices.get(&id))
                .map(|device| device.name.as_str());
            let worker_online = worker.is_some_and(|id| index.device(id).is_online());
            for message in held {
                seen_ids.insert(message.id);
                let waits = if message.not_sent.is_some() {
                    None
                } else if !is_online {
                    Some(format!("Waiting for {gateway}"))
                } else if !worker_online {
                    Some(format!(
                        "Waiting for {}",
                        worker_name.unwrap_or("its device")
                    ))
                } else {
                    None
                };
                rows.push(Row {
                    id: message.id,
                    at_ms: message.at_ms,
                    queued: false,
                    starts: false,
                    goes_back: false,
                    busy: is_online
                        && worker_online
                        && message.edits.is_empty()
                        && message.not_sent.is_none(),
                    waits,
                    not_sent: message.not_sent.clone(),
                    held: !message.edits.is_empty(),
                    version: held_version(message),
                });
            }
        }
        let all = self
            .all
            .iter()
            .filter(|unsent| !unsent.is_taken_away() && !seen_ids.contains(&unsent.id));
        let its = all.filter(|unsent| unsent.thread() == thread);
        rows.extend(its.map(|unsent| {
            let is_away =
                |id: &DeviceId| index.workers.contains_key(id) && !index.device(*id).is_online();
            let device = unsent.worker(index);
            let device = device.filter(|id| is_away(id) || !unsent.can_be_taken(index));
            let device = device.and_then(|id| index.state.devices.get(&id));
            let gateway_holds = index.holds_messages && unsent.starts().is_none();
            let who = match device {
                Some(device) if is_online && !gateway_holds => Some(&*device.name),
                _ => (!is_online || !unsent.now.is_new).then_some(gateway),
            };
            Row {
                id: unsent.id,
                at_ms: unsent.at_ms,
                queued: unsent.now.queued && still_queues,
                starts: unsent.starts().is_some(),
                goes_back: unsent.starts().is_some_and(was_typed_as_new),
                busy: unsent.now.is_going || unsent.now.arrived_ms.is_some(),
                waits: who
                    .filter(|_| unsent.not_sent.is_none())
                    .map(|who| format!("Waiting for {who}")),
                not_sent: unsent.not_sent.as_ref().map(NotSent::why),
                held: unsent.is_held(),
                version: unsent.now.version,
            }
        }));
        rows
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

fn held_version(message: &HeldMessage) -> u32 {
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(&message.content)
        .unwrap_or_default()
        .hash(&mut hasher);
    message.edits.hash(&mut hasher);
    message.not_sent.hash(&mut hasher);
    hasher.finish() as u32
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
            title: gist::title(start.title.as_deref(), content),
            profile: start.profile,
            choice: start.choice.clone(),
            parent: start.parent,
        },
    };
    let mut summary = Summary::not_created_yet(&created, goes).ok()?;
    summary.notes.clone_from(&start.notes);
    Some(Listed::new(worker, start.project, summary))
}
