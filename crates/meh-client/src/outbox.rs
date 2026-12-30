use crate::{
    attachments,
    compose::{self, Start},
    drafts::{Attached, Origin, Written},
    local::{
        LocalStore,
        collections::{Picture, Pictures},
    },
    thread_commands::ToThread,
};
use meh_link::{
    api::{
        HeldMessage, Index, Listed, NotSent, SpaceSummary, StartThread, agents::EVERY_DEVICE_TAKES,
    },
    habitat::HabitatKind,
    placement,
    shared::Where,
};
use meh_proto::{
    command,
    content::{Block, Card, Data, Looks, texts},
    event::{Event, EventKind, ModelChoice, ReplyTo, Sender},
    excerpt,
    id::{DeviceId, DraftId, EditId, MessageId, ProfileId, SpaceId, ThreadId},
    thread::{Needs, Status, Summary},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Instant,
};
use storage::{FLUSHES_WITHIN, Shelf};

mod delivery;
mod storage;
#[cfg(test)]
mod tests;

pub use delivery::{Errand, Outcome};

const MAY_STILL_START_FOR_MS: u64 = 60 * 60 * 1000;
const SENT_AT_ONCE_MS: u64 = 10 * 1000;
const SHOWN_ONCE_ARRIVED_MS: u64 = 10 * 1000;
const COMMAND_SHOWN_ONCE_ARRIVED_MS: u64 = 2 * 1000;
const ELSEWHERE_FOR_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const TRIES_AFTER_MS: [u64; 5] = [2_000, 5_000, 15_000, 30_000, 60_000];

