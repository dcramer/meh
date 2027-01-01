mod activity_log;
mod persisted;
mod state;
mod status;
mod target;
mod truncate;
mod turn_timing;

pub use activity_log::{
    ActivityKind, ActivityLog, PromptEntry, Span, StepEntry, SubagentEntry, WorkSegment,
};
pub use persisted::PersistedFlags;
pub use state::{ActiveWork, Activity, IdleReason, Pause, PauseReason, ThreadState, UserAction};
pub use status::{AsksPermission, Does, Needs, OnItsDevice, State, Status, Went};
pub use target::ThreadTarget;
pub use turn_timing::{ActiveTurn, TurnPause, TurnTiming};

use crate::{
    compat_serde::lenient_de,
    event::{
        Archived, Awaited, BackgroundTask, ContextUsed, CutOff, Event, EventKind, ModelChoice,
        NotePermission, PullRequest, SecretRequest, StepStatus, TurnEnd, Usage, Wait, WakeUp,
    },
    excerpt,
    extension::ExtensionMetadata,
    goal::{Goal, GoalEnd, Stuck, StuckBy},
    id::{MessageId, PermissionId, ProfileId, QuestionId, SecretRequestId, ThreadId},
    pr::PrId,
    remote::is_on_github,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    NeedsYou,
    Running,
    Failed,
    Done,
    Paused,
    Waiting,
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WaitsForYou {
    YouStoppedIt,
    AThreadStoppedIt,
    Failed,
    CutOff,
    NoRoom,
    Archived,
    OutOfTurns,
    AgentOff,
    #[serde(other)]
    Unknown,
}

impl WaitsForYou {
    pub fn needs_a_person(self) -> bool {
        match self {
            Self::YouStoppedIt | Self::OutOfTurns | Self::AgentOff => true,
            Self::AThreadStoppedIt
            | Self::Failed
            | Self::CutOff
            | Self::NoRoom
            | Self::Archived
            | Self::Unknown => false,
        }
    }

    pub fn is_news_to_you(self) -> bool {
        self == Self::OutOfTurns
    }

    pub fn drops_its_plans(self) -> bool {
        match self {
            Self::OutOfTurns | Self::AgentOff => true,
            Self::YouStoppedIt
            | Self::AThreadStoppedIt
            | Self::Failed
            | Self::CutOff
            | Self::NoRoom
            | Self::Archived
            | Self::Unknown => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Summary {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub parent: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_sandboxed: bool,
    running: bool,
    pub question: Option<QuestionId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub asked: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretRequest>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    blocked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    asks_only_a_person: bool,
    pub waiting_since_ms: Option<u64>,
    paused_until_ms: Option<u64>,
    auto_resume: bool,
    #[serde(default)]
    tries_again: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cut_off: Option<CutOff>,
    failed: bool,
    #[serde(default, deserialize_with = "lenient_de::if_known")]
    pub pr: Option<PullRequest>,
    #[serde(
        default,
        rename = "earlier_prs",
        deserialize_with = "lenient_de::those_known",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub other_prs: Vec<PullRequest>,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextUsed>,
    pub last_active_ms: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: Option<Archived>,
    #[serde(default)]
    pub archived_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_at_ms: Option<u64>,
    #[serde(default)]
    pub restored: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    due: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    goes_on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for_you: Option<WaitsForYou>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits: Vec<Wait>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wake_ups: Vec<WakeUp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background: Vec<BackgroundTask>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_shown: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread_because: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shown_unread: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trying: Option<Trying>,
    #[serde(default, skip_serializing_if = "ExtensionMetadata::is_empty")]
    #[cfg_attr(feature = "typescript", ts(type = "unknown"))]
    pub notes: ExtensionMetadata,
    #[serde(default, skip_serializing_if = "TurnTiming::is_plain")]
    pub pace: TurnTiming,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<Goal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Trying {
    pub folder: String,
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ApplyError {
    #[error("the first event of a thread must create it")]
    NotCreated,
    #[error("expected event {expected}, got {got}")]
    Gap { expected: u64, got: u64 },
}

impl Summary {
    pub fn start(event: &Event) -> Result<Self, ApplyError> {
        if event.seq != 1 {
            return Err(ApplyError::Gap {
                expected: 1,
                got: event.seq,
            });
        }
        let EventKind::Created {
            title,
            profile,
            choice,
            parent,
            is_sandboxed,
        } = &event.kind
        else {
            return Err(ApplyError::NotCreated);
        };
        Ok(Self {
            seq: 1,
            title: title.clone(),
            profile: *profile,
            choice: choice.clone(),
            parent: *parent,
            is_sandboxed: *is_sandboxed,
            running: false,
            question: None,
            asked: String::new(),
            choices: vec![],
            secret: None,
            blocked: false,
            asks_only_a_person: false,
            waiting_since_ms: None,
            paused_until_ms: None,
            auto_resume: false,
            tries_again: false,
            cut_off: None,
            failed: false,
            pr: None,
            other_prs: vec![],
            usage: Usage::default(),
            context: None,
            last_active_ms: event.at_ms,
            pinned: false,
            archived: None,
            archived_at_ms: None,
            expired_at_ms: None,
            restored: false,
            due: false,
            goes_on: false,
            waits_for_you: None,
            waits: vec![],
            wake_ups: vec![],
            sign_in: None,
            said: None,
            step: None,
            background: vec![],
            last_shown: None,
            trying: None,
            notes: ExtensionMetadata::new(),
            unread: None,
            unread_because: None,
            shown_unread: None,
            pace: TurnTiming::default(),
            goal: None,
            permission: None,
        })
    }

    pub fn apply(&mut self, event: &Event) -> Result<(), ApplyError> {
        if event.seq <= self.seq {
            return Ok(());
        }
        if event.seq != self.seq + 1 {
            return Err(ApplyError::Gap {
                expected: self.seq + 1,
                got: event.seq,
            });
        }
        self.knows_since_when_its_held();
        if let EventKind::Note {
            permission: Some(noted),
            ..
        } = &event.kind
        {
            self.notes_a_permission(*noted);
        }
        match &event.kind {
            EventKind::Created { .. } => return Err(ApplyError::NotCreated),
            EventKind::Renamed { title } => self.title.clone_from(title),
            EventKind::ParentChanged { parent } => {
                let was_subthread = self.parent.is_some();
                self.parent = parent.as_ref().map(|parent| parent.thread);
                if self.parent.is_some() || was_subthread {
                    self.read();
                }
            }
            EventKind::Shown { .. } | EventKind::ScreenUsed { .. } => {
                self.last_shown = Some(event.seq);
            }
            EventKind::TurnStarted => {
                self.running = true;
                self.blocked = false;
                if let Some(goal) = &mut self.goal {
                    goal.turns = goal.turns.saturating_add(1);
                }
                (self.due, self.goes_on) = (false, false);
                self.failed = false;
                self.go_on();
                self.restored = false;
                self.signed_in();
                if !self.asks_something() {
                    self.hush();
                }
            }
            EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. }
                if !self.asks_something() =>
            {
                self.said = excerpt::said(content).or(self.said.take());
            }
            EventKind::Step(step)
                if step.status == StepStatus::Running && step.helper.is_none() =>
            {
                self.step = excerpt::step(step);
            }
            EventKind::Asked {
                id,
                question,
                choices,
                blocks,
                offer,
                ..
            } => {
                self.secret = None;
                self.question = Some(*id);
                self.choices.clone_from(choices);
                self.asked = excerpt::whole_question(question);
                self.blocked = *blocks;
                self.asks_only_a_person = *blocks || offer.is_some();
                self.said = excerpt::question(question);
                self.waiting_since_ms = Some(event.at_ms);
            }
            EventKind::Answered { id, from, .. } if self.question == Some(*id) => {
                self.stop_waiting();
                if from.is_none() {
                    self.read();
                    self.goes_on_with_its_goal();
                }
            }
            EventKind::QuestionWithdrawn { id, dismissed, .. } if self.question == Some(*id) => {
                self.stop_waiting();
                if *dismissed {
                    self.read();
                }
            }
            EventKind::SecretAsked(request) => {
                self.stop_waiting();
                self.said = Some(format!("Needs {}", request.name));
                self.secret = Some(request.clone());
                self.waiting_since_ms = Some(event.at_ms);
            }
            EventKind::SecretGiven { id, .. } | EventKind::SecretDeclined { id, .. }
                if self.needs_the_secret(*id) =>
            {
                self.stop_waiting();
                self.read();
                self.goes_on_with_its_goal();
            }
            EventKind::SecretWithdrawn { id, .. } if self.needs_the_secret(*id) => {
                self.stop_waiting();
            }
            EventKind::ModelChanged { choice } => self.choice = choice.clone(),
            EventKind::HandedOff {
                account, choice, ..
            } => {
                self.profile = *account;
                self.choice = choice.clone();
                self.running = false;
                self.failed = false;
                self.sign_in = None;
                self.go_on();
                self.auto_resume = false;
                self.tries_again = false;
                self.step = None;
                self.context = None;
                self.goes_on = false;
                self.due = false;
                self.waits_for_you = None;
                if !self.asks_something() {
                    self.said = None;
                    self.waiting_since_ms = None;
                }
            }
            EventKind::Paused {
                until_ms,
                auto_resume,
                tries_again,
                cut_off,
                ..
            } => {
                self.running = false;
                self.step = None;
                self.cut_off = *cut_off;
                self.auto_resume = *auto_resume;
                self.tries_again = *tries_again;
                self.paused_until_ms = Some(*until_ms);
            }
            EventKind::Resumed => {
                self.go_on();
                self.signed_in();
            }
            EventKind::SignInNeeded { text, .. } => {
                self.running = false;
                self.sign_in = Some(text.clone());
                self.waiting_since_ms = Some(event.at_ms);
            }
            EventKind::TurnFinished {
                end,
                usage,
                nothing_for_you,
                goes_on,
            } => {
                self.running = false;
                self.goes_on = *goes_on;
                self.failed = matches!(end, TurnEnd::Failed { .. });
                self.due &= *end == TurnEnd::Finished;
                if *end != TurnEnd::Finished {
                    self.stop_waiting();
                }
                self.step = None;
                if let TurnEnd::Failed { error } = end {
                    self.said = excerpt::line(error);
                } else if !self.asks_something() {
                    self.said = None;
                }
                let says_something = *end != TurnEnd::Interrupted && !self.asks_something();
                if says_something && !nothing_for_you && self.parent.is_none() {
                    self.is_unread_from(event.seq, None);
                }
                self.usage.add(&usage.all);
            }
            EventKind::ContextUsed(used) => {
                self.context = Some(used.clone().or_window_of(self.context.as_ref()));
            }
            EventKind::Compacted => {
                if let Some(context) = &mut self.context {
                    context.tokens = 0;
                }
            }
            EventKind::PrChanged { pr, .. } => {
                let was = self.pull_requests().find(|its| its.is_the_same_as(pr));
                let is_as_it_was = was.is_some_and(|was| was.state == pr.state);
                self.restored &= is_as_it_was;
                self.has(pr);
            }
            EventKind::Pinned { pinned } => self.pinned = *pinned,
            EventKind::Unread {
                unread: true,
                because,
            } if self.parent.is_none() => self.is_unread_from(event.seq, because.clone()),
            EventKind::Unread { unread: true, .. } => {}
            EventKind::Unread { unread: false, .. } => self.read(),
            EventKind::Trying { folder, agreed } => {
                let before = self.trying.take();
                let folder = folder.clone().filter(|_| self.archived.is_none());
                self.trying = folder.map(|folder| Trying {
                    since: before
                        .filter(|before| before.folder == folder)
                        .map_or(event.seq, |before| before.since),
                    agreed: agreed.clone(),
                    folder,
                });
            }
            EventKind::Noted { by, note } if note.is_null() => drop(self.notes.remove(by)),
            EventKind::Noted { by, note } => drop(self.notes.insert(by.clone(), note.clone())),
            EventKind::Archived { why, .. } => {
                self.archived = Some(*why);
                self.archived_at_ms = Some(event.at_ms);
                self.sign_in = None;
                self.go_on();
                self.stop_waiting();
                self.hush();
                self.waits.clear();
                self.wake_ups.clear();
                self.read();
                self.background.clear();
                self.trying = None;
                self.goal = None;
                self.permission = None;
            }
            EventKind::Delivered { .. }
            | EventKind::MessageRemoved { .. }
            | EventKind::Note {
                waits_for_you: true,
                ..
            } => self.due = false,
            EventKind::Waiting(wait) => self.waits.push(wait.clone()),
            EventKind::WaitOver { id, .. } => self.waits.retain(|wait| wait.id != *id),
            EventKind::GoalSet { id, text } => {
                self.goal = Some(Goal {
                    turns: u32::from(self.running),
                    ..Goal::new(*id, text.clone(), event.at_ms)
                });
            }
            EventKind::GoalEdited { id, text } => {
                if let Some(goal) = self.goal.as_mut().filter(|goal| goal.id == *id) {
                    goal.text.clone_from(text);
                    goal.edits += 1;
                    goal.stuck.take_if(|stuck| !stuck.is_a_pause());
                    self.read();
                }
            }
            EventKind::GoalResumed { id } if self.has_the_goal(*id) => {
                if let Some(goal) = &mut self.goal {
                    goal.stuck = None;
                }
                self.read();
            }
            EventKind::GoalStuck { id, why, note } => {
                if let Some(goal) = self.goal.as_mut().filter(|goal| goal.id == *id) {
                    goal.stuck = Some(Stuck {
                        why: *why,
                        note: note.clone(),
                        since_ms: event.at_ms,
                    });
                    if *why == StuckBy::Paused {
                        self.read();
                    }
                }
            }
            EventKind::GoalOver { id, end, .. } if self.has_the_goal(*id) => {
                self.goal = None;
                if *end == GoalEnd::Cleared {
                    self.read();
                }
            }
            EventKind::WakeUps { wake_ups } => self.wake_ups.clone_from(wake_ups),
            EventKind::Background { tasks } => self.runs_behind(tasks, event.at_ms),
            EventKind::Restored => {
                self.restore();
                self.restored = true;
            }
            EventKind::Expired => self.expired_at_ms = Some(event.at_ms),
            EventKind::UserMessage {
                device,
                queued,
                from,
                artifact,
                ..
            } => {
                let is_person =
                    crate::event::Author::of(*device, from.as_ref(), artifact.as_deref())
                        .is_a_person();
                self.restore();
                if is_person {
                    self.read();
                    self.goes_on_with_its_goal();
                }
                self.due = true;
                if is_person && !queued {
                    self.stop_waiting();
                }
            }
            _ => {}
        }
        self.pace.follow(event);
        self.seq = event.seq;
        let is_silent = match &event.kind {
            EventKind::Pinned { .. }
            | EventKind::Unread { .. }
            | EventKind::Archived { .. }
            | EventKind::Expired
            | EventKind::MemoryChanged { .. }
            | EventKind::ParentChanged { .. }
            | EventKind::Trying { .. }
            | EventKind::Noted { .. } => true,
            EventKind::PrChanged { note, .. } => note.is_empty(),
            kind => kind.is_a_measurement(),
        };
        if !is_silent {
            self.last_active_ms = event.at_ms;
        }
        Ok(())
    }

    fn notes_a_permission(&mut self, NotePermission { id, end }: NotePermission) {
        match end {
            None => self.permission = Some(id),
            Some(_) => drop(self.permission.take_if(|its| *its == id)),
        }
    }

    fn has(&mut self, pr: &PullRequest) {
        let others = self.pull_requests().filter(|its| !its.is_the_same_as(pr));
        let all = others.cloned().chain([pr.clone()]).collect();
        self.has_pull_requests(all);
    }

    pub fn has_pull_requests(&mut self, mut all: Vec<PullRequest>) {
        all.sort_by(|one, other| other.by_urgency(one));
        self.pr = all.pop();
        self.other_prs = all;
    }

    pub fn pull_requests(&self) -> impl Iterator<Item = &PullRequest> {
        self.pr.iter().chain(self.other_prs.iter().rev())
    }

    pub fn pull_request(&self, id: &PrId) -> Option<&PullRequest> {
        let is_it = |pr: &&PullRequest| pr.id().as_ref() == Some(id);
        let may_be_it = |its: PrId| its.repository().is_at_the_host_of(id.repository());
        let had_its_number = |pr: &&PullRequest| {
            let are_both_there = id.repository().on_github().is_some() && is_on_github(&pr.url);
            pr.number == id.number() && pr.id().map_or(are_both_there, may_be_it)
        };
        self.pull_requests()
            .find(is_it)
            .or_else(|| self.pull_requests().find(had_its_number))
    }

    pub fn works_on(&self) -> Option<&PullRequest> {
        let mut open = self.open_pull_requests();
        match (open.next(), open.next()) {
            (Some(one), None) => Some(one),
            (Some(_), Some(_)) => None,
            (None, _) => self.pr.as_ref(),
        }
    }

    pub fn open_pull_requests(&self) -> impl Iterator<Item = &PullRequest> {
        self.pull_requests().filter(|pr| pr.is_open())
    }

    pub fn stays_for(&self) -> Option<&PullRequest> {
        let newest = self.pull_requests().max_by_key(|pr| pr.number);
        self.open_pull_requests().next().or(newest)
    }

    pub fn has_news_of_its_pull_requests(&mut self, now: impl Fn(&PullRequest) -> PullRequest) {
        for pr in self.pr.iter_mut().chain(&mut self.other_prs) {
            *pr = now(pr);
        }
    }

    fn runs_behind(&mut self, tasks: &[BackgroundTask], now: u64) {
        let known = std::mem::take(&mut self.background);
        let since = |task: &BackgroundTask| {
            let known = known.iter().find(|known| known.id == task.id);
            known.and_then(|known| known.since_ms).unwrap_or(now)
        };
        self.background = tasks
            .iter()
            .map(|task| BackgroundTask {
                since_ms: Some(since(task)),
                ..task.clone()
            })
            .collect();
    }

    pub fn goes_on_at_ms(&self) -> Option<u64> {
        let times = self.waits.iter().filter(|it| it.what == Awaited::Time);
        let waits = times.map(|wait| wait.until_ms);
        let wake_ups = self.wake_ups.iter().filter_map(|wake_up| wake_up.at_ms);
        waits.chain(wake_ups).min()
    }

    pub fn your_message_goes_out_at_ms(&self) -> Option<u64> {
        let pause = self.pause().filter(|pause| pause.holds_your_message());
        pause.map(|pause| pause.until_ms)
    }

    pub fn goes_on_when_told(&self) -> bool {
        self.pause()
            .is_some_and(|pause| !pause.holds_your_message())
    }

    fn go_on(&mut self) {
        (self.paused_until_ms, self.cut_off) = (None, None);
    }

    #[must_use]
    pub fn has_expired(&self) -> bool {
        self.expired_at_ms.is_some()
    }

    pub fn stays_expired(&mut self, before: &Self) {
        if before.has_expired() {
            let older = std::mem::replace(self, before.clone());
            (self.seq, self.title, self.pinned) = (older.seq, older.title, older.pinned);
        }
    }

    fn restore(&mut self) {
        if self.has_expired() {
            return;
        }
        self.archived = None;
        self.archived_at_ms = None;
    }

    pub fn asks_something(&self) -> bool {
        self.question.is_some() || self.secret.is_some()
    }

    pub fn is_question_only_for_a_person(&self) -> bool {
        self.blocked || self.asks_only_a_person
    }

    pub fn still_asks(&self, kind: &EventKind) -> bool {
        match kind {
            EventKind::Asked { id, .. } => self.question == Some(*id),
            EventKind::SecretAsked(request) => self.needs_the_secret(request.id),
            _ => false,
        }
    }

    pub fn needs_the_secret(&self, id: SecretRequestId) -> bool {
        self.secret.as_ref().is_some_and(|secret| secret.id == id)
    }

    pub fn has_the_goal(&self, id: MessageId) -> bool {
        self.goal.as_ref().is_some_and(|goal| goal.id == id)
    }

    fn goes_on_with_its_goal(&mut self) {
        if let Some(goal) = &mut self.goal {
            goal.stuck.take_if(|stuck| !stuck.is_a_pause());
        }
    }

    pub fn stuck(&self) -> Option<&Stuck> {
        let stuck = self.goal.as_ref()?.stuck.as_ref();
        stuck.filter(|stuck| !stuck.is_a_pause())
    }

    pub fn has_a_paused_goal(&self) -> bool {
        self.goal.as_ref().is_some_and(Goal::is_paused)
    }

    fn stop_waiting(&mut self) {
        self.blocked = false;
        self.asks_only_a_person = false;
        self.choices.clear();
        self.asked.clear();
        if self.asks_something() {
            (self.question, self.secret, self.said) = (None, None, None);
        }
        if self.sign_in.is_none() && !self.is_held_for_you() {
            self.waiting_since_ms = None;
        }
    }

    fn is_held_for_you(&self) -> bool {
        self.waits_for_you.is_some_and(WaitsForYou::is_news_to_you)
    }

    fn knows_since_when_its_held(&mut self) {
        if self.is_held_for_you() {
            self.waiting_since_ms.get_or_insert(self.last_active_ms);
        }
    }

    pub fn note_what_shows(&mut self) {
        if self.is_unread() {
            self.shown_unread = self.unread;
        }
    }

    fn is_unread_from(&mut self, seq: u64, because: Option<String>) {
        let was_shown = self.unread == self.shown_unread;
        let untold = self.unread_because.take().filter(|_| !was_shown);
        (self.unread, self.unread_because) = (Some(seq), because.or(untold));
    }

    fn read(&mut self) {
        (self.unread, self.unread_because) = (None, None);
    }

    fn hush(&mut self) {
        self.said = None;
        self.step = None;
    }

    fn signed_in(&mut self) {
        if self.sign_in.take().is_some() && !self.asks_something() {
            self.waiting_since_ms = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::Block,
        event::{
            Checks, PermissionEnd, PrState, PrStatus, Response, Sender, Step, StepKind, WaitEnd,
        },
        id::{DeviceId, MessageId, WaitId},
    };

    struct Log(Summary);

    impl Log {
        fn new() -> Self {
            let created = Event {
                seq: 1,
                at_ms: 1,
                kind: EventKind::Created {
                    title: "New thread".into(),
                    profile: ProfileId::made_at(1),
                    choice: ModelChoice {
                        model: "opus".into(),
                        effort: None,
                    },
                    parent: None,
                    is_sandboxed: false,
                },
            };
            Self(Summary::start(&created).unwrap())
        }

        fn push(&mut self, kind: EventKind) -> Mark {
            let seq = self.0.seq + 1;
            self.0
                .apply(&Event {
                    seq,
                    at_ms: seq * 10,
                    kind,
                })
                .unwrap();
            self.0.mark()
        }
    }

    #[test]
    fn context_keeps_its_window_while_the_model_stays_and_is_unknown_once_compacted() {
        let mut log = Log::new();
        let before = log.0.last_active_ms;
        let mut now = |kind| {
            log.push(kind);
            assert_eq!(log.0.last_active_ms, before);
            let context = log.0.context.clone();
            context.map(|its| (its.tokens, its.window))
        };
        let used = |tokens, window, model: &str| {
            EventKind::context_used(ContextUsed {
                tokens,
                window,
                model: Some(model.into()),
            })
        };
        assert_eq!(now(used(40, None, "big")), Some((40, None)));
        assert_eq!(now(used(40, Some(1_000), "big")), Some((40, Some(1_000))));
        assert_eq!(now(used(90, None, "big")), Some((90, Some(1_000))));
        assert_eq!(now(used(95, None, "small")), Some((95, None)));
        assert_eq!(now(used(95, Some(200), "small")), Some((95, Some(200))));
        log.push(EventKind::Compacted);
        let left = log.0.context.as_ref();
        assert_eq!(
            left.map(|its| (its.tokens, its.window)),
            Some((0, Some(200)))
        );
    }

    #[test]
    fn windows_follow_the_model_keep_for_legacy_adapters_and_reset_explicitly() {
        let mut log = Log::new();
        let used = |tokens, window, model: Option<&str>| {
            EventKind::context_used(ContextUsed {
                tokens,
                window,
                model: model.map(str::to_owned),
            })
        };
        log.push(used(40, Some(1_000), Some("a")));
        log.push(used(50, None, Some("b")));
        assert_eq!(
            log.0.context.as_ref().map(|its| (its.tokens, its.window)),
            Some((50, None)),
            "a changed model doesn't inherit the old window"
        );
        log.push(used(60, Some(2_000), Some("b")));
        log.push(used(70, None, None));
        assert_eq!(
            log.0.context.as_ref().map(|its| (its.tokens, its.window)),
            Some((70, None)),
            "a named model doesn't lend its window to an unknown one"
        );
        log.push(used(75, Some(1_200), None));
        log.push(used(80, None, None));
        assert_eq!(
            log.0.context.as_ref().map(|its| (its.tokens, its.window)),
            Some((80, Some(1_200))),
            "legacy model-less adapters keep their window"
        );
        log.push(used(90, Some(3_000), Some("b")));
        log.push(EventKind::context_used(ContextUsed::default()));
        assert_eq!(log.0.context, Some(ContextUsed::default()));
    }

    fn finished(end: TurnEnd) -> EventKind {
        EventKind::turn_finished(
            end,
            Usage {
                input: 5,
                ..Usage::default()
            },
        )
    }

    fn pr(state: PrState, checks: Checks, changes_requested: bool) -> EventKind {
        let pr = PullRequest {
            node: String::new(),
            title: String::new(),
            number: 482,
            url: String::new(),
            state,
            checks,
            changes_requested,
            status: PrStatus::of(state, checks, changes_requested),
        };
        EventKind::PrChanged {
            pr,
            note: String::new(),
        }
    }

    #[test]
    fn a_thread_keeps_every_pull_request_it_had() {
        let of = |number, state| {
            let EventKind::PrChanged { pr, note } = pr(state, Checks::None, false) else {
                unreachable!()
            };
            let pr = PullRequest { number, ..pr };
            EventKind::PrChanged { pr, note }
        };
        let mut log = Log::new();
        let its = |log: &Log| -> Vec<_> {
            let all = log.0.pull_requests();
            all.map(|pr| (pr.number, pr.state)).collect()
        };
        assert_eq!(its(&log), []);
        log.push(of(1, PrState::Open));
        log.push(of(1, PrState::Merged));
        assert_eq!(its(&log), [(1, PrState::Merged)]);
        log.push(of(2, PrState::Open));
        log.push(of(2, PrState::Closed));
        log.push(of(3, PrState::Draft));
        let (open, closed) = ((3, PrState::Draft), (2, PrState::Closed));
        let merged = (1, PrState::Merged);
        assert_eq!(its(&log), [open, merged, closed]);
        log.push(of(2, PrState::Open));
        assert_eq!(its(&log), [open, (2, PrState::Open), merged]);
        log.push(EventKind::Restored);
        assert_eq!(its(&log).len(), 3);
    }

    #[test]
    fn a_thread_never_lists_one_address_twice() {
        let of = |node: &str, repository: &str, state| {
            let EventKind::PrChanged { pr, note } = pr(state, Checks::None, false) else {
                unreachable!()
            };
            let (node, url) = (
                node.into(),
                format!("https://github.com/acme/{repository}/pull/482"),
            );
            let number = 482;
            let pr = PullRequest {
                node,
                number,
                url,
                ..pr
            };
            EventKind::PrChanged { pr, note }
        };
        for (before, now) in [
            (("N1", "api"), ("N1", "backend")),
            (("", "api"), ("N1", "api")),
            (("", "api"), ("N1", "backend")),
            (("N1", "api"), ("N2", "api")),
        ] {
            let mut log = Log::new();
            log.push(of(before.0, before.1, PrState::Open));
            log.push(of(now.0, now.1, PrState::Merged));
            let states: Vec<_> = log.0.pull_requests().map(|pr| pr.state).collect();
            assert_eq!(states, [PrState::Merged], "{before:?} {now:?}");
        }
        let mut log = Log::new();
        log.push(of("N1", "api", PrState::Open));
        log.push(of("N2", "backend", PrState::Open));
        assert_eq!(log.0.pull_requests().count(), 2);
        let has = |id: &str| log.0.pull_request(&id.parse().unwrap()).is_some();
        assert!(has("acme/before#482"), "it was renamed since");
        assert!(!has("git.acme.dev/acme/api#482"), "that's another one");
        let EventKind::PrChanged { mut pr, .. } = pr(PrState::Open, Checks::None, false) else {
            unreachable!()
        };
        pr.url.clear();
        let number = pr.number;
        let mut from_before = log.0.clone();
        from_before.has_pull_requests(vec![pr.clone()]);
        pr.url = format!("https://git.acme.dev/acme/api/pull/{number}");
        let mut elsewhere = log.0.clone();
        elsewhere.has_pull_requests(vec![pr]);
        let github = format!("acme/api#{number}").parse().unwrap();
        assert_eq!(elsewhere.pull_request(&github), None);
        let has = |id: String| from_before.pull_request(&id.parse().unwrap()).is_some();
        assert!(has(format!("acme/api#{number}")), "it had no address");
        assert!(!has(format!("git.acme.dev/acme/api#{number}")));
    }

    #[test]
    fn a_yes_belongs_to_one_try_and_leaves_with_it() {
        let trying = |folder: Option<&str>, agreed: Option<&str>| EventKind::Trying {
            folder: folder.map(str::to_owned),
            agreed: agreed.map(str::to_owned),
        };
        let mut log = Log::new();
        log.push(trying(Some("a"), None));
        let first = log.0.trying.clone().unwrap();
        log.push(trying(Some("a"), Some("0f")));
        let agreed = log.0.trying.clone().unwrap();
        assert!(agreed.since == first.since && agreed.agreed.is_some());
        log.push(trying(Some("b"), None));
        let other = log.0.trying.clone().unwrap();
        assert!(other.since != first.since && other.agreed.is_none());
        let why = Archived::ByHand;
        log.push(EventKind::archived(why));
        log.push(trying(Some("b"), Some("0f")));
        assert_eq!(log.0.trying, None);
    }

    #[test]
    fn a_thread_names_its_permission_request_until_a_note_says_how_that_ended() {
        let [first, second] = [1, 2].map(PermissionId::made_at);
        let note = |id, end| EventKind::Note {
            text: "Codex needs your permission.".into(),
            waits_for_you: false,
            permission: Some(NotePermission { id, end }),
        };
        let mut log = Log::new();
        log.push(note(first, None));
        assert_eq!(log.0.permission, Some(first));
        log.push(note(second, None));
        log.push(note(first, Some(PermissionEnd::Over)));
        assert_eq!(log.0.permission, Some(second), "an older one's end is late");
        log.push(note(second, Some(PermissionEnd::Unknown)));
        assert_eq!(log.0.permission, None);
        log.push(note(first, None));
        log.push(EventKind::archived(Archived::ByHand));
        assert_eq!(log.0.permission, None);
    }

    #[test]
    fn an_open_conversation_knows_what_wont_start() {
        let from_a_thread = || EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("hi")],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let waits = EventKind::Note {
            text: "It waits for you.".into(),
            waits_for_you: true,
            permission: None,
        };
        for ends in [waits, finished(TurnEnd::Interrupted)] {
            let mut log = Log::new();
            log.push(from_a_thread());
            assert_eq!(log.0.now().doing, Activity::Starting);
            log.push(ends);
            assert_eq!(log.0.now().doing, Activity::Over);
        }
    }

    #[test]
    fn why_a_thread_waits_for_you_goes_to_and_from_other_versions() {
        let mut summary = Log::new().0;
        let older = serde_json::to_value(&summary).unwrap();
        assert!(older.get("waits_for_you").is_none());
        summary.waits_for_you = Some(WaitsForYou::YouStoppedIt);
        let mut ours = serde_json::to_value(&summary).unwrap();
        assert_eq!(ours["waits_for_you"], "you_stopped_it");
        ours["waits_for_you"] = "a_reason_from_later".into();
        let read: Summary = serde_json::from_value(ours).unwrap();
        assert_eq!(read.waits_for_you, Some(WaitsForYou::Unknown));
        let read: Summary = serde_json::from_value(older).unwrap();
        assert_eq!(read.waits_for_you, None);
    }

    #[test]
    fn a_question_turns_it_amber_until_answered() {
        let mut log = Log::new();
        let id = QuestionId::made_at(1);
        assert_eq!(log.push(EventKind::TurnStarted), Mark::Running);
        let asked = EventKind::Asked {
            id,
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        assert_eq!(log.push(asked), Mark::NeedsYou);
        assert_eq!(log.0.waiting_since_ms, Some(30));
        let answer = |id| EventKind::Answered {
            id,
            answer: "1".into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        };
        assert_eq!(
            log.push(answer(QuestionId::made_at(2))),
            Mark::NeedsYou,
            "a different question"
        );
        assert_eq!(log.push(answer(id)), Mark::Running);
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Idle);
    }

    #[test]
    fn only_a_persons_answer_reads_a_thread_and_an_older_one_is_a_persons() {
        let older = r#"{"kind":"answered","id":"00000000000000000000000001","answer":"A",
            "device":"00000000000000000000000001"}"#;
        let theirs: EventKind = serde_json::from_str(older).unwrap();
        let mut a_threads = theirs.clone();
        let EventKind::Answered { id, from, .. } = &mut a_threads else {
            panic!("{theirs:?}");
        };
        assert_eq!(*from, None);
        *from = Some(Sender {
            thread: ThreadId::made_at(1),
            title: "Parent".into(),
        });
        let asked = EventKind::Asked {
            id: *id,
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        for (answered, is_unread) in [(theirs, false), (a_threads, true)] {
            let mut log = Log::new();
            log.push(EventKind::TurnStarted);
            log.push(asked.clone());
            log.push(finished(TurnEnd::Finished));
            log.push(EventKind::Unread {
                unread: true,
                because: None,
            });
            log.push(answered);
            assert_eq!((log.0.question, log.0.is_unread()), (None, is_unread));
        }
    }

    #[test]
    fn an_agent_that_asked_works_on_unless_the_question_blocks_it() {
        let id = QuestionId::made_at(1);
        let asked = |blocks| {
            let mut log = Log::new();
            log.push(EventKind::TurnStarted);
            let asked = EventKind::Asked {
                id,
                question: "Which?".into(),
                choices: vec![],
                pick: None,
                blocks,
                offer: None,
            };
            assert_eq!(log.push(asked), Mark::NeedsYou);
            log
        };
        let works = |log: &Log| Status::of(&log.0, OnItsDevice::default()).works();
        let mut log = asked(false);
        assert!(works(&log));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::NeedsYou);
        assert!(!works(&log), "its turn is over");

        let mut log = asked(true);
        assert!(!works(&log) && log.0.running);
        log.push(EventKind::Answered {
            id,
            answer: "A".into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        });
        assert!(works(&log));

        let mut log = asked(true);
        log.push(finished(TurnEnd::Finished));
        assert_eq!(log.push(EventKind::TurnStarted), Mark::NeedsYou);
        assert!(works(&log), "a new turn isn't held up by it");
    }

    #[test]
    fn whats_told_to_you_shows_while_it_waits_but_not_that_a_turn_ended() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        log.push(EventKind::Waiting(Wait {
            id: WaitId::made_at(1),
            what: Awaited::Review { pr: None },
            text: "a review".into(),
            until_ms: u64::MAX,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        }));
        log.push(finished(TurnEnd::Finished));
        assert_eq!((log.0.mark(), log.0.is_unread()), (Mark::Waiting, false));
        log.push(EventKind::Unread {
            unread: true,
            because: Some("Checks failed on #1: lint.".into()),
        });
        assert_eq!((log.0.mark(), log.0.is_unread()), (Mark::Waiting, true));
    }

    #[test]
    fn what_ends_is_unread_until_someone_reads_it() {
        let message = |device| EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let failed = || TurnEnd::Failed { error: "no".into() };
        for (end, is_unread) in [
            (TurnEnd::Finished, true),
            (failed(), true),
            (TurnEnd::Interrupted, false),
        ] {
            let mut log = Log::new();
            log.push(EventKind::TurnStarted);
            log.push(finished(end.clone()));
            assert_eq!(log.0.is_unread(), is_unread, "{end:?}");
        }

        let mut log = Log::new();
        log.push(finished(TurnEnd::Finished));
        log.push(message(None));
        log.push(EventKind::TurnStarted);
        assert!(!log.0.is_unread(), "it isn't over yet");
        log.push(finished(TurnEnd::Interrupted));
        assert!(
            log.0.is_unread(),
            "news from a thread doesn't mean you read it"
        );
        log.push(message(Some(DeviceId::made_at(1))));
        assert_eq!(log.0.unread, None, "you did when you wrote back");

        let last = log.0.last_active_ms;
        log.push(EventKind::Unread {
            unread: true,
            because: None,
        });
        log.push(EventKind::TurnStarted);
        log.push(finished(failed()));
        log.push(EventKind::Unread {
            unread: false,
            because: None,
        });
        assert_eq!((log.0.is_unread(), log.0.mark()), (false, Mark::Failed));
        log.push(EventKind::Unread {
            unread: true,
            because: None,
        });
        assert!(log.0.is_unread());
        assert!(log.0.last_active_ms < last + 60, "reading isn't activity");
        let last = log.0.last_active_ms;
        log.push(EventKind::responded(Response::default()));
        assert_eq!(log.0.last_active_ms, last, "nor is measuring");
    }

    #[test]
    fn a_subthreads_result_is_for_its_parent() {
        let mut log = Log::new();
        log.0.parent = Some(ThreadId::made_at(1));
        log.push(finished(TurnEnd::Finished));
        assert!(!log.0.is_unread());
        log.push(EventKind::Unread {
            unread: true,
            because: Some("why".into()),
        });
        assert!(!log.0.is_unread());
        assert_eq!(log.0.unread, None);
        assert_eq!(log.0.unread_because, None);

        let mut adopted = Log::new();
        adopted.push(finished(TurnEnd::Finished));
        assert!(adopted.0.is_unread());
        adopted.push(EventKind::ParentChanged {
            parent: Some(Sender {
                thread: ThreadId::made_at(1),
                title: "Parent".into(),
            }),
        });
        assert!(!adopted.0.is_unread());
        assert_eq!(adopted.0.unread, None);
        adopted.push(EventKind::ParentChanged { parent: None });
        assert!(
            !adopted.0.is_unread(),
            "detaching does not resurrect old unread state"
        );

        let mut legacy = Log::new();
        legacy.0.parent = Some(ThreadId::made_at(1));
        legacy.0.unread = Some(3);
        legacy.0.unread_because = Some("old".into());
        legacy.push(EventKind::ParentChanged { parent: None });
        assert!(!legacy.0.is_unread());
        assert_eq!(legacy.0.unread, None);
        assert_eq!(legacy.0.unread_because, None);

        let mut top_level = Log::new();
        top_level.push(finished(TurnEnd::Finished));
        assert!(top_level.0.is_unread());
        top_level.push(EventKind::ParentChanged { parent: None });
        assert!(
            top_level.0.is_unread(),
            "a no-op parent change on a top-level thread preserves unread"
        );
    }

    #[test]
    fn stopping_a_turn_withdraws_its_question_and_finishing_it_does_not() {
        let asked = || {
            let mut log = Log::new();
            log.push(EventKind::TurnStarted);
            log.push(EventKind::Asked {
                id: QuestionId::made_at(1),
                question: "?".into(),
                choices: vec![],
                pick: None,
                blocks: false,
                offer: None,
            });
            log
        };
        let message = |device, queued| EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device,
            queued,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let person = Some(DeviceId::made_at(1));
        assert_eq!(asked().push(finished(TurnEnd::Interrupted)), Mark::Idle);
        let mut log = asked();
        assert_eq!(log.push(message(person, true)), Mark::NeedsYou);
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::NeedsYou);
        assert_eq!(
            log.push(message(None, false)),
            Mark::NeedsYou,
            "a thread wrote that"
        );
        assert_eq!(
            log.push(message(person, false)),
            Mark::Running,
            "it starts on that"
        );
        assert_eq!(log.0.now().needs, None);
        let mut log = asked();
        log.push(finished(TurnEnd::Finished));
        let withdrawn = |id| EventKind::QuestionWithdrawn {
            id,
            question: "?".into(),
            dismissed: false,
        };
        let another = withdrawn(QuestionId::made_at(2));
        assert_eq!(log.push(another), Mark::NeedsYou);
        let its = withdrawn(log.0.question.unwrap());
        assert_eq!(log.push(its), Mark::Idle);
    }

    #[test]
    fn a_limit_pauses_rather_than_asking() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        let paused = EventKind::Paused {
            window: "5-hour".into(),
            until_ms: 99,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        };
        assert_eq!(log.push(paused.clone()), Mark::Paused);
        assert!(!log.0.goes_on_when_told(), "it would only hit the limit");
        assert_eq!(log.push(EventKind::TurnStarted), Mark::Running);
        log.push(paused);
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::archived(why)), Mark::Idle);
        assert_eq!(log.0.paused_until_ms, None, "an archived one stays quiet");
    }

    #[test]
    fn being_cut_off_pauses_it_and_keeps_its_question() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        let cut_off = EventKind::Paused {
            window: String::new(),
            until_ms: 99,
            auto_resume: true,
            tries_again: false,
            cut_off: Some(CutOff::Meh),
        };
        assert_eq!(log.push(cut_off.clone()), Mark::Paused);
        assert!(!log.0.failed && log.0.goes_on_when_told());
        assert_eq!(log.push(EventKind::Resumed), Mark::Idle);
        assert_eq!(log.0.cut_off, None);
        log.push(EventKind::TurnStarted);
        log.push(EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        });
        assert_eq!(log.push(cut_off), Mark::NeedsYou);
        assert_eq!(log.push(EventKind::TurnStarted), Mark::NeedsYou);
    }

    #[test]
    fn a_dead_sign_in_needs_you_until_it_works_again() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        let needed = EventKind::SignInNeeded {
            text: "Sign in to Claude on linux-02 again".into(),
            told: false,
        };
        assert_eq!(log.push(needed), Mark::NeedsYou);
        assert_eq!(log.push(finished(TurnEnd::Interrupted)), Mark::NeedsYou);
        assert!(log.0.waiting_since_ms.is_some());
        assert_eq!(log.push(EventKind::Resumed), Mark::Idle);
        assert_eq!(log.0.waiting_since_ms, None);
    }

    #[test]
    fn only_a_failure_or_change_request_marks_a_pull_request() {
        let mut log = Log::new();
        assert_eq!(
            log.push(pr(PrState::Open, Checks::Pending, false)),
            Mark::Idle
        );
        assert_eq!(
            log.push(pr(PrState::Open, Checks::Failing, false)),
            Mark::Failed
        );
        assert_eq!(
            log.push(pr(PrState::Open, Checks::Passing, true)),
            Mark::Failed
        );
        assert_eq!(
            log.push(pr(PrState::Closed, Checks::Failing, true)),
            Mark::Idle
        );
        assert_eq!(
            log.push(pr(PrState::Merged, Checks::Failing, false)),
            Mark::Done
        );
    }

    #[test]
    fn one_you_brought_back_is_kept_until_something_happens_in_it() {
        let mut log = Log::new();
        log.push(EventKind::archived(Archived::Merged));
        log.push(EventKind::Restored);
        assert!(log.0.restored && log.0.archived.is_none());
        log.push(EventKind::Renamed {
            title: "Keep me".into(),
        });
        assert!(log.0.restored);
        log.push(EventKind::TurnStarted);
        assert!(!log.0.restored);
    }

    #[test]
    fn catching_up_twice_is_harmless_but_a_gap_is_an_error() {
        let mut log = Log::new();
        log.push(finished(TurnEnd::Finished));
        let before = log.0.clone();
        let old = Event {
            seq: 2,
            at_ms: 20,
            kind: finished(TurnEnd::Finished),
        };
        log.0.apply(&old).unwrap();
        assert_eq!(log.0, before);
        let skipped = Event {
            seq: 9,
            at_ms: 90,
            kind: EventKind::TurnStarted,
        };
        assert_eq!(
            log.0.apply(&skipped),
            Err(ApplyError::Gap {
                expected: 3,
                got: 9
            })
        );
    }

    #[test]
    fn it_carries_the_one_thing_worth_reading_from_afar() {
        let mut log = Log::new();
        let said = |text: &str| EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::Text { text: text.into() }],
        };
        let step = |status| {
            EventKind::Step(Step {
                id: "1".into(),
                kind: StepKind::Run,
                subject: "cargo test".into(),
                status,
                files: vec![],
                result: vec![],
                helper: None,
                tool: None,
                brief: None,
                about: None,
                mcp: None,
            })
        };
        let id = QuestionId::made_at(1);
        let asked = EventKind::Asked {
            id,
            question: "One is broken. Fix it?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        };
        let mut after = |kind| {
            log.push(kind);
            (log.0.said.clone(), log.0.step.clone())
        };
        let words = |said: &str| Some(said.to_owned());
        let doing = words("Running cargo test");

        after(EventKind::TurnStarted);
        assert_eq!(after(step(StepStatus::Running)), (None, doing.clone()));
        assert_eq!(after(step(StepStatus::Done)), (None, doing.clone()));
        let now = after(said("Ten are fine. Checking the last."));
        assert_eq!(now, (words("Checking the last."), doing));
        assert_eq!(after(asked).0, words("Fix it?"));
        assert_eq!(after(said("I asked you.")).0, words("Fix it?"));
        let finished_asking = after(finished(TurnEnd::Finished));
        assert_eq!(finished_asking, (words("Fix it?"), None));
        after(EventKind::TurnStarted);
        let answer = EventKind::Answered {
            id,
            answer: "Yes".into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        };
        assert_eq!(after(answer), (None, None));
        after(said("Fixed."));
        assert_eq!(after(finished(TurnEnd::Finished)), (None, None));
        let error = "Claude is overloaded.\nTry later.".into();
        let failed = after(finished(TurnEnd::Failed { error }));
        assert_eq!(failed.0, words("Claude is overloaded."));
        assert_eq!(after(EventKind::TurnStarted), (None, None));
    }

    #[test]
    fn what_it_goes_on_with_by_itself_shows_between_turns_until_nothing_is_left() {
        let mut log = Log::new();
        let wake_up = |id: &str, at_ms| WakeUp {
            id: id.into(),
            text: String::new(),
            at_ms,
        };
        let plans = |wake_ups: &[WakeUp]| EventKind::WakeUps {
            wake_ups: wake_ups.to_vec(),
        };
        let both = [wake_up("later", Some(9)), wake_up("sometime", None)];
        log.push(EventKind::TurnStarted);
        assert_eq!(log.push(plans(&both)), Mark::Running);
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Waiting);
        assert_eq!(log.0.goes_on_at_ms(), Some(9));
        assert!(!log.0.is_unread(), "it isn't over yet");
        log.push(EventKind::TurnStarted);
        log.push(plans(&both[1..]));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Waiting);
        assert_eq!(log.0.goes_on_at_ms(), None);
        assert_eq!(log.push(plans(&[])), Mark::Idle);
    }

    #[test]
    fn a_wait_shows_between_turns_until_it_is_over() {
        let mut log = Log::new();
        let wait = |at| Wait {
            id: WaitId::made_at(at),
            what: Awaited::Checks { pr: None },
            text: "checks on #482".into(),
            until_ms: 99,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        };
        let (checks, other) = (wait(1), wait(2));
        log.push(EventKind::TurnStarted);
        assert_eq!(log.push(EventKind::Waiting(checks.clone())), Mark::Running);
        log.push(EventKind::Waiting(other.clone()));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Waiting);
        assert_eq!(log.0.goes_on_at_ms(), None, "that's when it gives up");
        let over = |wait: &Wait| EventKind::WaitOver {
            id: wait.id,
            end: WaitEnd::Happened,
            note: String::new(),
            taken: None,
        };
        assert_eq!(log.push(over(&checks)), Mark::Waiting);
        assert_eq!(log.push(over(&other)), Mark::Idle);
    }

    #[test]
    fn archiving_stops_what_runs_or_is_about_to() {
        let is_about_to_start = |log: &Log| log.0.now().doing == Activity::Starting;
        let is_busy = |log: &Log| Status::of(&log.0, OnItsDevice::default()).is_busy();
        let mut log = Log::new();
        assert!(!is_busy(&log));
        log.0.due = true;
        assert!(is_about_to_start(&log) && is_busy(&log));
        log.0.failed = true;
        assert!(is_busy(&log), "it tries again");
        log.0.paused_until_ms = Some(1);
        assert!(!is_about_to_start(&log), "it waits for its limit");
        log.0.paused_until_ms = None;
        log.push(EventKind::TurnStarted);
        assert!(!is_about_to_start(&log) && is_busy(&log));
        log.push(finished(TurnEnd::Interrupted));
        log.0.due = true;
        let why = Archived::ByHand;
        log.push(EventKind::archived(why));
        assert!(!is_busy(&log), "it was archived already");
    }

    #[test]
    fn work_left_running_in_the_background_keeps_it_running() {
        let mut log = Log::new();
        let tasks = |subjects: &[&str]| EventKind::Background {
            tasks: subjects
                .iter()
                .map(|subject| BackgroundTask {
                    id: (*subject).into(),
                    subject: (*subject).into(),
                    since_ms: None,
                    is_left: false,
                    helper: None,
                })
                .collect(),
        };
        log.push(EventKind::TurnStarted);
        log.push(tasks(&["Run the tests"]));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Running);
        assert!(!log.0.running && log.0.now().is_running());
        assert_eq!(log.push(tasks(&[])), Mark::Idle);
        assert!(!log.0.now().is_running());
        log.push(tasks(&["Run the tests"]));
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::archived(why)), Mark::Idle);
        assert!(log.0.background.is_empty());
    }

    #[test]
    fn what_runs_in_the_background_has_run_since_it_was_first_heard_of() {
        let mut log = Log::new();
        let tasks = |ids: &[&str]| EventKind::Background {
            tasks: ids
                .iter()
                .map(|id| BackgroundTask {
                    id: (*id).into(),
                    subject: (*id).into(),
                    since_ms: None,
                    is_left: false,
                    helper: None,
                })
                .collect(),
        };
        log.push(EventKind::TurnStarted);
        log.push(tasks(&["tests"]));
        let first = log.0.background[0].since_ms;
        log.push(tasks(&["tests", "build"]));
        let since: Vec<_> = log.0.background.iter().map(|it| it.since_ms).collect();
        assert_eq!(since[0], first);
        assert!(since[1] > first);
    }

    #[test]
    fn archiving_ends_what_it_waits_for_and_plans() {
        let mut log = Log::new();
        log.push(EventKind::Waiting(Wait {
            id: WaitId::made_at(1),
            what: Awaited::Checks { pr: None },
            text: "checks".into(),
            until_ms: 9,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        }));
        let wake_ups = vec![WakeUp {
            id: "one".into(),
            text: String::new(),
            at_ms: None,
        }];
        log.push(EventKind::WakeUps {
            wake_ups: wake_ups.clone(),
        });
        assert_eq!((log.0.waits.len(), &log.0.wake_ups), (1, &wake_ups));
        let why = Archived::ByHand;
        log.push(EventKind::archived(why));
        assert!(log.0.waits.is_empty() && log.0.wake_ups.is_empty());
    }

    #[test]
    fn what_goes_on_by_itself_and_what_waits_for_someone_or_is_done() {
        let (wait, question) = (WaitId::made_at(1), QuestionId::made_at(1));
        let message = || EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let asked = |blocks| EventKind::Asked {
            id: question,
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks,
            offer: None,
        };
        let paused = |auto_resume| EventKind::Paused {
            window: "5-hour".into(),
            until_ms: 99,
            auto_resume,
            tries_again: false,
            cut_off: None,
        };
        let runs = |subjects: &[&str]| EventKind::Background {
            tasks: subjects
                .iter()
                .map(|subject| BackgroundTask {
                    id: (*subject).into(),
                    subject: (*subject).into(),
                    since_ms: None,
                    is_left: false,
                    helper: None,
                })
                .collect(),
        };
        let plans = |ids: &[&str]| EventKind::WakeUps {
            wake_ups: ids
                .iter()
                .map(|id| WakeUp {
                    id: (*id).into(),
                    text: String::new(),
                    at_ms: None,
                })
                .collect(),
        };
        let waiting = EventKind::Waiting(Wait {
            id: wait,
            what: Awaited::Review { pr: None },
            text: "a review".into(),
            until_ms: 99,
            has_deadline: false,
            is_automatic: false,
            auto_track: Default::default(),
        });
        let wait_over = EventKind::WaitOver {
            id: wait,
            end: WaitEnd::Happened,
            note: String::new(),
            taken: None,
        };
        let sign_in = EventKind::SignInNeeded {
            text: "Sign in".into(),
            told: false,
        };
        let start = || EventKind::TurnStarted;
        let done = || finished(TurnEnd::Finished);
        let failed = || finished(TurnEnd::Failed { error: "no".into() });
        let stopped = || finished(TurnEnd::Interrupted);
        let archived = EventKind::archived(Archived::ByHand);
        let answered = EventKind::Answered {
            id: question,
            answer: "A".into(),
            device: DeviceId::made_at(1),
            queued: false,
            from: None,
        };
        let cases: Vec<(&str, Vec<(EventKind, bool)>)> = vec![
            ("a new one", vec![(message(), true), (start(), true)]),
            ("a turn", vec![(start(), true), (done(), false)]),
            ("a failure", vec![(start(), true), (failed(), false)]),
            ("a stop", vec![(start(), true), (stopped(), false)]),
            (
                "over, on, and over again",
                vec![
                    (start(), true),
                    (done(), false),
                    (message(), true),
                    (start(), true),
                    (done(), false),
                ],
            ),
            (
                "a queued message starts the next turn",
                vec![(start(), true), (message(), true), (done(), true)],
            ),
            (
                "something in the background",
                vec![
                    (start(), true),
                    (runs(&["tests"]), true),
                    (done(), true),
                    (runs(&[]), false),
                ],
            ),
            (
                "a failure, whatever is in the background or planned",
                vec![
                    (start(), true),
                    (runs(&["tests"]), true),
                    (plans(&["c1"]), true),
                    (failed(), false),
                    (runs(&[]), false),
                    (start(), true),
                ],
            ),
            (
                "a failure beside a wait",
                vec![(start(), true), (waiting.clone(), true), (failed(), true)],
            ),
            (
                "a wait",
                vec![
                    (start(), true),
                    (waiting.clone(), true),
                    (done(), true),
                    (wait_over, false),
                ],
            ),
            (
                "a planned wake-up",
                vec![
                    (start(), true),
                    (plans(&["c1"]), true),
                    (done(), true),
                    (plans(&[]), false),
                ],
            ),
            (
                "a pause that ends by itself",
                vec![(start(), true), (paused(true), true), (stopped(), true)],
            ),
            (
                "a pause someone has to end",
                vec![(start(), true), (paused(false), false), (message(), false)],
            ),
            (
                "a sign-in, whatever else it waits for",
                vec![
                    (start(), true),
                    (waiting.clone(), true),
                    (sign_in, false),
                    (stopped(), false),
                ],
            ),
            (
                "a question between turns",
                vec![
                    (start(), true),
                    (asked(false), true),
                    (done(), false),
                    (start(), true),
                ],
            ),
            (
                "a question that blocks its turn",
                vec![(start(), true), (asked(true), false), (answered, true)],
            ),
            (
                "a question beside a wait",
                vec![
                    (start(), true),
                    (waiting.clone(), true),
                    (asked(false), true),
                    (done(), true),
                ],
            ),
            (
                "an archived one",
                vec![(message(), true), (waiting, true), (archived, false)],
            ),
        ];
        assert!(!Log::new().0.goes_on_by_itself());
        for (what, events) in cases {
            let mut log = Log::new();
            for (at, (kind, goes_on)) in events.into_iter().enumerate() {
                log.push(kind);
                assert_eq!(log.0.goes_on_by_itself(), goes_on, "{what}, event {at}");
            }
        }
    }

    #[test]
    fn a_quiet_turn_clears_summary_said_and_stays_read() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        log.push(EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("Still waiting on CI.")],
        });
        assert_eq!(log.0.said.as_deref(), Some("Still waiting on CI."));
        log.push(EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Default::default(),
            nothing_for_you: true,
            goes_on: false,
        });
        assert_eq!(log.0.said, None);
        assert_eq!(log.0.unread, None);
    }
}
