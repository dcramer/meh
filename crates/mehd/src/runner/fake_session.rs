use super::{
    Capabilities, CloseOutcome, CloseWhen, DurableOutput, InterruptOutcome, NotSent,
    NumberedOutput, ProgramMatch, Session, SessionOutput, StartResult, StartSession,
    StartedSession,
};
use crate::adapter::{Launch, NotStarted, Prepared, Reply};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice},
    id::QuestionId,
    profile::Harness,
};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::mpsc;

impl Launch {
    pub fn pretend(self, harness: Harness) -> StartSession {
        StartSession {
            profile: Some(self.profile),
            title: self.title,
            resume: self.resume,
            counted: self.counted,
            has_no_plans: self.has_no_plans,
            choice: self.choice,
            port: self.port,
            ..StartSession::pretend(self.thread, harness, self.folder)
        }
    }
}

pub fn ready(spec: StartSession) -> Reply<'static, Prepared, NotStarted> {
    let spec = Box::new(spec);
    Box::pin(async {
        Ok(Prepared::Ready {
            spec,
            program_match: None,
            hold: None,
        })
    })
}

#[derive(Clone)]
pub struct Says {
    tells: mpsc::UnboundedSender<SessionOutput>,
    last: Arc<AtomicU64>,
}

impl Says {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<SessionOutput>) {
        let (tells, outputs) = mpsc::unbounded_channel();
        let last = Arc::default();
        (Self { tells, last }, outputs)
    }

    pub fn event(&self, kind: EventKind) {
        self.durable(DurableOutput::Event(kind));
    }

    pub fn heard(&self, handover: &str) {
        self.durable(DurableOutput::Heard {
            handover: handover.to_owned(),
            is_saved: true,
        });
    }

    fn durable(&self, output: DurableOutput) {
        let seq = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let numbered = NumberedOutput {
            form: false,
            counted: None,
            seq,
            output,
        };
        let _ = self.tells.send(SessionOutput::Durable(numbered));
    }
}

struct Hears<F> {
    says: Says,
    hears: F,
}

pub fn started(
    (says, outputs): (Says, mpsc::UnboundedReceiver<SessionOutput>),
    hears: impl Fn(&Says, &str, &[Block]) + Send + Sync + 'static,
) -> StartResult {
    static RUNS: AtomicU64 = AtomicU64::new(0);
    let run = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    StartResult::Started(StartedSession {
        run_id: format!("run-{run}"),
        runner_id: "runner-1".into(),
        session: Box::new(Hears { says, hears }),
        id: "session".into(),
        capabilities: Capabilities::default(),
        outputs,
    })
}

impl<F: Fn(&Says, &str, &[Block]) + Send + Sync> Session for Hears<F> {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        (self.hears)(&self.says, handover, content);
        Box::pin(async { Ok(()) })
    }
    fn steer<'a>(&'a self, _: &'a str, _: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Err(NotSent::Refused("no".into())) })
    }
    fn interrupt(&self, _: bool) -> Reply<'_, InterruptOutcome> {
        Box::pin(async { Ok(InterruptOutcome::Interrupted) })
    }
    fn close(&self, _: CloseWhen) -> Reply<'_, CloseOutcome> {
        Box::pin(async { Ok(CloseOutcome::Closed) })
    }
    fn end(&self, _: bool, _: bool, _: bool, _: Option<ProgramMatch>) -> Reply<'_, CloseOutcome> {
        Box::pin(async { Ok(CloseOutcome::Closed) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(()) })
    }
}
