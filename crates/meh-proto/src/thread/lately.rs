use super::{Doing, Summary};
use crate::{
    event::{Event, EventKind, Step, StepKind, StepStatus},
    gist,
};
use serde::{Deserialize, Serialize};

const STEPS: usize = 6;
const STEPS_OF_A_HELPER: usize = 3;
const HELPERS: usize = 8;
const SPANS: usize = 24;
const A_MOMENT_MS: u64 = 30_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lately {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Did>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub helpers: Vec<Helper>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Did {
    pub id: String,
    pub kind: StepKind,
    pub what: String,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Helper {
    pub id: String,
    #[serde(default)]
    pub what: String,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Did>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spent {
    Working,
    Asking,
    #[serde(other)]
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub is: Spent,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
}

impl Helper {
    pub fn is_going(&self) -> bool {
        self.to_ms.is_none() || self.steps.iter().any(|did| did.to_ms.is_none())
    }
}

impl Lately {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn saw(&mut self, event: &Event) {
        match &event.kind {
            EventKind::TurnStarted => {
                self.answer = None;
                self.steps.clear();
                self.helpers.retain(Helper::is_going);
            }
            EventKind::Step(step) => self.saw_step(step, event.at_ms),
            EventKind::Archived { .. } => *self = Self::default(),
            _ => {}
        }
    }

    fn saw_step(&mut self, step: &Step, at_ms: u64) {
        let is_over = step.status != StepStatus::Running;
        if let Some(helper) = self.helpers.iter_mut().find(|it| it.id == step.id) {
            helper.to_ms = is_over.then_some(at_ms);
            helper.failed = step.status == StepStatus::Failed;
            return;
        }
        let (its, most) = match &step.helper {
            Some(of) => (&mut self.helper(of, at_ms).steps, STEPS_OF_A_HELPER),
            None => (&mut self.steps, STEPS),
        };
        match its.iter_mut().find(|did| did.id == step.id) {
            Some(did) => did.to_ms = is_over.then_some(at_ms),
            None => its.push(Did {
                id: step.id.clone(),
                kind: step.kind,
                what: gist::subject(step).unwrap_or_default(),
                from_ms: at_ms,
                to_ms: is_over.then_some(at_ms),
            }),
        }
        keep_the_last(its, most, |did| did.to_ms.is_some());
    }

    fn helper(&mut self, of: &str, at_ms: u64) -> &mut Helper {
        if let Some(at) = self.helpers.iter().position(|it| it.id == of) {
            return &mut self.helpers[at];
        }
        let steps = self.helpers.iter_mut().map(|it| &mut it.steps);
        let began = steps.chain([&mut self.steps]).find_map(|its| {
            let at = its.iter().position(|did| did.id == of)?;
            Some(its.remove(at))
        });
        keep_the_last(&mut self.helpers, HELPERS - 1, |it| !it.is_going());
        let (what, from_ms, to_ms) = began.map_or((String::new(), at_ms, None), |did| {
            (did.what, did.from_ms, did.to_ms)
        });
        self.helpers.push(Helper {
            id: of.to_owned(),
            what,
            from_ms,
            to_ms,
            failed: false,
            steps: vec![],
        });
        let last = self.helpers.len() - 1;
        &mut self.helpers[last]
    }

    pub(super) fn stops(&mut self, at_ms: u64) {
        let stops = |did: &mut Did| {
            did.to_ms.get_or_insert(at_ms);
        };
        self.steps.iter_mut().for_each(stops);
        for helper in &mut self.helpers {
            helper.to_ms.get_or_insert(at_ms);
            helper.steps.iter_mut().for_each(stops);
        }
    }

    pub(super) fn spends(&mut self, now: Option<Spent>, at_ms: u64) {
        let last = self.spans.last_mut();
        if let Some(open) = last.filter(|span| span.to_ms.is_none()) {
            if now == Some(open.is) {
                return;
            }
            open.to_ms = Some(at_ms);
        }
        let Some(is) = now else {
            return;
        };
        let was_a_moment_ago =
            |span: &&mut Span| span.to_ms.is_some_and(|to| at_ms < to + A_MOMENT_MS);
        let last = self.spans.last_mut().filter(|span| span.is == is);
        match last.filter(was_a_moment_ago) {
            Some(span) => span.to_ms = None,
            None => self.spans.push(Span {
                is,
                from_ms: at_ms,
                to_ms: None,
            }),
        }
        keep_the_last(&mut self.spans, SPANS, |_| true);
    }
}

impl Summary {
    pub(super) fn spends(&self) -> Option<Spent> {
        let now = self.now();
        match now.doing {
            _ if now.needs.is_some() => Some(Spent::Asking),
            Doing::Working(_) => Some(Spent::Working),
            Doing::Later(_) => Some(Spent::Waiting),
            Doing::Starting | Doing::Over | Doing::Archived => None,
        }
    }
}

fn keep_the_last<T>(all: &mut Vec<T>, most: usize, may_go: impl Fn(&T) -> bool) {
    let mut too_many = all.len().saturating_sub(most);
    all.retain(|it| {
        let goes = too_many > 0 && may_go(it);
        too_many -= usize::from(goes);
        !goes
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        event::{Archived, BackgroundTask, ModelChoice, TurnEnd, Usage},
        id::{DeviceId, MessageId, ProfileId, QuestionId},
    };

    struct Log(Summary, u64);

    impl Log {
        fn new() -> Self {
            let kind = EventKind::Created {
                title: "New thread".into(),
                profile: ProfileId::made_at(1),
                choice: ModelChoice {
                    model: "opus".into(),
                    effort: None,
                },
                parent: None,
            };
            let (seq, at_ms) = (1, 0);
            let summary = Summary::start(&Event { seq, at_ms, kind }).unwrap();
            Self(summary, 0)
        }

        fn at(&mut self, minute: u64, kind: EventKind) {
            let (seq, at_ms) = (self.0.seq + 1, minute * 60_000);
            self.1 = at_ms;
            self.0.apply(&Event { seq, at_ms, kind }).unwrap();
        }

        fn spans(&self) -> Vec<(Spent, u64, Option<u64>)> {
            let minutes = |ms: u64| ms / 60_000;
            let spans = self.0.lately.spans.iter();
            spans
                .map(|it| (it.is, minutes(it.from_ms), it.to_ms.map(minutes)))
                .collect()
        }

        fn whats(&self) -> Vec<&str> {
            let steps = self.0.lately.steps.iter();
            steps.map(|did| did.what.as_str()).collect()
        }
    }

    fn step(id: &str, of: Option<&str>, status: StepStatus) -> EventKind {
        EventKind::Step(Step {
            id: id.into(),
            kind: StepKind::Run,
            subject: format!("do {id}\nand more"),
            status,
            files: vec![],
            result: vec![],
            helper: of.map(str::to_owned),
            tool: None,
            brief: None,
        })
    }

    fn over() -> EventKind {
        EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
        }
    }

    fn says(text: &str) -> EventKind {
        EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![crate::content::Block::text(text)],
        }
    }

    use StepStatus::{Done, Failed, Running};

    #[test]
    fn it_knows_when_it_worked_asked_and_waited() {
        let question = QuestionId::made_at(1);
        let mut log = Log::new();
        log.at(1, EventKind::TurnStarted);
        log.at(
            5,
            EventKind::Asked {
                id: question,
                question: "Which?".into(),
                choices: vec!["This".into(), "That".into()],
                pick: None,
                blocks: true,
                offer: None,
            },
        );
        assert_eq!(log.0.choices, ["This", "That"]);
        log.at(
            9,
            EventKind::Answered {
                id: question,
                answer: "This".into(),
                device: DeviceId::made_at(1),
                queued: false,
            },
        );
        assert!(log.0.choices.is_empty());
        log.at(12, over());
        log.at(12, EventKind::TurnStarted);
        log.at(14, over());
        log.at(20, EventKind::TurnStarted);
        assert_eq!(
            log.spans(),
            [
                (Spent::Working, 1, Some(5)),
                (Spent::Asking, 5, Some(9)),
                (Spent::Working, 9, Some(14)),
                (Spent::Working, 20, None),
            ],
            "a turn right after another is the same work"
        );
    }

    #[test]
    fn it_keeps_the_last_steps_and_never_loses_one_thats_going() {
        let mut log = Log::new();
        log.at(1, EventKind::TurnStarted);
        log.at(1, step("long", None, Running));
        for at in 0..9 {
            log.at(2, step(&format!("s{at}"), None, Running));
            log.at(3, step(&format!("s{at}"), None, Done));
        }
        let kept = ["do long", "do s4", "do s5", "do s6", "do s7", "do s8"];
        assert_eq!(log.whats(), kept);
        log.at(4, says("It works. The tests pass."));
        log.at(4, over());
        assert!(log.0.lately.steps.iter().all(|did| did.to_ms.is_some()));
        assert_eq!(log.0.lately.answer.as_deref(), Some("The tests pass."));
        log.at(5, EventKind::TurnStarted);
        assert!(log.whats().is_empty() && log.0.lately.answer.is_none());
        let why = Archived::ByHand;
        log.at(6, EventKind::Archived { why });
        assert!(log.0.lately.is_empty());
    }

    #[test]
    fn a_step_that_others_name_is_a_helper_with_steps_of_its_own() {
        let mut log = Log::new();
        log.at(1, EventKind::TurnStarted);
        log.at(1, step("a", None, Running));
        log.at(1, step("b", None, Running));
        log.at(2, step("a1", Some("a"), Running));
        log.at(3, step("a1", Some("a"), Done));
        log.at(3, step("a2", Some("a"), Running));
        log.at(4, step("deep", Some("a2"), Running));
        assert_eq!(log.whats(), ["do b"]);
        let of = |log: &Log| -> Vec<_> {
            let helpers = log.0.lately.helpers.iter();
            helpers
                .map(|it| (it.what.clone(), it.steps.len(), it.is_going()))
                .collect()
        };
        let is = |what: &str, steps, going| (what.to_owned(), steps, going);
        assert_eq!(of(&log), [is("do a", 1, true), is("do a2", 1, true)]);
        log.at(5, step("deep", Some("a2"), Done));
        log.at(5, step("a2", Some("a"), Failed));
        log.at(6, step("a", None, Done));
        assert_eq!(of(&log), [is("do a", 1, false), is("do a2", 1, false)]);
        assert!(log.0.lately.helpers[1].failed);
        log.at(7, step("lost", Some("unheard of"), Done));
        assert_eq!(of(&log)[2], is("", 1, true));
    }

    #[test]
    fn a_helper_goes_on_after_the_turn_only_while_something_runs_behind_it() {
        let tasks = |ids: &[&str]| EventKind::Background {
            tasks: ids
                .iter()
                .map(|id| BackgroundTask {
                    id: (*id).into(),
                    subject: String::new(),
                    since_ms: None,
                })
                .collect(),
        };
        let mut log = Log::new();
        log.at(1, EventKind::TurnStarted);
        log.at(1, step("a", None, Running));
        log.at(2, step("a1", Some("a"), Running));
        log.at(2, tasks(&["a"]));
        log.at(3, over());
        assert!(log.0.lately.helpers[0].is_going());
        log.at(4, EventKind::TurnStarted);
        assert_eq!(log.0.lately.helpers.len(), 1);
        log.at(5, over());
        log.at(6, tasks(&[]));
        assert!(!log.0.lately.helpers[0].is_going());
        assert_eq!(log.spans(), [(Spent::Working, 1, Some(6))]);
    }

    #[test]
    fn an_older_version_leaves_it_out() {
        let summary = Log::new().0;
        let json = serde_json::to_value(&summary).unwrap();
        assert!(json.get("lately").is_none() && json.get("choices").is_none());
        assert_eq!(serde_json::from_value::<Summary>(json).unwrap(), summary);
    }
}
