use crate::{
    event::{
        Archived, BackgroundTask, Checks, CutOff, Event, EventKind, ModelChoice, PrState,
        PullRequest, StepStatus, TurnEnd, Usage, Wait, WakeUp,
    },
    extension::Notes,
    gist,
    id::{ProfileId, QuestionId, ThreadId},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    NeedsYou,
    Running,
    Failed,
    Done,
    Paused,
    Waiting,
    Idle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Summary {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub parent: Option<ThreadId>,
    pub running: bool,
    pub question: Option<QuestionId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked: bool,
    pub waiting_since_ms: Option<u64>,
    pub paused_until_ms: Option<u64>,
    pub auto_resume: bool,
    #[serde(default)]
    pub tries_again: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_off: Option<CutOff>,
    pub failed: bool,
    pub pr: Option<PullRequest>,
    pub usage: Usage,
    pub last_active_ms: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: Option<Archived>,
    #[serde(default)]
    pub archived_at_ms: Option<u64>,
    #[serde(default)]
    pub restored: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub due: bool,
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
    pub unread: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trying: Option<Trying>,
    #[serde(default, skip_serializing_if = "Notes::is_empty")]
    #[cfg_attr(feature = "typescript", ts(skip))]
    pub notes: Notes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Trying {
    pub folder: String,
    pub since: u64,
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
            running: false,
            question: None,
            blocked: false,
            waiting_since_ms: None,
            paused_until_ms: None,
            auto_resume: false,
            tries_again: false,
            cut_off: None,
            failed: false,
            pr: None,
            usage: Usage::default(),
            last_active_ms: event.at_ms,
            pinned: false,
            archived: None,
            archived_at_ms: None,
            restored: false,
            due: false,
            waits: vec![],
            wake_ups: vec![],
            sign_in: None,
            said: None,
            step: None,
            background: vec![],
            trying: None,
            notes: Notes::new(),
            unread: None,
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
        match &event.kind {
            EventKind::Created { .. } => return Err(ApplyError::NotCreated),
            EventKind::Renamed { title } => self.title.clone_from(title),
            EventKind::TurnStarted => {
                self.running = true;
                self.blocked = false;
                self.due = false;
                self.failed = false;
                self.go_on();
                self.restored = false;
                self.signed_in();
                if self.question.is_none() {
                    self.hush();
                }
            }
            EventKind::AgentMessage { content, .. } | EventKind::Replied { content, .. }
                if self.question.is_none() =>
            {
                self.said = gist::said(content).or(self.said.take());
            }
            EventKind::Step(step)
                if step.status == StepStatus::Running && step.helper.is_none() =>
            {
                self.step = gist::step(step);
            }
            EventKind::Asked {
                id,
                question,
                blocks,
                ..
            } => {
                self.question = Some(*id);
                self.blocked = *blocks;
                self.said = gist::question(question);
                self.waiting_since_ms = Some(event.at_ms);
            }
            EventKind::Answered { id, .. } if self.question == Some(*id) => {
                self.stop_waiting();
                self.unread = None;
            }
            EventKind::ModelChanged { choice } => self.choice = choice.clone(),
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
            EventKind::TurnFinished { end, usage } => {
                self.running = false;
                self.failed = matches!(end, TurnEnd::Failed { .. });
                self.due &= !self.failed;
                if *end != TurnEnd::Finished {
                    self.stop_waiting();
                }
                self.step = None;
                if let TurnEnd::Failed { error } = end {
                    self.said = gist::line(error);
                } else if self.question.is_none() {
                    self.said = None;
                }
                let says_something = *end != TurnEnd::Interrupted && self.question.is_none();
                if says_something && self.parent.is_none() {
                    self.unread = Some(event.seq);
                }
                self.usage.add(usage);
            }
            EventKind::PrChanged { pr, .. } => {
                self.pr = Some(pr.clone());
                self.restored = false;
            }
            EventKind::Pinned { pinned } => self.pinned = *pinned,
            EventKind::Unread { unread } => self.unread = unread.then_some(event.seq),
            EventKind::Trying { folder } => {
                self.trying = folder.clone().map(|folder| Trying {
                    folder,
                    since: event.seq,
                });
            }
            EventKind::Noted { by, note } if note.is_null() => drop(self.notes.remove(by)),
            EventKind::Noted { by, note } => drop(self.notes.insert(by.clone(), note.clone())),
            EventKind::Archived { why } => {
                self.archived = Some(*why);
                self.archived_at_ms = Some(event.at_ms);
                self.sign_in = None;
                self.go_on();
                self.stop_waiting();
                self.hush();
                self.waits.clear();
                self.wake_ups.clear();
                self.unread = None;
                self.background.clear();
                self.trying = None;
            }
            EventKind::Delivered { .. } | EventKind::MessageRemoved { .. } => self.due = false,
            EventKind::Waiting(wait) => self.waits.push(wait.clone()),
            EventKind::WaitOver { id, .. } => self.waits.retain(|wait| wait.id != *id),
            EventKind::WakeUps { wake_ups } => self.wake_ups.clone_from(wake_ups),
            EventKind::Background { tasks } => self.runs_behind(tasks, event.at_ms),
            EventKind::Restored => {
                self.restore();
                self.restored = true;
            }
            EventKind::UserMessage { device, .. } => {
                self.restore();
                if device.is_some() {
                    self.unread = None;
                }
                self.due = true;
                if !self.running {
                    self.stop_waiting();
                }
            }
            _ => {}
        }
        self.seq = event.seq;
        let is_silent = match &event.kind {
            EventKind::Pinned { .. }
            | EventKind::Unread { .. }
            | EventKind::Archived { .. }
            | EventKind::Trying { .. }
            | EventKind::Noted { .. } => true,
            EventKind::PrChanged { note, .. } => note.is_empty(),
            _ => false,
        };
        if !is_silent {
            self.last_active_ms = event.at_ms;
        }
        Ok(())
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

    pub fn is_busy(&self) -> bool {
        self.running || !self.background.is_empty()
    }

    pub fn is_about_to_start(&self) -> bool {
        self.due && matches!(self.mark(), Mark::Idle | Mark::Done | Mark::Failed)
    }

    pub fn archiving_stops_it(&self) -> bool {
        self.archived.is_none() && (self.is_busy() || self.is_about_to_start())
    }

    pub fn is_working(&self) -> bool {
        let in_a_turn = self.running && !self.blocked;
        in_a_turn || !self.background.is_empty()
    }

    pub fn goes_on_later(&self) -> bool {
        !self.waits.is_empty() || !self.wake_ups.is_empty()
    }

    pub fn goes_on_at_ms(&self) -> Option<u64> {
        let waits = self.waits.iter().map(|wait| wait.until_ms);
        let wake_ups = self.wake_ups.iter().filter_map(|wake_up| wake_up.at_ms);
        waits.chain(wake_ups).min()
    }

    pub fn is_unread(&self) -> bool {
        let is_over = matches!(self.mark(), Mark::Idle | Mark::Done | Mark::Failed);
        self.unread.is_some() && is_over && !self.due
    }

    pub fn goes_on_when_told(&self) -> bool {
        self.paused_until_ms.is_some()
            && (self.tries_again || self.cut_off.is_some() || !self.auto_resume)
    }

    pub fn mark(&self) -> Mark {
        if self.question.is_some() || self.sign_in.is_some() {
            return Mark::NeedsYou;
        }
        if self.is_busy() {
            return Mark::Running;
        }
        if self.paused_until_ms.is_some() {
            return Mark::Paused;
        }
        match &self.pr {
            Some(pr) if pr.state == PrState::Merged => Mark::Done,
            _ if self.failed => Mark::Failed,
            _ if self.goes_on_later() => Mark::Waiting,
            Some(pr)
                if pr.state != PrState::Closed
                    && (pr.checks == Checks::Failing || pr.changes_requested) =>
            {
                Mark::Failed
            }
            _ => Mark::Idle,
        }
    }

    fn go_on(&mut self) {
        (self.paused_until_ms, self.cut_off) = (None, None);
    }

    fn restore(&mut self) {
        self.archived = None;
        self.archived_at_ms = None;
    }

    fn stop_waiting(&mut self) {
        self.blocked = false;
        if self.question.take().is_some() {
            self.said = None;
        }
        if self.sign_in.is_none() {
            self.waiting_since_ms = None;
        }
    }

    fn hush(&mut self) {
        self.said = None;
        self.step = None;
    }

    fn signed_in(&mut self) {
        if self.sign_in.take().is_some() && self.question.is_none() {
            self.waiting_since_ms = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::Block,
        event::{Awaited, Step, StepKind, WaitEnd},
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

    fn finished(end: TurnEnd) -> EventKind {
        EventKind::TurnFinished {
            end,
            usage: Usage {
                input: 5,
                ..Usage::default()
            },
        }
    }

    fn pr(state: PrState, checks: Checks, changes_requested: bool) -> EventKind {
        let pr = PullRequest {
            number: 482,
            url: String::new(),
            state,
            checks,
            changes_requested,
        };
        EventKind::PrChanged {
            pr,
            note: String::new(),
        }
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
        let mut log = asked(false);
        assert!(log.0.is_working());
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::NeedsYou);
        assert!(!log.0.is_working(), "its turn is over");

        let mut log = asked(true);
        assert!(!log.0.is_working() && log.0.running);
        log.push(EventKind::Answered {
            id,
            answer: "A".into(),
            device: DeviceId::made_at(1),
            queued: false,
        });
        assert!(log.0.is_working());

        let mut log = asked(true);
        log.push(finished(TurnEnd::Finished));
        assert_eq!(log.push(EventKind::TurnStarted), Mark::NeedsYou);
        assert!(log.0.is_working(), "a new turn isn't held up by it");
    }

    #[test]
    fn what_ends_is_unread_until_someone_reads_it() {
        let message = |device| EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device,
            queued: false,
            from: None,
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
        log.push(EventKind::Unread { unread: true });
        log.push(EventKind::TurnStarted);
        log.push(finished(failed()));
        log.push(EventKind::Unread { unread: false });
        assert_eq!((log.0.is_unread(), log.0.mark()), (false, Mark::Failed));
        log.push(EventKind::Unread { unread: true });
        assert!(log.0.is_unread());
        assert!(log.0.last_active_ms < last + 60, "reading isn't activity");
    }

    #[test]
    fn a_subthreads_result_is_for_its_parent() {
        let mut log = Log::new();
        log.0.parent = Some(ThreadId::made_at(1));
        log.push(finished(TurnEnd::Finished));
        assert!(!log.0.is_unread());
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
        let message = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device: None,
            queued: false,
            from: None,
        };
        assert_eq!(asked().push(finished(TurnEnd::Interrupted)), Mark::Idle);
        let mut log = asked();
        assert_eq!(log.push(message.clone()), Mark::NeedsYou, "it's queued");
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::NeedsYou);
        assert_eq!(log.push(message), Mark::Idle);
        let mut log = asked();
        log.push(finished(TurnEnd::Finished));
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::Archived { why }), Mark::Idle);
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
        assert_eq!(log.push(EventKind::Archived { why }), Mark::Idle);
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
        assert_eq!(log.push(needed.clone()), Mark::NeedsYou);
        assert_eq!(log.push(finished(TurnEnd::Interrupted)), Mark::NeedsYou);
        assert!(log.0.waiting_since_ms.is_some());
        assert_eq!(log.push(EventKind::Resumed), Mark::Idle);
        assert_eq!(log.0.waiting_since_ms, None);
        log.push(needed);
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::Archived { why }), Mark::Idle);
    }

    #[test]
    fn failures_are_red_and_a_new_turn_clears_them() {
        let mut log = Log::new();
        log.push(EventKind::TurnStarted);
        let failed = finished(TurnEnd::Failed {
            error: "overloaded".into(),
        });
        assert_eq!(log.push(failed), Mark::Failed);
        assert_eq!(log.push(EventKind::TurnStarted), Mark::Running);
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
        log.push(EventKind::Archived {
            why: Archived::Merged,
        });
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
        log.push(plans(&both));
        let why = Archived::ByHand;
        log.push(EventKind::Archived { why });
        assert_eq!(log.0.wake_ups, []);
    }

    #[test]
    fn a_wait_shows_between_turns_until_it_is_over() {
        let mut log = Log::new();
        let wait = |at| Wait {
            id: WaitId::made_at(at),
            what: Awaited::Checks,
            text: "checks on #482".into(),
            until_ms: 99,
        };
        let (checks, other) = (wait(1), wait(2));
        log.push(EventKind::TurnStarted);
        assert_eq!(log.push(EventKind::Waiting(checks.clone())), Mark::Running);
        log.push(EventKind::Waiting(other.clone()));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Waiting);
        let over = |wait: &Wait| EventKind::WaitOver {
            id: wait.id,
            end: WaitEnd::Happened,
            note: String::new(),
        };
        assert_eq!(log.push(over(&checks)), Mark::Waiting);
        assert_eq!(log.push(over(&other)), Mark::Idle);
        log.push(EventKind::Waiting(checks));
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::Archived { why }), Mark::Idle);
    }

    #[test]
    fn archiving_stops_what_runs_or_is_about_to() {
        let mut log = Log::new();
        assert!(!log.0.archiving_stops_it());
        log.0.due = true;
        assert!(log.0.is_about_to_start() && log.0.archiving_stops_it());
        log.0.failed = true;
        assert!(log.0.archiving_stops_it(), "it tries again");
        log.0.paused_until_ms = Some(1);
        assert!(!log.0.is_about_to_start(), "it waits for its limit");
        log.0.paused_until_ms = None;
        log.push(EventKind::TurnStarted);
        assert!(!log.0.is_about_to_start() && log.0.archiving_stops_it());
        log.push(finished(TurnEnd::Interrupted));
        log.0.due = true;
        let why = Archived::ByHand;
        log.push(EventKind::Archived { why });
        assert!(!log.0.archiving_stops_it(), "it was archived already");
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
                })
                .collect(),
        };
        log.push(EventKind::TurnStarted);
        log.push(tasks(&["Run the tests"]));
        assert_eq!(log.push(finished(TurnEnd::Finished)), Mark::Running);
        assert!(!log.0.running && log.0.is_busy());
        assert_eq!(log.push(tasks(&[])), Mark::Idle);
        assert!(!log.0.is_busy());
        log.push(tasks(&["Run the tests"]));
        let why = Archived::ByHand;
        assert_eq!(log.push(EventKind::Archived { why }), Mark::Idle);
        assert!(log.0.background.is_empty());
    }
}
