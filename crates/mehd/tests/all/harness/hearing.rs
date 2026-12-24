use super::{
    bench::{Bench, processes_of},
    network::{SLOWLY, without_the_internet},
};
use crate::runner_updates::pid_is_alive;
use meh_proto::{
    content::Block,
    event::{EventKind, StepStatus},
    id::{DeviceId, ThreadId},
    profile::Harness,
};
use meh_testing::{pretend_it_takes, soon_or_say, until};
use mehd::{
    adapter::{Catalog, agents::Agents},
    worker::{Update, Worker},
};
use rusqlite::Connection;
use serde_json::json;
use std::{
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    runtime::{Handle, Runtime},
    sync::broadcast::Receiver,
    task::JoinSet,
};

const THE_MESSAGE: &str = "Is it dry?";
const LAST: &str = "And now?";
const BEGINS_WITH: [&str; 2] = ["Use Bash {", "Use exec_command {"];
const MEHD_ENDS_WITHIN: Duration = Duration::from_secs(20);
const MAY_REPEAT: &str = "You may already have";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    After(u64),
    ItRuns,
    ItAskedTheModel,
    ItAnswers,
    ItsHeard,
    ItsDone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    NewSession,
    NewTurn,
    AfterCompacting,
    MidTurn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    TheAgent,
    MehdToo,
}

#[track_caller]
fn soon<T>(what: impl Future<Output = T>, case: &str) -> impl Future<Output = T> {
    soon_or_say(what, move || case.to_owned())
}

async fn hears(updates: &mut Receiver<Update>, mut is_it: impl FnMut(&EventKind) -> bool) {
    loop {
        if let Update::Event { event, .. } = updates.recv().await.unwrap()
            && is_it(&event.kind)
        {
            return;
        }
    }
}

fn is_over(kind: &EventKind) -> bool {
    matches!(kind, EventKind::TurnFinished { .. })
}

fn kill(thread: ThreadId) {
    for pid in processes_of(thread) {
        let _ = Command::new("kill").args(["-KILL", &pid]).output().unwrap();
    }
}

struct Case<'a> {
    name: &'a str,
    bench: &'a Bench,
    worker: &'a Worker,
    thread: ThreadId,
}

impl Case<'_> {
    async fn comes_to_the_model(&self, said: &str) {
        let look = async || {
            let came = self.bench.last_conversation_with(said).is_some();
            let log = || self.worker.after(self.thread, 0, 1000).unwrap();
            let so_far = || format!("{}, {said:?}: {:#?}", self.name, log());
            if came { Ok(()) } else { Err(so_far()) }
        };
        until(look, Result::is_ok).await.unwrap();
    }

    async fn is_heard_once(&self, place: Place, when: When) {
        let Self {
            name,
            bench,
            worker,
            thread,
        } = *self;
        soon(settles(worker, thread), name).await;
        let person = Some(DeviceId::made_at(1));
        let last = worker.send(thread, vec![Block::text(LAST)], person).await;
        last.unwrap_or_else(|error| panic!("{name}: {error}"));
        self.comes_to_the_model(LAST).await;
        soon(settles(worker, thread), name).await;
        let all = bench.last_conversation_with(LAST).unwrap();
        let log = worker.after(thread, 0, 1000).unwrap();
        let times = all.matches(THE_MESSAGE).count();
        let warnings = all.matches(MAY_REPEAT).count();
        let may_be_in_its_gap = bench.harness == Harness::Codex
            && match (place, when) {
                (Place::MidTurn, _) => !matches!(when, When::ItsHeard | When::ItsDone),
                _ => matches!(when, When::After(_) | When::ItRuns),
            };
        assert!(times > 0, "{name}: {all}\n{log:#?}");
        assert!(times <= 1 + warnings, "{name}: {all}\n{log:#?}");
        let has_what_began_it =
            place != Place::MidTurn || BEGINS_WITH.iter().any(|it| all.contains(it));
        assert!(has_what_began_it, "{name}: {all}\n{log:#?}");
        assert!(
            warnings == 0 || may_be_in_its_gap,
            "{name}: {all}\n{log:#?}"
        );
        worker.delete(thread).await.unwrap();
    }

    async fn comes_to(&self, when: When, updates: &mut Receiver<Update>) {
        match when {
            When::After(ms) => pretend_it_takes(Duration::from_millis(ms)).await,
            When::ItRuns => {
                until(async || processes_of(self.thread), |all| !all.is_empty()).await;
            }
            When::ItAskedTheModel => self.comes_to_the_model(THE_MESSAGE).await,
            When::ItAnswers => {
                let answers = |kind: &EventKind| matches!(kind, EventKind::AgentMessage { .. });
                soon(hears(updates, answers), self.name).await;
            }
            When::ItsHeard => {
                let is_heard = |kind: &EventKind| matches!(kind, EventKind::Delivered { .. });
                soon(hears(updates, is_heard), self.name).await;
            }
            When::ItsDone => soon(hears(updates, is_over), self.name).await,
        }
    }
}

