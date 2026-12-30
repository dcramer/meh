use crate::outbox::Row;
use meh_link::api::ThreadNews;
use meh_proto::{
    event::{EventKind, Live, SETUP_STEP, TurnEnd},
    id::{MessageId, ThreadId},
};
use std::time::Instant;
use tracing::{Span, field::Empty, info_span};

pub struct SendTrace {
    span: Span,
    waiting: Option<Span>,
    began: Instant,
    what: &'static str,
    thread: ThreadId,
    message: Option<MessageId>,
    is_over: bool,
    is_queued: bool,
}

#[derive(Debug, PartialEq)]
enum Sign {
    Arrived { queued: bool },
    Answered,
    Ended(Option<&'static str>),
}

impl SendTrace {
    pub fn message(thread: ThreadId, message: MessageId) -> Self {
        Self::start("send message", thread, Some(message))
    }

    pub fn thread(thread: ThreadId) -> Self {
        Self::start("start thread", thread, None)
    }

    fn start(what: &'static str, thread: ThreadId, message: Option<MessageId>) -> Self {
        let span = info_span!(
            "ask",
            sentry.op = "ui.action",
            sentry.name = what,
            otel.status_code = Empty,
            "error.type" = Empty,
            meh.queued = Empty,
        );
        Self {
            span,
            waiting: None,
            began: Instant::now(),
            what,
            thread,
            message,
            is_over: false,
            is_queued: false,
        }
    }

    pub fn is_in(&self, thread: ThreadId) -> bool {
        self.thread == thread
    }

    pub fn waits_as(&self, row: &Row) -> bool {
        let is_its = self.message.map_or(row.starts, |own| own == row.id);
        is_its && !row.busy
    }

    pub fn within<T>(&self, work: impl FnOnce() -> T) -> T {
        self.span.in_scope(work)
    }

    pub fn failed(mut self, why: &str) {
        self.end(Some(why));
    }

    pub fn hears(mut self, news: &ThreadNews) -> Option<Self> {
        let signs: Vec<_> = match news {
            ThreadNews::Event { event, .. } => self.sign(&event.kind).into_iter().collect(),
            ThreadNews::Turns { page } => {
                let events = page.turns.iter().flat_map(|turn| &turn.events);
                events.filter_map(|event| self.sign(&event.kind)).collect()
            }
            ThreadNews::Live {
                live: Live::Text { .. },
            } => vec![Sign::Answered],
            _ => return Some(self),
        };
        signs.into_iter().for_each(|sign| self.take(&sign));
        (!self.is_over).then_some(self)
    }

    fn sign(&self, kind: &EventKind) -> Option<Sign> {
        match kind {
            EventKind::UserMessage {
                id,
                device: Some(_),
                queued,
                ..
            } if self.message.is_none_or(|own| own == *id) => {
                Some(Sign::Arrived { queued: *queued })
            }
            EventKind::Step(step) if step.id == SETUP_STEP => None,
            EventKind::AgentMessage { .. }
            | EventKind::Replied { .. }
            | EventKind::Plan { .. }
            | EventKind::Step(_)
            | EventKind::Shown { .. }
            | EventKind::ScreenUsed { .. }
            | EventKind::Asked { .. } => Some(Sign::Answered),
            EventKind::TurnFinished { end, .. } => Some(Sign::Ended(match end {
                TurnEnd::Finished => None,
                TurnEnd::Interrupted => Some("cancelled"),
                TurnEnd::Failed { .. } => Some("agent_failed"),
            })),
            EventKind::Paused { .. } => Some(Sign::Ended(Some("paused"))),
            EventKind::SignInNeeded { .. } => Some(Sign::Ended(Some("signed_out"))),
            _ => None,
        }
    }

    fn take(&mut self, sign: &Sign) {
        let has_arrived = self.waiting.is_some();
        match sign {
            _ if self.is_over => {}
            Sign::Arrived { queued } => {
                self.span.record("meh.queued", queued);
                self.is_queued = *queued;
                if *queued {
                    return self.end(None);
                }
                self.waiting = Some(self.within(|| {
                    info_span!(
                        "wait",
                        sentry.op = "ui.action.step",
                        sentry.name = "wait for the agent",
                    )
                }));
            }
            Sign::Answered if has_arrived => {
                self.within(|| {
                    let about = [("meh.asked", self.what)];
                    let took = self.began.elapsed();
                    meh_telemetry::timed("meh.ui.first_answer.duration", took, &about);
                });
                self.end(None);
            }
            Sign::Ended(why) if has_arrived => self.end(*why),
            Sign::Answered | Sign::Ended(_) => {}
        }
    }