pub fn folder(home: &Path) -> PathBuf {
    home.join("outbox")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum To {
    Thread {
        thread: ThreadId,
        seen: u64,
    },
    NewThread(
        #[serde(serialize_with = "save_start", deserialize_with = "load_start")] Box<StartThread>,
    ),
    Space {
        space: SpaceId,
        thread: ThreadId,
        profile: Option<ProfileId>,
        choice: Option<ModelChoice>,
        seen: u64,
    },
    ArtifactMessage {
        artifact: meh_proto::id::LivingArtifactId,
        artifact_name: String,
        thread: ThreadId,
        seen: u64,
    },
}

#[derive(Serialize, Deserialize)]
struct SavedStart {
    #[serde(flatten)]
    start: StartThread,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_chat: bool,
}

fn save_start<S: serde::Serializer>(start: &StartThread, to: S) -> Result<S::Ok, S::Error> {
    let is_chat = start.target.is_chat();
    if !is_chat {
        return start.serialize(to);
    }
    let mut start = start.clone();
    start.target = meh_link::legacy_chats::as_project(start.target);
    SavedStart { start, is_chat }.serialize(to)
}

fn load_start<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Box<StartThread>, D::Error> {
    let SavedStart { mut start, is_chat } = SavedStart::deserialize(from)?;
    if is_chat && let Some(project) = start.target.project() {
        start.target = meh_proto::id::ChatId::from_project(project).into();
    }
    Ok(Box::new(start))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owed {
    Remove,
    Archive,
    Delete,
    DeleteKeepingArtifacts,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Now {
    is_new: bool,
    queued: bool,
    is_going: bool,
    is_preparing: bool,
    is_kept: bool,
    save_gen: u64,
    pending_files: Vec<Attached>,
    prepared_slot: Arc<OnceLock<Arc<Vec<Block>>>>,
    arrived_ms: Option<u64>,
    tries: usize,
    next_ms: u64,
    version: u32,
    unsaved: Option<String>,
    is_told: bool,
    is_changed: bool,
    had_gone_before: bool,
    has_left: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unsent {
    pub id: MessageId,
    gateway: DeviceId,
    at_ms: u64,
    pub to: To,
    pub content: Arc<Vec<Block>>,
    #[serde(default)]
    may_be_there: bool,
    #[serde(default)]
    is_reworded: bool,
    #[serde(default)]
    not_sent: Option<NotSent>,
    #[serde(default)]
    edits: BTreeSet<EditId>,
    #[serde(default)]
    reworded_by: Option<EditId>,
    #[serde(default)]
    owed: Option<Owed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<ReplyTo>,
    #[serde(skip)]
    now: Now,
}

impl Unsent {
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    pub fn pending_files(&self) -> &[Attached] {
        &self.now.pending_files
    }

    pub fn prepared_slot(&self) -> Arc<OnceLock<Arc<Vec<Block>>>> {
        Arc::clone(&self.now.prepared_slot)
    }

    pub fn is_preparing(&self) -> bool {
        self.now.is_preparing
    }

    pub fn thread(&self) -> ThreadId {
        match &self.to {
            To::Thread { thread, .. }
            | To::Space { thread, .. }
            | To::ArtifactMessage { thread, .. } => *thread,
            To::NewThread(start) => start.id,
        }
    }

    fn starts(&self) -> Option<&StartThread> {
        match &self.to {
            To::NewThread(start) => Some(start),
            To::Thread { .. } | To::Space { .. } | To::ArtifactMessage { .. } => None,
        }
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

    fn is_command(&self) -> bool {
        let text = texts(&self.content).next();
        text.is_some_and(|text| command::split(text).is_some())
    }

    fn is_waiting(&self) -> bool {
        self.now.arrived_ms.is_none() && self.not_sent.is_none()
    }

    fn resolve_start(&mut self, state: &meh_link::shared::State) -> bool {
        let To::NewThread(start) = &mut self.to else {
            return false;
        };
        let target = state.resolve_target(start.target);
        let changed = target != start.target;
        start.target = target;
        changed
    }

    fn belongs_in(&self, index: &Index) -> bool {
        match &self.to {
            To::Thread { thread, .. } | To::ArtifactMessage { thread, .. } => {
                is_known(index, *thread)
            }
            To::Space { space, .. } => has_space(index, *space),
            To::NewThread(start) => {
                let target = index.state.resolve_target(start.target);
                is_known(index, start.id) || index.state.has_target(target)
            }
        }
    }

    fn can_go(&self, index: &Index) -> bool {
        let waits_for_its_device = match &self.to {
            To::Space { space, thread, .. } => {
                let its = index.spaces.get(space).filter(|its| !its.unavailable);
                let is_away = its.is_some_and(|its| !index.device(its.owner_device_id).is_there());
                !is_there(index, *thread) && is_away
            }
            _ => false,
        };
        self.belongs_in(index) && !waits_for_its_device
    }

    fn listed(&self, index: &Index) -> Option<Listed> {
        let goes = self.not_sent.is_none();
        listed(index, self.starts()?, &self.content, None, self.at_ms, goes)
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
    pub waits_for: Option<String>,
    pub handed_to: Option<String>,
    pub is_only_here: bool,
    pub not_sent: Option<String>,
    pub held: bool,
    pub from: Option<Sender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub artifact: Option<meh_proto::living_artifact::ArtifactMessageOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub reply_to: Option<ReplyTo>,
    #[serde(skip)]
    pub version: u32,
}

pub fn runs_on(index: &Index, thread: ThreadId) -> Option<DeviceId> {
    match index.starting.get(&thread) {
        Some(its) => its.on.or(named(&its.start.on)),
        None => index.threads.get(&thread).map(|listed| listed.worker),
    }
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
    Space,
    Gateway,
}

pub struct Outbox {
    shelf: Shelf,
    shelf_generation: u64,
    local: Option<LocalStore>,
    all: Vec<Unsent>,
    shown: BTreeMap<ThreadId, Listed>,
    marked: BTreeSet<ThreadId>,
    space_starts: BTreeMap<SpaceId, Start>,
}

impl Outbox {
    pub fn memory() -> Self {
        Self {
            all: vec![],
            shelf: Shelf::memory(),
            shelf_generation: 0,
            local: None,
            shown: BTreeMap::new(),
            marked: BTreeSet::new(),
            space_starts: BTreeMap::new(),
        }
    }

    pub fn open(folder: PathBuf) -> Self {
        let shelf = Shelf::at(folder);
        let mut all = shelf.read();
        for unsent in &mut all {
            unsent.now.is_kept = true;
            unsent.may_be_there |= match &unsent.not_sent {
                None
                | Some(
                    NotSent::Held
                    | NotSent::Alone
                    | NotSent::LeftOver
                    | NotSent::Taken
                    | NotSent::WriterRemoved
                    | NotSent::Unknown,
                ) => true,
                Some(
                    NotSent::Archived | NotSent::Asked | NotSent::MovedOn | NotSent::Refused(_),
                ) => false,
            };
        }
        Self {
            all,
            shelf,
            shelf_generation: 0,
            local: None,
            shown: BTreeMap::new(),
            marked: BTreeSet::new(),
            space_starts: BTreeMap::new(),
        }
    }

    pub fn set_wake(&mut self, wake: Box<dyn Fn() + Send + Sync>) {
        self.shelf.set_wake(wake);
    }

    pub fn set_local(&mut self, local: LocalStore) {
        self.local = Some(local);
    }

    pub fn flush(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        let deadline = Instant::now() + FLUSHES_WITHIN;
        for _ in 0..4 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.shelf.flush_within(left) {
                break;
            }
            let (drained, followed_up, _) = self.poll_saved_inner();
            notices.extend(drained);
            if !followed_up {
                break;
            }
        }
        notices
    }

    pub fn poll_saved(&mut self) -> Vec<Notice> {
        self.poll_saved_inner().0
    }

    pub fn poll_saved_with_change(&mut self) -> (Vec<Notice>, bool) {
        let (notices, _, changed) = self.poll_saved_inner();
        (notices, changed)
    }

    fn poll_saved_inner(&mut self) -> (Vec<Notice>, bool, bool) {
        let mut notices = Vec::new();
        let mut followed_up = false;
        let mut changed = false;
        for saved in self.shelf.drain_saved() {
            if saved.generation != self.shelf_generation {
                self.shelf.forget(saved.id);
                followed_up = true;
                continue;
            }
            let Some(pos) = self
                .all
                .iter()
                .position(|unsent| unsent.id == saved.id && unsent.now.arrived_ms.is_none())
            else {
                if self.get(saved.id).is_none() {
                    self.shelf.forget(saved.id);
                    followed_up = true;
                }
                continue;
            };
            let thread = self.all[pos].thread();
            let was_prepared = saved.prepared.is_some();
            if let Some(prepared) = saved.prepared {
                if self.all[pos].is_taken_away() {
                    continue;
                }
                self.all[pos].now.is_preparing = false;
                changed = true;
                match prepared {
                    Ok(mut blocks) => {
                        blocks.extend(self.all[pos].content.iter().cloned());
                        self.all[pos].content = Arc::new(blocks);
                        self.all[pos].now.pending_files.clear();
                        self.all[pos].now.version += 1;
                    }
                    Err(why) => {
                        let reason = NotSent::Refused(why);
                        self.all[pos].not_sent = Some(reason.clone());
                        self.all[pos].now.is_new = false;
                        self.all[pos].now.version += 1;
                        self.hold_what_follows(saved.id, thread);
                        notices.push(Notice::NotSent(thread, reason));
                        followed_up = true;
                        continue;
                    }
                }
            }
            if self.all[pos].now.save_gen != saved.save_gen {
                if was_prepared {
                    enqueue_save(&self.shelf, self.shelf_generation, &mut self.all[pos]);
                    followed_up = true;
                }
            } else {
                match saved.write {
                    Ok(()) => {
                        self.all[pos].now.is_kept = true;
                        self.all[pos].now.unsaved = None;
                    }
                    Err(error) => {
                        self.all[pos].now.is_kept = false;
                        self.all[pos].now.unsaved = Some(error);
                        if self.all[pos].is_taken_away() {
                            self.shelf.forget(saved.id);
                            followed_up = true;
                        }
                    }
                }
            }
        }
        (notices, followed_up, changed)
    }

    pub fn say(
        &mut self,
        gateway: DeviceId,
        thread: ThreadId,
        listed: &Listed,
        written: impl Into<Written>,
        now_ms: u64,
    ) -> MessageId {
        let queued = will_queue(&listed.status);
        let seen = listed.summary.seq;
        let to = To::Thread { thread, seen };
        self.add(gateway, to, written.into(), queued, now_ms)
    }

    pub fn say_from_artifact(
        &mut self,
        gateway: DeviceId,
        origin: meh_proto::living_artifact::ArtifactMessageOrigin,
        thread: ThreadId,
        listed: &Listed,
        text: String,
        now_ms: u64,
    ) -> MessageId {
        let queued = will_queue(&listed.status);
        let seen = listed.summary.seq;
        let to = To::ArtifactMessage {
            artifact: origin.artifact,
            artifact_name: origin.name,
            thread,
            seen,
        };
        self.add(gateway, to, vec![Block::text(text)].into(), queued, now_ms)
    }

    pub fn say_in_space(
        &mut self,
        gateway: DeviceId,
        space: SpaceId,
        written: impl Into<Written>,
        index: &Index,
        now_ms: u64,
    ) -> Option<MessageId> {
        let thread = index.spaces.get(&space)?.thread_id;
        let listed = index.threads.get(&thread)?;
        let start = self.start_in(index, space);
        let to = To::Space {
            space,
            thread,
            profile: start.profile,
            choice: compose::space::choice(index, space, &start),
            seen: listed.summary.seq,
        };
        let queued = will_queue(&listed.status);
        Some(self.add(gateway, to, written.into(), queued, now_ms))
    }

    pub fn space_start(&self, index: &Index, thread: ThreadId) -> Option<(SpaceId, Start)> {
        let listed = index.threads.get(&thread).filter(|it| is_starting(it))?;
        let space = listed.target.space()?;
        let is_open = self.first_on_its_way(space).is_none();
        is_open.then(|| (space, self.start_in(index, space)))
    }

    fn start_in(&self, index: &Index, space: SpaceId) -> Start {
        let refused = self
            .first_to_space(space)
            .and_then(|first| match &first.to {
                To::Space {
                    profile, choice, ..
                } => Some(Start::with(*profile, choice.clone())),
                _ => None,
            });
        let picked = self.space_starts.get(&space).cloned().or(refused);
        compose::space::started(index, space, picked.as_ref())
    }

    fn first_on_its_way(&self, space: SpaceId) -> Option<&Unsent> {
        let first = self.first_to_space(space);
        first.filter(|first| first.not_sent.is_none())
    }

    pub fn change_space_start(
        &mut self,
        index: &Index,
        space: SpaceId,
        change: impl FnOnce(&mut Start),
    ) {
        let mut start = self.start_in(index, space);
        change(&mut start);
        self.space_starts.insert(space, start);
    }

    pub fn start(
        &mut self,
        gateway: DeviceId,
        mut start: StartThread,
        written: impl Into<Written>,
        now_ms: u64,
    ) -> MessageId {
        let mut written = written.into();
        if written.content.is_empty() && written.files.is_empty() {
            written.content = std::mem::take(&mut start.content);
        } else {
            start.content.clear();
        }
        let to = To::NewThread(Box::new(start));
        self.add(gateway, to, written, false, now_ms)
    }

    fn add(
        &mut self,
        gateway: DeviceId,
        to: To,
        Written {
            content,
            files,
            origin,
            reply_to,
        }: Written,
        queued: bool,
        now_ms: u64,
    ) -> MessageId {
        let mut unsent = Unsent {
            id: MessageId::made_at(now_ms),
            gateway,
            at_ms: now_ms,
            to,
            content: Arc::new(content),
            may_be_there: false,
            is_reworded: false,
            not_sent: None,
            edits: BTreeSet::new(),
            reworded_by: None,
            owed: None,
            origin,
            reply_to,
            now: Now {
                is_new: true,
                queued,
                ..Now::default()
            },
        };
        let id = unsent.id;
        if files.is_empty() {
            enqueue_save(&self.shelf, self.shelf_generation, &mut unsent);
        } else if self.shelf.is_memory() {
            prepare_files_now(self.local.as_ref(), &mut unsent, files);
        } else {
            unsent.now.pending_files = files.clone();
            enqueue_prepare(
                &self.shelf,
                self.shelf_generation,
                self.local.as_ref(),
                &mut unsent,
                files,
            );
        }
        self.try_now();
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

    pub fn is_kept(&self, id: MessageId) -> bool {
        let its = self.get(id);
        its.is_some_and(|unsent| unsent.now.is_kept && unsent.now.unsaved.is_none())
    }

    pub fn is_going(&self, id: MessageId) -> bool {
        self.get(id).is_some_and(|unsent| unsent.now.is_going)
    }

    pub fn is_preparing(&self, id: MessageId) -> bool {
        self.get(id).is_some_and(|unsent| unsent.now.is_preparing)
    }

    pub fn reword(&mut self, id: MessageId, text: &str, edit: Option<EditId>, now_ms: u64) {
        let shelf = self.shelf.clone();
        let generation = self.shelf_generation;
        let Some(unsent) = self.find(id) else { return };
        let is_text = |block: &Block| matches!(block, Block::Text { .. });
        let mut content: Vec<_> = unsent
            .content
            .iter()
            .filter(|block| !is_text(block))
            .cloned()
            .collect();
        if !text.trim().is_empty() {
            content.push(Block::text(text.trim()));
        }
        if content.is_empty() && unsent.now.pending_files.is_empty() {
            return self.remove(id, now_ms);
        }
        unsent.content = Arc::new(content);
        unsent.is_reworded |= unsent.may_be_there;
        unsent.reworded_by = edit;
        unsent.now.is_changed = unsent.now.is_going;
        unsent.now.version += 1;
        enqueue_save(&shelf, generation, unsent);
    }

    pub fn begin_edit(&mut self, id: MessageId, edit: EditId) {
        let shelf = self.shelf.clone();
        let generation = self.shelf_generation;
        let Some(unsent) = self.find(id) else { return };
        unsent.edits.insert(edit);
        enqueue_save(&shelf, generation, unsent);
    }

    pub fn leave_edit(&mut self, id: MessageId, edit: EditId) {
        let shelf = self.shelf.clone();
        let generation = self.shelf_generation;
        let Some(unsent) = self.find(id) else { return };
        unsent.edits.remove(&edit);
        unsent.goes_at_once();
        enqueue_save(&shelf, generation, unsent);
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
        (unsent.now.arrived_ms, unsent.not_sent) = (Some(now_ms), None);
        let thread = unsent.thread();
        shelf.forget(id);
        self.let_go_what_was_held(id, thread);
    }

    pub fn remove(&mut self, id: MessageId, now_ms: u64) {
        let Some(unsent) = self.find(id) else { return };
        let owed = match unsent.to {
            To::Thread { .. } | To::Space { .. } | To::ArtifactMessage { .. } => Owed::Remove,
            To::NewThread(_) => Owed::Archive,
        };
        self.take_away(id, owed, now_ms);
    }

    pub fn put_away(&mut self, told: &ToThread, index: &Index, now_ms: u64) -> bool {
        let owed = match told {
            ToThread::ArchiveThread(_) => Owed::Archive,
            ToThread::DeleteThread(_) => Owed::Delete,
            ToThread::DeleteThreadKeepingArtifacts(_) => Owed::DeleteKeepingArtifacts,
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
        let generation = self.shelf_generation;
        let Some((thread, was_blocking)) = self.find(id).map(|unsent| {
            let was_blocking = unsent
                .not_sent
                .as_ref()
                .is_some_and(|why| *why != NotSent::Held);
            (unsent.thread(), was_blocking)
        }) else {
            return;
        };
        let mut has_pending_before = false;
        let mut has_blocker_before = false;
        for unsent in pending_before(&self.all, id, thread) {
            has_pending_before = true;
            has_blocker_before |= unsent.not_sent.is_some();
        }
        if !has_blocker_before && (was_blocking || !has_pending_before) {
            let next =
                pending_after(&mut self.all, id, thread).find(|unsent| unsent.not_sent.is_some());
            if let Some(next) = next.filter(|next| next.not_sent == Some(NotSent::Held)) {
                next.not_sent = Some(NotSent::Alone);
                enqueue_save(&shelf, generation, next);
            }
        }
        let Some(unsent) = self.find(id) else { return };
        if unsent.may_be_there {
            (unsent.owed, unsent.not_sent) = (Some(owed), None);
            unsent.edits.clear();
            (unsent.content, unsent.is_reworded) = (Arc::new(vec![]), false);
            unsent.now.pending_files.clear();
            unsent.now.is_preparing = false;
            unsent.at_ms = now_ms;
            unsent.goes_at_once();
            enqueue_save(&shelf, generation, unsent);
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
        let generation = self.shelf_generation;
        let local = self.local.clone();
        let unsent = self.all.iter().find(|unsent| unsent.id == id);
        let refused = unsent.filter(|unsent| unsent.not_sent.is_some());
        let start = refused.and_then(|unsent| match unsent.to {
            To::Space { space, thread, .. } if !is_there(index, thread) => {
                let start = self.start_in(index, space);
                let choice = compose::space::choice(index, space, &start);
                Some((start.profile, choice))
            }
            _ => None,
        });
        let Some(unsent) = self.find(id) else { return };
        if let (
            To::Space {
                profile, choice, ..
            },
            Some(start),
        ) = (&mut unsent.to, start)
        {
            (*profile, *choice) = start;
        }
        let was_held = !std::mem::take(&mut unsent.edits).is_empty();
        unsent.is_reworded |= was_held && unsent.may_be_there;
        unsent.now.is_changed |= was_held && unsent.now.is_going;
        (unsent.at_ms, unsent.not_sent, unsent.reworded_by) = (now_ms, None, None);
        unsent.goes_at_once();
        if let To::Thread { thread, seen }
        | To::Space { thread, seen, .. }
        | To::ArtifactMessage { thread, seen, .. } = &mut unsent.to
            && let Some(listed) = index.threads.get(thread)
        {
            *seen = listed.summary.seq;
        }
        if !unsent.now.pending_files.is_empty() && !unsent.now.is_preparing {
            let files = unsent.now.pending_files.clone();
            if shelf.is_memory() {
                prepare_files_now(local.as_ref(), unsent, files);
            } else {
                enqueue_prepare(&shelf, generation, local.as_ref(), unsent, files);
            }
        } else {
            enqueue_save(&shelf, generation, unsent);
        }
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

    pub(crate) fn not_sent(&self) -> BTreeSet<ThreadId> {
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
        gateway: DeviceId,
        now_ms: u64,
        is_held_up: impl Fn(ThreadId, u64) -> bool,
    ) -> Vec<Errand> {
        self.all.retain(|unsent| {
            let shown_ms = match unsent.is_command() {
                true => COMMAND_SHOWN_ONCE_ARRIVED_MS,
                false => SHOWN_ONCE_ARRIVED_MS,
            };
            let arrived = unsent.now.arrived_ms;
            arrived.is_none_or(|at| now_ms.saturating_sub(at) < shown_ms)
        });
        for unsent in &mut self.all {
            let has_started = unsent
                .starts()
                .is_some_and(|start| is_there(index, start.id));
            if has_started && unsent.not_sent.take().is_some() {
                unsent.goes_at_once();
                enqueue_save(&self.shelf, self.shelf_generation, unsent);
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
            let can_go = match unsent.owed {
                Some(_) => is_there(index, unsent.thread()),
                None => unsent.can_go(index),
            };
            let is_free = !unsent.now.is_going
                && !unsent.now.is_preparing
                && unsent.now.pending_files.is_empty()
                && unsent.now.next_ms <= now_ms;
            let is_held_up = is_held_up(unsent.thread(), unsent.at_ms);
            let is_its_gateway = unsent.gateway == gateway;
            if !(is_its_turn && is_free && can_go && is_its_gateway) || is_held_up {
                continue;
            }
            unsent.now.had_gone_before = unsent.may_be_there;
            unsent.may_be_there = true;
            (unsent.now.is_going, unsent.now.has_left) = (true, true);
            errands.push(Errand {
                id: unsent.id,
                to: unsent.to.clone(),
                content: Arc::clone(&unsent.content),
                reply_to: unsent.reply_to.clone(),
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
        let generation = self.shelf_generation;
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
                    enqueue_save(&shelf, generation, unsent);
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
                unsent.now.has_left = false;
                unsent.may_be_there = may_be_there;
                unsent.is_reworded &= may_be_there;
                enqueue_save(&shelf, generation, unsent);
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
        if pending_before(&self.all, id, thread).any(|unsent| unsent.not_sent.is_some()) {
            return;
        }
        let after = pending_after(&mut self.all, id, thread);
        for unsent in
            after.take_while(|unsent| matches!(unsent.not_sent, None | Some(NotSent::Held)))
        {
            if unsent.not_sent == Some(NotSent::Held) {
                unsent.not_sent = None;
                enqueue_save(&self.shelf, self.shelf_generation, unsent);
            }
        }
    }

    fn hold_what_follows(&mut self, id: MessageId, thread: ThreadId) {
        let after = pending_after(&mut self.all, id, thread);
        for unsent in after.filter(|unsent| unsent.is_waiting() && !unsent.now.has_left) {
            unsent.not_sent = Some(NotSent::Held);
            enqueue_save(&self.shelf, self.shelf_generation, unsent);
        }
    }

    pub fn origins(&self) -> impl Iterator<Item = &Origin> {
        self.all.iter().filter_map(|unsent| unsent.origin.as_ref())
    }

    pub fn origins_not_kept(&self) -> impl Iterator<Item = DraftId> {
        let is_only_here = |unsent: &&Unsent| {
            let now = &unsent.now;
            (!now.is_kept || now.unsaved.is_some())
                && now.arrived_ms.is_none()
                && !unsent.is_taken_away()
        };
        let all = self.all.iter().filter(is_only_here);
        all.filter_map(|unsent| Some(unsent.origin.as_ref()?.draft()))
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

    pub(crate) fn resolve_starts(&mut self, state: &meh_link::shared::State, gateway: DeviceId) {
        for unsent in &mut self.all {
            if unsent.gateway == gateway
                && unsent.now.arrived_ms.is_none()
                && unsent.resolve_start(state)
            {
                enqueue_save(&self.shelf, self.shelf_generation, unsent);
            }
        }
    }

    pub fn tidy(
        &mut self,
        index: &Index,
        not_known: &BTreeSet<ThreadId>,
        gateway: DeviceId,
        now_ms: u64,
    ) -> Vec<Gone> {
        for unsent in &mut self.all {
            if unsent.now.arrived_ms.is_some() {
                continue;
            }
            let moved = unsent.gateway != gateway;
            if moved && !unsent.belongs_in(index) {
                continue;
            }
            if unsent.resolve_start(&index.state) || moved {
                unsent.gateway = gateway;
                enqueue_save(&self.shelf, self.shelf_generation, unsent);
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
                let never_came = unsent.is_taken_away()
                    && !is_there(index, unsent.thread())
                    && age > MAY_STILL_START_FOR_MS;
                if never_came && !unsent.now.is_going {
                    return true;
                }
                let may_be_here = unsent.gateway == gateway && not_known.contains(&unsent.thread());
                let is_kept = is_here
                    || may_be_here
                    || unsent.now.is_going
                    || unsent.now.is_preparing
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
                To::Thread { .. } | To::ArtifactMessage { .. } => Gone::Thread,
                To::NewThread(_) => Gone::Project,
                To::Space { .. } => Gone::Space,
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
        let kept = index.starting.iter().filter_map(|(thread, its)| {
            let held = index.held_messages.get(thread);
            let first = held.and_then(|all| all.first());
            let content = first.map_or(&[][..], |first| &first.content);
            let goes = first.is_none_or(|first| first.why.is_none());
            let listed = listed(index, &its.start, content, its.on, its.at_ms, goes)?;
            Some((*thread, listed))
        });
        let own = self.all.iter().filter(|unsent| !unsent.is_taken_away());
        let own = own.filter(|unsent| unsent.belongs_in(index));
        let own = own.filter_map(|unsent| Some((unsent.thread(), unsent.listed(index)?)));
        let spaces = index.spaces.iter().filter(|(_, its)| !its.deleting);
        let empty = spaces.filter(|(_, its)| !index.threads.contains_key(&its.thread_id));
        let empty = empty.filter_map(|(id, its)| {
            let start = self.start_in(index, *id);
            let first = self.first_on_its_way(*id);
            Some((its.thread_id, empty_space(index, *id, its, start, first)?))
        });
        let all: Vec<_> = kept.chain(own).chain(empty).collect();
        for (thread, listed) in all {
            if let Entry::Vacant(free) = index.threads.entry(thread) {
                free.insert(listed.clone());
                self.shown.insert(thread, listed);
            }
        }
        self.marked = self.not_sent();
        (&self.shown, &self.marked) != (&before.0, &before.1)
    }

    fn first_to_space(&self, id: SpaceId) -> Option<&Unsent> {
        let mut all = self.all.iter().filter(|unsent| !unsent.is_taken_away());
        all.find(|unsent| matches!(unsent.to, To::Space { space, .. } if space == id))
    }

    pub fn on_their_way(&self, thread: ThreadId) -> Vec<MessageId> {
        let its = self.all.iter().filter(|unsent| {
            let goes = unsent.is_waiting() && !unsent.is_held() && !unsent.is_taken_away();
            goes && unsent.thread() == thread
        });
        its.map(|unsent| unsent.id).collect()
    }

    pub fn stopped(&mut self, thread: ThreadId) {
        for unsent in &mut self.all {
            if unsent.thread() == thread && unsent.now.queued {
                unsent.now.queued = false;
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
            let starting = index.starting.get(&thread);
            let worker = runs_on(index, thread);
            let worker_name = worker
                .and_then(|id| index.state.devices.get(&id))
                .map(|device| device.name.as_str());
            let some_device = match starting {
                Some(_) => "a device",
                None => "its device",
            };
            let first = index.first_in_line(thread).map(|first| first.id);
            let worker_online = worker.is_some_and(|id| index.device(id).is_online());
            for message in held {
                seen_ids.insert(message.id);
                let is_out = |by: DeviceId| {
                    let its = index.state.devices.get(&by);
                    its.filter(|its| its.suspended.is_some())
                };
                let writer = message.writer().and_then(is_out);
                let waits_for = if message.not_sent.is_some() {
                    None
                } else if let Some(writer) = writer.filter(|_| is_online) {
                    Some(writer.name.clone())
                } else if !is_online {
                    Some(gateway.to_owned())
                } else if !worker_online {
                    Some(worker_name.unwrap_or(some_device).to_owned())
                } else {
                    None
                };
                let busy = is_online
                    && worker_online
                    && writer.is_none()
                    && message.edits.is_empty()
                    && message.not_sent.is_none();
                let is_first = first == Some(message.id);
                let handed_to = worker_name.filter(|_| busy && is_first && starting.is_none());
                rows.push(Row {
                    id: message.id,
                    at_ms: message.at_ms,
                    queued: false,
                    starts: false,
                    goes_back: false,
                    busy,
                    waits_for,
                    handed_to: handed_to.map(str::to_owned),
                    is_only_here: false,
                    not_sent: message.not_sent.clone(),
                    held: !message.edits.is_empty(),
                    from: message.from.clone(),
                    artifact: message.artifact.clone(),
                    reply_to: message.reply_to.clone(),
                    version: held_version(message),
                });
            }
        }
        let waits_for_device = |unsent: &Unsent| {
            let on = index.threads.get(&unsent.thread())?.worker;
            let waits = unsent.belongs_in(index) && !unsent.can_go(index);
            waits.then(|| index.state.device_name(on))
        };
        let all = self
            .all
            .iter()
            .filter(|unsent| !unsent.is_taken_away() && !seen_ids.contains(&unsent.id));
        let its = all.filter(|unsent| unsent.thread() == thread);
        rows.extend(its.map(|unsent| {
            let waits_for_gateway = !is_online || !unsent.now.is_new;
            let who = match is_online.then(|| waits_for_device(unsent)).flatten() {
                Some(device) => Some(device),
                None => waits_for_gateway.then(|| gateway.to_owned()),
            };
            Row {
                id: unsent.id,
                at_ms: unsent.at_ms,
                queued: unsent.now.queued && still_queues,
                starts: unsent.starts().is_some(),
                goes_back: unsent.starts().is_some_and(was_typed_as_new),
                busy: unsent.now.is_going
                    || unsent.now.is_preparing
                    || unsent.now.arrived_ms.is_some(),
                waits_for: who.filter(|_| unsent.not_sent.is_none()),
                handed_to: None,
                is_only_here: unsent.now.arrived_ms.is_none(),
                not_sent: unsent.not_sent.as_ref().map(NotSent::why),
                held: unsent.is_held(),
                from: None,
                artifact: match &unsent.to {
                    To::ArtifactMessage {
                        artifact,
                        artifact_name,
                        ..
                    } => Some(meh_proto::living_artifact::ArtifactMessageOrigin {
                        artifact: *artifact,
                        name: artifact_name.clone(),
                    }),
                    _ => None,
                },
                reply_to: unsent.reply_to.clone(),
                version: unsent.now.version,
            }
        }));
        rows
    }

    pub fn forget_all(&mut self) {
        self.shelf_generation += 1;
        self.shelf.set_generation(self.shelf_generation);
        self.all.clear();
        self.shelf.forget_all_but(&self.all);
    }
}

fn hash_looks(looks: &Looks, hasher: &mut DefaultHasher) {
    looks.mark.hash(hasher);
    if let Some(size) = looks.size {
        (size.width, size.height).hash(hasher);
    }
    looks.thumbhash.hash(hasher);
}

fn hash_card(card: Option<&Card>, hasher: &mut DefaultHasher) {
    if let Some(card) = card {
        card.name.hash(hasher);
        if let Some(preview) = &card.preview {
            preview.mime.hash(hasher);
            hash_looks(&preview.looks, hasher);
            hash_data(&preview.data, preview.looks.mark.is_some(), hasher);
        }
        if let Some(drawn) = &card.drawn {
            drawn.uri.hash(hasher);
            drawn.file.mime.hash(hasher);
            hash_looks(&drawn.file.looks, hasher);
            hash_data(&drawn.file.data, drawn.file.looks.mark.is_some(), hasher);
        }
        if let Some(original) = &card.original {
            original.mime.hash(hasher);
            hash_looks(&original.looks, hasher);
            hash_data(&original.data, original.looks.mark.is_some(), hasher);
        }
    }
}

fn hash_data(data: &Data, has_mark: bool, hasher: &mut DefaultHasher) {
    match data {
        Data::Text(text) => {
            0u8.hash(hasher);
            text.len().hash(hasher);
            if !has_mark {
                text.hash(hasher);
            }
        }
        Data::Base64(text) => {
            1u8.hash(hasher);
            text.len().hash(hasher);
            if !has_mark {
                if text.len() <= 256 {
                    text.hash(hasher);
                } else {
                    text.as_bytes()[..64].hash(hasher);
                    text.as_bytes()[text.len() - 64..].hash(hasher);
                }
            }
        }
        Data::Blob { id, bytes, text } => {
            2u8.hash(hasher);
            id.hash(hasher);
            bytes.hash(hasher);
            text.hash(hasher);
        }
    }
}

fn held_version(message: &HeldMessage) -> u32 {
    let mut hasher = DefaultHasher::new();
    message.content.len().hash(&mut hasher);
    for block in &message.content {
        match block {
            Block::Text { text } => {
                0u8.hash(&mut hasher);
                text.hash(&mut hasher);
            }
            Block::Image {
                mime,
                data,
                name,
                looks,
            } => {
                1u8.hash(&mut hasher);
                mime.hash(&mut hasher);
                name.hash(&mut hasher);
                hash_looks(looks, &mut hasher);
                hash_data(data, looks.mark.is_some(), &mut hasher);
            }
            Block::Audio { mime, data, looks } => {
                2u8.hash(&mut hasher);
                mime.hash(&mut hasher);
                hash_looks(looks, &mut hasher);
                hash_data(data, looks.mark.is_some(), &mut hasher);
            }
            Block::ResourceLink {
                uri,
                name,
                mime,
                bytes,
                resource,
            } => {
                3u8.hash(&mut hasher);
                resource
                    .as_ref()
                    .map(|r| (&r.server, &r.leads, &r.uri))
                    .hash(&mut hasher);
                uri.hash(&mut hasher);
                name.hash(&mut hasher);
                mime.hash(&mut hasher);
                bytes.hash(&mut hasher);
            }
            Block::Resource {
                uri,
                mime,
                data,
                looks,
                card,
            } => {
                4u8.hash(&mut hasher);
                uri.hash(&mut hasher);
                mime.hash(&mut hasher);
                hash_looks(looks, &mut hasher);
                hash_data(data, looks.mark.is_some(), &mut hasher);
                hash_card(card.as_deref(), &mut hasher);
            }
            Block::Structured { value } => {
                5u8.hash(&mut hasher);
                value.to_string().hash(&mut hasher);
            }
            Block::App {
                server,
                uri,
                html,
                given,
                card,
                ..
            } => {
                6u8.hash(&mut hasher);
                server.hash(&mut hasher);
                uri.hash(&mut hasher);
                hash_data(html, false, &mut hasher);
                if let Some(given) = given {
                    hash_data(given, false, &mut hasher);
                }
                hash_card(card.as_deref(), &mut hasher);
            }
        }
    }
    message.edits.hash(&mut hasher);
    message.not_sent.hash(&mut hasher);
    message.reply_to.hash(&mut hasher);
    hasher.finish() as u32
}

fn prepare_files_now(local: Option<&LocalStore>, unsent: &mut Unsent, files: Vec<Attached>) {
    let thread = unsent.thread();
    let mut blocks = Vec::with_capacity(files.len());
    let mut pics = Vec::new();
    let mut read_err = None;
    for file in &files {
        match file.read() {
            Ok(bytes) => {
                let (block, pic) = attachments::prepare_block(&file.name, bytes);
                blocks.push(block);
                if let Some(pic) = pic {
                    pics.push(pic);
                }
            }
            Err(error) => {
                read_err = Some(attachments::failed(&file.name, &error.to_string()));
                break;
            }
        }
    }
    if let Some(why) = read_err {
        unsent.now.pending_files = files;
        unsent.not_sent = Some(NotSent::Refused(why));
        unsent.now.is_new = false;
        unsent.now.version += 1;
        return;
    }
    let _ = unsent.now.prepared_slot.set(Arc::new(blocks.clone()));
    if let Some(local) = local {
        let pictures = local.items::<Pictures>();
        for (mark, mime, bytes) in pics {
            pictures.put(&(thread, mark), Picture { mime, bytes });
        }
    }
    blocks.extend(unsent.content.iter().cloned());
    unsent.content = Arc::new(blocks);
    unsent.now.pending_files.clear();
    unsent.now.version += 1;
    unsent.now.is_kept = true;
}

fn enqueue_save(shelf: &Shelf, generation: u64, unsent: &mut Unsent) {
    if shelf.is_memory() {
        if unsent.now.pending_files.is_empty() {
            unsent.now.is_kept = true;
            unsent.now.unsaved = None;
        }
        return;
    }
    unsent.now.save_gen += 1;
    unsent.now.is_kept = false;
    if unsent.now.is_preparing || !unsent.now.pending_files.is_empty() {
        return;
    }
    if !shelf.save(generation, unsent.now.save_gen, unsent.clone()) {
        unsent.now.unsaved = Some("the outbox writer stopped".into());
    }
}

fn enqueue_prepare(
    shelf: &Shelf,
    generation: u64,
    local: Option<&LocalStore>,
    unsent: &mut Unsent,
    files: Vec<Attached>,
) {
    unsent.now.save_gen += 1;
    unsent.now.is_kept = false;
    unsent.now.is_preparing = true;
    unsent.now.prepared_slot = Arc::new(OnceLock::new());
    let pictures = local.map(|local| local.items::<Pictures>());
    if !shelf.prepare_and_save(
        generation,
        unsent.now.save_gen,
        unsent.clone(),
        files.clone(),
        pictures,
        Arc::clone(&unsent.now.prepared_slot),
    ) {
        unsent.now.is_preparing = false;
        prepare_files_now(local, unsent, files);
        unsent.now.is_kept = false;
        unsent.now.unsaved = Some("the outbox writer stopped".into());
    }
}

fn is_pending_in(unsent: &Unsent, thread: ThreadId) -> bool {
    unsent.thread() == thread && unsent.now.arrived_ms.is_none() && !unsent.is_taken_away()
}

fn pending_before(
    all: &[Unsent],
    id: MessageId,
    thread: ThreadId,
) -> impl Iterator<Item = &Unsent> {
    all.iter()
        .take_while(move |unsent| unsent.id != id)
        .filter(move |unsent| is_pending_in(unsent, thread))
}

fn pending_after(
    all: &mut [Unsent],
    id: MessageId,
    thread: ThreadId,
) -> impl Iterator<Item = &mut Unsent> {
    let after = all.iter_mut().skip_while(move |unsent| unsent.id != id);
    after
        .skip(1)
        .filter(move |unsent| is_pending_in(unsent, thread))
}

fn was_typed_as_new(start: &StartThread) -> bool {
    start.title.is_none() && start.notes.is_empty()
}

fn is_there(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| !is_starting(listed)) || index.starting.contains_key(&thread)
}

pub fn is_known(index: &Index, thread: ThreadId) -> bool {
    index.threads.contains_key(&thread) || index.starting.contains_key(&thread)
}

fn has_space(index: &Index, space: SpaceId) -> bool {
    index.spaces.get(&space).is_some_and(|its| !its.deleting)
}

pub fn why_cant_write_to(index: &Index, thread: ThreadId) -> Option<String> {
    let listed = index.threads.get(&thread)?;
    let space = listed.target.space().and_then(|id| index.spaces.get(&id));
    if let Some(its) = space {
        if its.deleting {
            return Some("That space is being deleted".to_owned());
        }
        return crate::spaces::why_unavailable(index, its);
    }
    let waits_on_the_gateway = index.starting.contains_key(&thread);
    let is_too_early = is_starting(listed) && !waits_on_the_gateway;
    is_too_early.then(|| "This thread hasn't started yet. Give it a second".to_owned())
}

fn empty_space(
    index: &Index,
    space: SpaceId,
    its: &SpaceSummary,
    start: Start,
    first: Option<&Unsent>,
) -> Option<Listed> {
    let (profile, choice) = match first.map(|unsent| &unsent.to) {
        Some(To::Space {
            profile, choice, ..
        }) => (*profile, choice.clone()),
        _ => (None, None),
    };
    let start = Start {
        profile: profile.or(start.profile),
        ..start
    };
    let choice = choice.or_else(|| compose::space::choice(index, space, &start));
    let nobody = || space.to_string().parse().ok();
    let profile = start.profile.or_else(nobody)?;
    let created = Event {
        seq: 1,
        at_ms: its.thread_id.created_ms(),
        kind: EventKind::Created {
            title: its.name.clone(),
            profile,
            choice: choice.unwrap_or(ModelChoice {
                model: EVERY_DEVICE_TAKES.to_owned(),
                effort: None,
            }),
            parent: None,
            is_sandboxed: false,
        },
    };
    let summary = Summary::not_created_yet(&created, first.is_some()).ok()?;
    let listed = Listed::new(its.owner_device_id, space, summary);
    Some(listed.on(its.thread_id, index.workers.get(&its.owner_device_id)))
}

fn named(on: &Where) -> Option<DeviceId> {
    match on {
        Where::Computer { id } => Some(*id),
        Where::Anywhere | Where::Tag { .. } => None,
    }
}

fn shows_on(index: &Index, start: &StartThread) -> Option<DeviceId> {
    named(&start.on).or_else(|| {
        let target = index.state.resolve_target(start.target);
        let may = placement::may(index, target, &start.on);
        let first = may.ok().and_then(|may| may.first().copied());
        first.or_else(|| index.workers.keys().next().copied())
    })
}

pub fn is_starting(listed: &Listed) -> bool {
    listed.summary.seq == 0
}

fn listed(
    index: &Index,
    start: &StartThread,
    content: &[Block],
    placed_on: Option<DeviceId>,
    at_ms: u64,
    goes: bool,
) -> Option<Listed> {
    let worker = placed_on.or_else(|| shows_on(index, start))?;
    let created = Event {
        seq: 1,
        at_ms,
        kind: EventKind::Created {
            title: excerpt::title(start.title.as_deref(), content),
            profile: start.profile,
            choice: start.choice.clone(),
            parent: start.parent,
            is_sandboxed: start.habitat == Some(HabitatKind::Sandbox),
        },
    };
    let mut summary = Summary::not_created_yet(&created, goes).ok()?;
    summary.notes.clone_from(&start.notes);
    let target = index.state.resolve_target(start.target);
    Some(Listed::new(worker, target, summary))
}