async fn settles(worker: &Worker, thread: ThreadId) {
    let look = async || worker.summary(thread).unwrap();
    until(look, |now| !now.goes_on_by_itself()).await;
}

async fn says_it(case: &str, bench: &Bench, worker: &Worker, place: Place, when: When) -> ThreadId {
    let mut updates = worker.updates();
    let said = format!("{THE_MESSAGE} {SLOWLY}.");
    let thread = match place {
        Place::NewSession => bench.thread(worker, &said).await,
        Place::NewTurn | Place::AfterCompacting => {
            let thread = bench.thread(worker, "The shed is red.").await;
            soon(hears(&mut updates, is_over), case).await;
            if place == Place::AfterCompacting {
                bench.say(worker, thread, "/compact").await;
                let compacts = |kind: &EventKind| *kind == EventKind::Compacted;
                soon(hears(&mut updates, compacts), case).await;
                soon(settles(worker, thread), case).await;
            }
            bench.say(worker, thread, &said).await;
            thread
        }
        Place::MidTurn => {
            let sleep = match bench.harness {
                Harness::ClaudeCode => format!("Use Bash {}", json!({"command": "sleep 2"})),
                _ => format!("Use exec_command {}", json!({"cmd": "sleep 2"})),
            };
            let thread = bench.thread(worker, &sleep).await;
            let runs = |kind: &EventKind| matches!(kind, EventKind::Step(step) if step.status == StepStatus::Running);
            soon(hears(&mut updates, runs), case).await;
            bench.say(worker, thread, &said).await;
            thread
        }
    };
    let of = Case {
        name: case,
        bench,
        worker,
        thread,
    };
    of.comes_to(when, &mut updates).await;
    thread
}

async fn looks_at_the_account(agents: &Agents, bench: &Bench) {
    if bench.harness == Harness::Codex {
        let looked = agents.inspect(bench.harness, &bench.sign_in).await;
        looked.unwrap();
    }
}

fn is_heard_once(here: &Handle, harness: Harness, place: Place, when: When, ends: Ends) {
    let case = format!("{harness:?}, {place:?}, {when:?}, {ends:?}");
    let bench = here.block_on(Bench::pretend(harness, false));
    let mut mehd = Runtime::new().unwrap();
    let (mut agents, mut worker) = mehd.block_on(async { bench.start() });
    mehd.block_on(looks_at_the_account(&agents, &bench));
    let thread = mehd.block_on(says_it(&case, &bench, &worker, place, when));
    if ends == Ends::MehdToo {
        let nothing_more_is_saved = Connection::open(bench.site.path("threads.db")).unwrap();
        nothing_more_is_saved
            .busy_timeout(MEHD_ENDS_WITHIN)
            .unwrap();
        nothing_more_is_saved
            .execute_batch("BEGIN IMMEDIATE")
            .unwrap();
        kill(thread);
        mehd.shutdown_timeout(MEHD_ENDS_WITHIN);
        drop((worker, agents));
        drop(nothing_more_is_saved);
        mehd = Runtime::new().unwrap();
        (agents, worker) = mehd.block_on(async { bench.start() });
    } else {
        kill(thread);
    }
    let of = Case {
        name: &case,
        bench: &bench,
        worker: &worker,
        thread,
    };
    mehd.block_on(of.is_heard_once(place, when));
    drop((worker, agents));
}

async fn is_heard_once_wherever_it_ends(harness: Harness, place: Place, ends: Ends) {
    let points: &[When] = match place {
        Place::NewSession => &[
            When::After(0),
            When::ItRuns,
            When::ItAskedTheModel,
            When::ItAnswers,
            When::ItsDone,
        ],
        Place::NewTurn | Place::AfterCompacting => &[
            When::After(0),
            When::After(4),
            When::After(20),
            When::After(60),
            When::ItAskedTheModel,
            When::ItAnswers,
            When::ItsDone,
        ],
        Place::MidTurn => &[
            When::After(0),
            When::After(20),
            When::After(500),
            When::ItsHeard,
            When::ItAskedTheModel,
            When::ItAnswers,
            When::ItsDone,
        ],
    };
    let mut all = JoinSet::new();
    for when in points {
        let here = Handle::current();
        all.spawn_blocking(move || is_heard_once(&here, harness, place, *when, ends));
    }
    let mut each = vec![];
    while let Some(heard) = all.join_next().await {
        each.push(heard);
    }
    for heard in each {
        heard.unwrap();
    }
}

macro_rules! heard_once {
    ($($name:ident: $harness:ident, $place:ident, $ends:ident;)*) => {$(
        #[test]
        #[ignore = "needs scripts/agents-for-tests.sh"]
        fn $name() {
            without_the_internet(is_heard_once_wherever_it_ends(
                Harness::$harness,
                Place::$place,
                Ends::$ends,
            ));
        }
    )*};
}