    fn end(&mut self, error: Option<&str>) {
        self.is_over = true;
        self.waiting = None;
        if let Some(error) = error {
            meh_telemetry::failed(&self.span, error);
        }
        meh_telemetry::event(self.what)
            .took(self.began.elapsed())
            .in_thread(self.thread)
            .with("meh.queued", self.is_queued)
            .with("error.type", error)
            .tell();
    }
}

impl Drop for SendTrace {
    fn drop(&mut self) {
        if !self.is_over {
            self.end(Some(meh_telemetry::LEFT));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        content::Block,
        event::{Event, Step, StepKind, StepStatus, Usage},
        id::DeviceId,
    };
    use meh_telemetry::testing::{Recorded, happenings, spans};

    fn said(id: MessageId, queued: bool) -> EventKind {
        EventKind::UserMessage {
            id,
            content: vec![],
            device: Some(DeviceId::made_at(1)),
            queued,
            from: None,
            artifact: None,
            reply_to: None,
        }
    }

    fn step(id: &str) -> EventKind {
        EventKind::Step(Step {
            id: id.to_owned(),
            kind: StepKind::Run,
            tool: None,
            brief: None,
            about: None,
            subject: String::new(),
            status: StepStatus::Running,
            files: vec![],
            result: vec![],
            helper: None,
            mcp: None,
        })
    }

    fn answer() -> EventKind {
        EventKind::AgentMessage {
            id: MessageId::made_at(9),
            content: vec![Block::text("Hello")],
        }
    }

    fn after(own: MessageId, kinds: Vec<EventKind>) -> (Vec<Recorded>, bool) {
        let mut is_waiting = true;
        let spans = spans(false, || {
            let mut asking = Some(SendTrace::message(ThreadId::made_at(1), own));
            for (seq, kind) in (1..).zip(kinds) {
                let event = Event {
                    seq,
                    at_ms: seq,
                    kind,
                };
                let news = ThreadNews::Event { event };
                asking = asking.and_then(|asking| asking.hears(&news));
            }
            is_waiting = asking.is_some();
        });
        (spans, is_waiting)
    }

    fn outcome(spans: &[Recorded]) -> Option<&str> {
        spans[0].data.get("error.type")?.as_str()
    }

    #[test]
    fn it_lasts_until_the_agent_shows_the_first_thing() {
        let own = MessageId::made_at(2);
        let others = said(MessageId::made_at(3), true);
        let before = vec![answer(), others, said(own, false), step(SETUP_STEP)];
        assert!(after(own, before.clone()).1, "it still waits");
        for first in [answer(), step("call-1")] {
            let (spans, is_waiting) = after(own, [before.clone(), vec![first]].concat());
            assert!(!is_waiting);
            let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
            assert_eq!(names, ["send message", "wait for the agent"]);
            assert_eq!(outcome(&spans), None);
        }
    }

    #[test]
    fn one_that_waits_its_turn_is_over_once_it_is_in_line() {
        let own = MessageId::made_at(2);
        let (spans, is_waiting) = after(own, vec![said(own, true)]);
        assert!(!is_waiting);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].data["meh.queued"], true);
    }

    #[test]
    fn sending_it_is_told_once() {
        let thread = ThreadId::made_at(1);
        let own = MessageId::made_at(2);
        let told = happenings(|| {
            let event = Event {
                seq: 1,
                at_ms: 1,
                kind: said(own, true),
            };
            let asking = SendTrace::message(thread, own);
            assert!(asking.hears(&ThreadNews::Event { event }).is_none());
            SendTrace::thread(thread).failed("refused");
        });
        let [sent, started] = &told[..] else {
            panic!("{told:#?}");
        };
        assert_eq!(sent["event.name"], "send message");
        assert_eq!(sent["meh.thread"], thread.to_string());
        assert_eq!(sent["meh.queued"], true);
        assert_eq!(started["event.name"], "start thread");
        assert_eq!(started["error.type"], "refused");
    }

    #[test]
    fn it_is_over_when_its_own_message_isnt_going_any_more() {
        let (own, thread) = (MessageId::made_at(2), ThreadId::made_at(1));
        let row = |id, busy, starts| Row {
            id,
            at_ms: 1,
            queued: false,
            starts,
            goes_back: starts,
            busy,
            waits_for: None,
            handed_to: None,
            is_only_here: false,
            not_sent: None,
            held: false,
            from: None,
            artifact: None,
            reply_to: None,
            version: 0,
        };
        let asking = SendTrace::message(thread, own);
        assert!(asking.waits_as(&row(own, false, false)));
        assert!(!asking.waits_as(&row(own, true, false)));
        assert!(!asking.waits_as(&row(MessageId::made_at(3), false, false)));
        let starting = SendTrace::thread(thread);
        assert!(starting.waits_as(&row(own, false, true)));
        assert!(!starting.waits_as(&row(own, false, false)));
    }

    #[test]
    fn it_says_why_no_answer_came() {
        let failed = EventKind::turn_finished(
            TurnEnd::Failed {
                error: "secret".to_owned(),
            },
            Usage::default(),
        );
        let own = MessageId::made_at(2);
        let (spans, _) = after(own, vec![said(own, false), failed]);
        assert_eq!(outcome(&spans), Some("agent_failed"));
        let (spans, _) = after(own, vec![said(own, false)]);
        assert_eq!(outcome(&spans), Some("left"), "somebody went elsewhere");
    }
}