heard_once! {
    claude_hears_its_first_message_once_wherever_it_ends: ClaudeCode, NewSession, TheAgent;
    claude_hears_its_first_message_once_wherever_mehd_ends: ClaudeCode, NewSession, MehdToo;
    claude_hears_a_message_once_wherever_it_ends: ClaudeCode, NewTurn, TheAgent;
    claude_hears_a_message_once_wherever_mehd_ends: ClaudeCode, NewTurn, MehdToo;
    claude_hears_a_message_once_after_compacting: ClaudeCode, AfterCompacting, TheAgent;
    claude_hears_a_message_once_mid_turn_wherever_it_ends: ClaudeCode, MidTurn, TheAgent;
    claude_hears_a_message_once_mid_turn_wherever_mehd_ends: ClaudeCode, MidTurn, MehdToo;
    codex_hears_its_first_message_once_wherever_it_ends: Codex, NewSession, TheAgent;
    codex_hears_its_first_message_once_wherever_mehd_ends: Codex, NewSession, MehdToo;
    codex_hears_a_message_once_wherever_it_ends: Codex, NewTurn, TheAgent;
    codex_hears_a_message_once_wherever_mehd_ends: Codex, NewTurn, MehdToo;
    codex_hears_a_message_once_mid_turn_wherever_it_ends: Codex, MidTurn, TheAgent;
    codex_hears_a_message_once_mid_turn_wherever_mehd_ends: Codex, MidTurn, MehdToo;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runner_that_mehd_never_heard_of_ends_with_its_test() {
    let bench = Bench::pretend(Harness::ClaudeCode, false).await;
    let mut runner = Command::new(env!("CARGO_BIN_EXE_mehd"));
    runner.args(["runner", "--detach", "--id", "lost", "--home"]);
    runner.arg(bench.site.path("")).arg("--program");
    runner.stderr(Stdio::null());
    let started = runner.arg(env!("CARGO_BIN_EXE_mehd")).output().unwrap();
    let pid = String::from_utf8_lossy(&started.stdout).trim().to_owned();
    let pid = pid.parse().unwrap();
    let is_listed = async || bench.site.path("run/r-lost.pid").exists();
    until(is_listed, |is_there| *is_there).await;
    assert!(pid_is_alive(pid));
    drop(bench);
    until(async || pid_is_alive(pid), |is_alive| !is_alive).await;
}

fn is_answered_in_order(worker: &Worker, thread: ThreadId, case: &str) {
    let log = worker.after(thread, 0, 1000).unwrap();
    let last = |is_it: fn(&EventKind) -> bool| log.iter().rposition(|event| is_it(&event.kind));
    let read = last(|kind| matches!(kind, EventKind::Delivered { .. }));
    let answered = last(|kind| matches!(kind, EventKind::AgentMessage { .. }));
    assert!(read.is_some() && read < answered, "{case}: {log:#?}");
}

pub async fn a_message_sent_mid_turn_comes_before_its_answer(harness: Harness) {
    let case = format!("{harness:?}, in order");
    let bench = Bench::pretend(harness, false).await;
    let (agents, worker) = bench.start();
    looks_at_the_account(&agents, &bench).await;
    let thread = says_it(&case, &bench, &worker, Place::MidTurn, When::ItsDone).await;
    is_answered_in_order(&worker, thread, &case);
}

async fn a_command_sent_mid_turn_comes_before_its_answer() {
    let case = "a command, in order";
    let bench = Bench::pretend(Harness::ClaudeCode, false).await;
    let (_agents, worker) = bench.start();
    let mut updates = worker.updates();
    let sleep = format!("Use Bash {}", json!({"command": "sleep 1"}));
    let thread = bench.thread(&worker, &sleep).await;
    let runs = |kind: &EventKind| matches!(kind, EventKind::Step(step) if step.status == StepStatus::Running);
    soon(hears(&mut updates, runs), case).await;
    bench.say(&worker, thread, "/cost").await;
    let is_heard = |kind: &EventKind| matches!(kind, EventKind::Delivered { .. });
    soon(hears(&mut updates, is_heard), case).await;
    soon(settles(&worker, thread), case).await;
    is_answered_in_order(&worker, thread, case);
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_reads_a_command_sent_mid_turn_before_it_answers() {
    without_the_internet(a_command_sent_mid_turn_comes_before_its_answer());
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_reads_a_message_sent_mid_turn_before_it_answers() {
    without_the_internet(a_message_sent_mid_turn_comes_before_its_answer(
        Harness::ClaudeCode,
    ));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_reads_a_message_sent_mid_turn_before_it_answers() {
    without_the_internet(a_message_sent_mid_turn_comes_before_its_answer(
        Harness::Codex,
    ));
}
