mod crashes;
mod limits;
mod news;
pub(crate) mod pull_requests;
mod starts;
mod updates;

use crate::{
    adapter::{Asks, Catalog, Command, Inspected, Known, Launch, NotStarted, Prepared, Reply},
    local_device::LocalDevice,
    now_ms,
    runner::{
        Capabilities, CloseOutcome, CloseWhen, DurableOutput, InterruptOutcome, NotSent,
        NumberedOutput, ProgramMatch, RunningScript, Runtime, Session, SessionOutput, SignInSpec,
        StartResult, StartScript, StartSession, StartedSession, Uses, fake_session, scripts,
    },
    store::Store,
    worker::{NewThread, Worker},
};
use meh_daemon_common::home::Home;
use meh_link::{
    api::{HeardPr, Report, WorkerRequest, worker_rpc},
    rpc::{RpcError, RpcErrorKind, written},
    shared::{AUTO_FIX, GITHUB, Setup, State},
};
use meh_proto::{
    cached::Cached as KnownAt,
    content::{Block, texts},
    event::{EventKind, ModelChoice, SubthreadEnd, TurnEnd, Usage},
    extension::InstalledExtension,
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId, WaitId},
    pr::PrDetail,
    profile::Harness,
    thread::Summary,
};
use meh_testing::soon_or_say;
use meh_thread::has_to_be_looked_for;
use rusqlite::Connection;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinSet};

const DATABASE: &str = "threads.db";
const MAY_REPEAT: &str = "(You may already have heard this.";
const LOCAL_DEVICE: usize = 0;
const REMOTE_DEVICE: usize = 1;

#[derive(Clone, Debug)]
struct DeliveredMessage {
    who: ThreadId,
    handover: String,
    text: String,
}

#[derive(Default)]
struct FakeRuntimeState {
    delivered: Vec<DeliveredMessage>,
    outputs: HashMap<ThreadId, mpsc::UnboundedSender<SessionOutput>>,
    next_seq: HashMap<ThreadId, u64>,
    is_led: bool,
    open_turns: BTreeMap<ThreadId, String>,
    cant_start: bool,
}

#[derive(Clone, Default)]
pub(crate) struct FakeAgentRuntime(Arc<Mutex<FakeRuntimeState>>);

struct FakeSession {
    thread: ThreadId,
    title: String,
    runtime: FakeAgentRuntime,
}

fn turn_ends(end: TurnEnd) -> EventKind {
    EventKind::turn_finished(end, Usage::default())
}

impl FakeAgentRuntime {
    pub(crate) fn led() -> Self {
        let runtime = Self::default();
        runtime.is_led(true);
        runtime
    }

    fn durable(&self, thread: ThreadId, output: DurableOutput) {
        let mut state = self.0.lock().unwrap();
        let next = state.next_seq.entry(thread).or_default();
        *next += 1;
        let seq = *next;
        let _ = state.outputs[&thread].send(SessionOutput::Durable(NumberedOutput {
            form: false,
            counted: None,
            seq,
            output,
        }));
    }

    fn say(&self, thread: ThreadId, kind: EventKind) {
        if matches!(kind, EventKind::TurnFinished { .. }) {
            self.0.lock().unwrap().open_turns.remove(&thread);
        }
        self.durable(thread, DurableOutput::Event(kind));
    }

    fn end(&self, thread: ThreadId) {
        let mut state = self.0.lock().unwrap();
        state.open_turns.remove(&thread);
        let Some(outputs) = state.outputs.remove(&thread) else {
            return;
        };
        let next = state.next_seq.entry(thread).or_default();
        *next += 1;
        let seq = *next;
        let _ = outputs.send(SessionOutput::Durable(NumberedOutput {
            form: false,
            counted: None,
            seq,
            output: DurableOutput::Ended { error: None },
        }));
    }

    fn names(&self, thread: ThreadId, handover: &str) {
        self.durable(
            thread,
            DurableOutput::Heard {
                handover: handover.to_owned(),
                is_saved: true,
            },
        );
    }

    pub(crate) fn finish(&self, thread: ThreadId, title: &str) {
        let said = EventKind::AgentMessage {
            id: MessageId::made_at(now_ms()),
            content: vec![Block::text(format!("result of {title}"))],
        };
        self.say(thread, said);
        self.say(thread, turn_ends(TurnEnd::Finished));
    }

    fn hears(&self, who: ThreadId, handover: &str, content: &[Block]) {
        let text = texts(content).collect::<Vec<_>>().join("\n");
        self.0.lock().unwrap().delivered.push(DeliveredMessage {
            who,
            handover: handover.to_owned(),
            text,
        });
    }

    fn delivered_count(&self) -> usize {
        self.0.lock().unwrap().delivered.len()
    }

    fn is_led(&self, is_led: bool) {
        self.0.lock().unwrap().is_led = is_led;
    }

    fn finishes_every_turn(&self) {
        let open_turns = {
            let mut state = self.0.lock().unwrap();
            state.is_led = false;
            std::mem::take(&mut state.open_turns)
        };
        for (thread, title) in open_turns {
            self.finish(thread, &title);
        }
    }

    fn cant_start(&self, cant_start: bool) {
        self.0.lock().unwrap().cant_start = cant_start;
    }

    pub(crate) fn delivered_to(&self, thread: ThreadId) -> Vec<String> {
        let state = self.0.lock().unwrap();
        let its = state
            .delivered
            .iter()
            .filter(|delivered| delivered.who == thread);
        its.map(|delivered| delivered.text.clone()).collect()
    }
}

impl Session for FakeSession {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.runtime.hears(self.thread, handover, content);
        self.runtime.say(self.thread, EventKind::TurnStarted);
        self.runtime.names(self.thread, handover);
        let is_led = {
            let mut state = self.runtime.0.lock().unwrap();
            if state.is_led {
                state.open_turns.insert(self.thread, self.title.clone());
            }
            state.is_led
        };
        if !is_led {
            self.runtime.finish(self.thread, &self.title);
        }
        Box::pin(async { Ok(()) })
    }
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        self.runtime.hears(self.thread, handover, content);
        self.runtime.names(self.thread, handover);
        Box::pin(async { Ok(()) })
    }
    fn interrupt(&self, _: bool) -> Reply<'_, InterruptOutcome> {
        self.runtime
            .say(self.thread, turn_ends(TurnEnd::Interrupted));
        Box::pin(async { Ok(InterruptOutcome::Interrupted) })
    }
    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome> {
        let outcome = match when {
            CloseWhen::Idle => CloseOutcome::Busy,
            CloseWhen::Always => {
                self.runtime.end(self.thread);
                CloseOutcome::Closed
            }
        };
        Box::pin(async move { Ok(outcome) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        let tasks = vec![];
        self.runtime
            .say(self.thread, EventKind::Background { tasks });
        Box::pin(async { Ok(()) })
    }
    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(()) })
    }
}

impl Catalog for FakeAgentRuntime {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        fake_session::ready(launch.pretend(Harness::IN_MEH[0]))
    }
    fn ask<'a>(&'a self, asks: &'a Asks) -> Reply<'a, Known> {
        let delivered = self.0.lock().unwrap().delivered.clone();
        let mut handovers = asks.handovers.clone();
        handovers.retain(|handover| delivered.iter().any(|it| it.handover == *handover));
        let would_show_the_rest = true;
        Box::pin(async move {
            Ok(Known::Has {
                handovers,
                would_show_the_rest,
            })
        })
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        Some(Harness::IN_MEH[0])
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async { Ok((None, vec![])) })
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Runtime for FakeAgentRuntime {
    fn start_session(&self, spec: StartSession) -> Reply<'_, StartResult> {
        if self.0.lock().unwrap().cant_start {
            return Box::pin(async { Ok(StartResult::Failed("It can't start".to_owned())) });
        }
        let (say, outputs) = mpsc::unbounded_channel();
        let thread = spec.thread;
        {
            let mut state = self.0.lock().unwrap();
            state.outputs.insert(thread, say);
            state.next_seq.insert(thread, 0);
        }
        let title = spec.title.unwrap_or_default();
        let id = format!("session of {title}");
        let runtime = self.clone();
        let session = FakeSession {
            thread,
            title,
            runtime,
        };
        let capabilities = Capabilities {
            steer: true,
            steers_at_once: false,
            names_threads: false,
            says_when_blocked: false,
        };
        Box::pin(async move {
            Ok(StartResult::Started(StartedSession {
                run_id: format!("{:032x}", rand::random::<u128>()),
                runner_id: "crowd".to_owned(),
                session: Box::new(session),
                id,
                capabilities,
                outputs,
            }))
        })
    }
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move { Ok(scripts::start_script(spec)) })
    }
    fn stop_processes<'a>(
        &'a self,
        threads: &'a [ThreadId],
        program_match: Option<ProgramMatch>,
    ) -> Reply<'a, ()> {
        Box::pin(async move {
            if scripts::stop_processes(threads, program_match).await {
                Ok(())
            } else {
                Err("some of this thread's processes are still running".to_owned())
            }
        })
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }
    fn open_harnesses(&self) -> BTreeSet<Harness> {
        let has_one = !self.0.lock().unwrap().outputs.is_empty();
        has_one.then_some(Harness::IN_MEH[0]).into_iter().collect()
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async { Ok(Uses::default()) })
    }
}

#[derive(Clone, Default)]
struct FakeGitHub(Arc<Mutex<(Vec<PrDetail>, u64)>>);

impl FakeGitHub {
    fn has(pr: PrDetail) -> Self {
        Self(Arc::new(Mutex::new((vec![pr], 0))))
    }

    fn change(&self, pr: &PrDetail) {
        let mut there = self.0.lock().unwrap();
        there.0.retain(|its| its.number != pr.number);
        there.0.push(pr.clone());
    }

    fn now(&self) -> Vec<PrDetail> {
        self.0.lock().unwrap().0.clone()
    }

    fn looks(&self) -> u64 {
        self.0.lock().unwrap().1
    }

    fn look(&self) -> Option<KnownAt<PrDetail>> {
        let newest = self.now().last()?.number;
        self.look_at(newest)
    }

    fn look_at(&self, number: u64) -> Option<KnownAt<PrDetail>> {
        let mut there = self.0.lock().unwrap();
        there.1 += LOOKS_EVERY_MS;
        let is = there.0.iter().find(|pr| pr.number == number)?.clone();
        Some(KnownAt {
            is,
            as_of_ms: there.1,
            trouble: None,
        })
    }

    fn told(&self, number: u64, looked_for: BTreeMap<ThreadId, Vec<WaitId>>) -> Option<HeardPr> {
        let pr = Box::new(self.look_at(number)?);
        Some(HeardPr { pr, looked_for })
    }
}

const LOOKS_EVERY_MS: u64 = 4 * 60_000;

fn fixes_pull_requests(before: State) -> State {
    let kept = InstalledExtension::without_files(&meh_bundle::package(GITHUB));
    let options = [AUTO_FIX.to_owned()].into();
    State {
        extensions: [(GITHUB.to_owned(), kept)].into(),
        options_on: [(GITHUB.parse().unwrap(), options)].into(),
        ..before
    }
}

fn has_settled(local_device: &LocalDevice, thread: ThreadId) -> bool {
    let its = local_device
        .worker()
        .pull_requests(thread)
        .unwrap_or_default();
    its.iter().all(|its| !its.fixing.is_unsettled())
}

async fn be_its_gateway(local_device: LocalDevice, github: FakeGitHub) {
    let all = github.now();
    if all.is_empty() {
        return;
    }
    let (_session, mut reports) = local_device.open(None).await;
    let all = all.iter().map(|pr| github.told(pr.number, BTreeMap::new()));
    let all: Vec<_> = all.flatten().collect();
    local_device.take_prs(&all).await.unwrap();
    let mut looks_for = BTreeMap::new();
    while let Some(report) = reports.recv().await {
        let reported: Vec<_> = match &report {
            Report::Hello { threads, .. } => {
                let threads = threads.iter();
                threads.map(|(id, (_, its))| (*id, its.clone())).collect()
            }
            Report::Thread {
                thread, summary, ..
            } => vec![(*thread, (**summary).clone())],
            _ => vec![],
        };
        for (thread, then) in reported {
            let looks = |summary: &Summary| -> Vec<_> {
                let its = summary.pull_requests();
                let its = its.map(|pr| (pr.number, has_to_be_looked_for(summary, pr), pr.status));
                its.collect()
            };
            let then = looks(&then);
            let is_new = looks_for.insert(thread, then.clone()) != Some(then);
            if !is_new && has_settled(&local_device, thread) {
                continue;
            }
            let Ok(now) = local_device.worker().summary(thread) else {
                continue;
            };
            let told = looks(&now).into_iter().filter_map(|(number, waits, _)| {
                github.told(number, BTreeMap::from([(thread, waits?)]))
            });
            let told: Vec<_> = told.collect();
            if !told.is_empty() {
                local_device.take_prs(&told).await.unwrap();
            }
        }
        let Report::Ask { ask, what } = report else {
            continue;
        };
        let answer = match what {
            WorkerRequest::Pr(its) => {
                written::<worker_rpc::Pr>(github.look_at(its.pr.number()).unwrap())
            }
            _ => Err(RpcError::new(RpcErrorKind::Unreachable, "not in this test")),
        };
        local_device.resolve_query(ask, Some(answer));
    }
}

type News = (SubthreadEnd, bool, String);

struct Checkpoint {
    folder: PathBuf,
    delivered_so_far: usize,
}

struct Simulation {
    dir: PathBuf,
    folder: PathBuf,
    setup: Setup,
    project: ProjectId,
    runtime: FakeAgentRuntime,
    github: FakeGitHub,
    fixes_itself: bool,
    devices: Vec<LocalDevice>,
    checkpoints: Arc<Mutex<Vec<Checkpoint>>>,
    running: JoinSet<()>,
    _whole: Option<meh_testing::TestDir>,
}

fn copy_databases(from: &[PathBuf], to: &Path) {
    for (device, database) in from.iter().enumerate() {
        let to = to.join(device.to_string());
        std::fs::create_dir_all(&to).unwrap();
        let log = database.with_extension("db-wal");
        let _ = std::fs::copy(&log, to.join(log.file_name().unwrap()));
        std::fs::copy(database, to.join(DATABASE)).unwrap();
    }
}

async fn carry_letters(from: LocalDevice, to: Vec<LocalDevice>) {
    loop {
        for (letter, _) in from.worker().letters().unwrap().next {
            let has_it = |to: &&LocalDevice| to.worker().summary(letter.finished.parent).is_ok();
            if let Some(to) = to.iter().find(has_it) {
                let sent = to.worker().put_news(letter.finished.clone(), None);
                sent.unwrap();
            }
            from.worker().letter_arrived(&letter).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

impl Simulation {
    fn new(devices: usize) -> Self {
        let mut simulation = Self::not_started(devices);
        simulation.start(true);
        simulation
    }

    fn not_started(devices: usize) -> Self {
        let whole = meh_testing::TestDir::that_stays_if_it_fails();
        whole.repository("repo");
        let dir = whole.to_path_buf();
        let folder = dir.join("live");
        for device in 0..devices {
            std::fs::create_dir_all(folder.join(device.to_string())).unwrap();
        }
        Self {
            _whole: Some(whole),
            dir,
            folder,
            setup: Setup::default(),
            project: ProjectId::made_at(1),
            runtime: FakeAgentRuntime::led(),
            github: FakeGitHub::default(),
            fixes_itself: true,
            devices: vec![],
            checkpoints: Arc::default(),
            running: JoinSet::new(),
        }
    }

    fn after(&self, checkpoint: &Checkpoint) -> Self {
        let runtime = FakeAgentRuntime::default();
        let so_far =
            self.runtime.0.lock().unwrap().delivered[..checkpoint.delivered_so_far].to_vec();
        runtime.0.lock().unwrap().delivered = so_far;
        let mut simulation = Self {
            _whole: None,
            dir: checkpoint.folder.clone(),
            folder: checkpoint.folder.clone(),
            setup: Setup::default(),
            project: self.project,
            runtime,
            github: self.github.clone(),
            fixes_itself: self.fixes_itself,
            devices: vec![],
            checkpoints: Arc::default(),
            running: JoinSet::new(),
        };
        simulation.start(false);
        simulation
    }

    fn start(&mut self, is_copied: bool) {
        let count = std::fs::read_dir(&self.folder).unwrap().count();
        let homes = (0..count).map(|at| self.folder.join(at.to_string()));
        let homes: Vec<_> = homes.collect();
        let databases: Vec<_> = homes.iter().map(|home| home.join(DATABASE)).collect();
        for (at, home) in homes.into_iter().enumerate() {
            let mut store = Store::open(&databases[at]).unwrap();
            if is_copied {
                let (checkpoints, runtime) = (self.checkpoints.clone(), self.runtime.clone());
                let (databases, dir) = (databases.clone(), self.dir.join("stops"));
                store.after_each_commit(move || {
                    let mut checkpoints = checkpoints.lock().unwrap();
                    let folder = dir.join(checkpoints.len().to_string());
                    let delivered_so_far = runtime.delivered_count();
                    copy_databases(&databases, &folder);
                    checkpoints.push(Checkpoint {
                        folder,
                        delivered_so_far,
                    });
                });
            }
            let runtime = Arc::new(self.runtime.clone());
            let worker = Worker::start(store, runtime.clone(), runtime.clone()).unwrap();
            let own = DeviceId::made_at(at as u64 + 1);
            let local_device = LocalDevice::new(
                own,
                Home(home),
                self.dir.join("user"),
                worker,
                runtime.clone(),
                runtime,
            )
            .unwrap();
            self.running
                .spawn(local_device.clone().bring_facts_to_threads());
            self.devices.push(local_device);
        }
        for local_device in &self.devices {
            let from = local_device.clone();
            self.running
                .spawn(carry_letters(from, self.devices.clone()));
            if self.fixes_itself && !self.github.now().is_empty() {
                local_device.set_state(fixes_pull_requests(local_device.state()));
            }
            self.running
                .spawn(be_its_gateway(local_device.clone(), self.github.clone()));
        }
    }

    async fn restart(&mut self) {
        self.running.shutdown().await;
        self.devices.clear();
        self.start(false);
    }

    async fn thread(&self, on: usize, title: &str, parent: Option<ThreadId>) -> ThreadId {
        let thread = self.create(on, title, parent).await;
        self.until_delivered(thread, 1).await;
        thread
    }

    async fn create(&self, on: usize, title: &str, parent: Option<ThreadId>) -> ThreadId {
        let new = NewThread {
            sandbox: None,
            message: None,
            is_chat: false,
            opens: None,
            id: ThreadId::made_at(now_ms()),
            title: Some(title.to_owned()),
            setup: self.setup.clone(),
            target: self.project.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: self.dir.join("repo"),
            root: self.dir.join("trees"),
            from: "main".into(),
            parent,
            sender: None,
            artifact: None,
            content: vec![Block::text(format!("do {title}"))],
            notes: Default::default(),
            not_fetched: None,
            device: Some(DeviceId::made_at(1)),
            automation: None,
        };
        self.devices[on].worker().create(new).await.unwrap()
    }

    async fn tell(&self, on: usize, thread: ThreadId, text: &str) {
        let times = self.runtime.delivered_to(thread).len();
        let (content, person) = (vec![Block::text(text)], Some(DeviceId::made_at(1)));
        let worker = self.devices[on].worker();
        worker.send(thread, content, person).await.unwrap();
        self.until_delivered(thread, times + 1).await;
    }

    async fn until_delivered(&self, thread: ThreadId, times: usize) {
        let what = format!("{thread} should have heard {times} messages");
        self.until(&what, || self.runtime.delivered_to(thread).len() >= times)
            .await;
    }

    async fn until_over(&self, on: usize, thread: ThreadId) {
        let worker = self.devices[on].worker();
        let is_over = || !worker.summary(thread).unwrap().goes_on_by_itself();
        self.until("a thread should be over", is_over).await;
    }

    async fn until(&self, what: &str, is_so: impl Fn() -> bool) {
        let wait = async {
            while !is_so() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let state = || {
            let delivered = self.runtime.0.lock().unwrap().delivered.clone();
            (what.to_owned(), &self.dir, delivered)
        };
        soon_or_say(wait, state).await;
    }

    async fn ends(&self, on: usize, thread: ThreadId, title: &str) {
        let before = self.turns_over(on, thread);
        self.runtime.finish(thread, title);
        let is_over = || self.turns_over(on, thread) > before;
        self.until("a turn should end", is_over).await;
    }

    fn turns_over(&self, on: usize, thread: ThreadId) -> usize {
        let log = self.devices[on].worker().after(thread, 0, 1000).unwrap();
        let ends = |kind: &EventKind| matches!(kind, EventKind::TurnFinished { .. });
        log.iter().filter(|event| ends(&event.kind)).count()
    }

    async fn until_idle(&self, on: usize, thread: ThreadId) {
        let worker = self.devices[on].worker();
        let is_idle = || !worker.summary(thread).unwrap().now().is_in_a_turn();
        self.until("a turn should end", is_idle).await;
    }

    fn news(&self, parent: ThreadId) -> Vec<News> {
        let log = self.devices[LOCAL_DEVICE]
            .worker()
            .after(parent, 0, 1000)
            .unwrap();
        let news = log.into_iter().filter_map(|event| match event.kind {
            EventKind::SubthreadFinished {
                summary,
                end,
                waits_for_you,
                ..
            } => Some((end, waits_for_you, summary)),
            _ => None,
        });
        news.collect()
    }

    async fn settles(&self) {
        let is_settled = || self.devices.iter().all(is_settled);
        self.until("it should settle", is_settled).await;
    }

    async fn finds_everything_told(&self, parent: ThreadId) {
        self.settles().await;
        if self.devices[LOCAL_DEVICE].worker().summary(parent).is_err() {
            return;
        }
        self.tell(LOCAL_DEVICE, parent, "anything else?").await;
        self.settles().await;
        for local_device in &self.devices {
            for (thread, (_, summary)) in local_device.worker().all().unwrap() {
                if summary.parent == Some(parent) {
                    self.was_told_once(parent, local_device, thread, &summary.title);
                }
            }
        }
        let rows = rows(&self.devices[LOCAL_DEVICE], parent);
        let order: Vec<_> = rows.iter().filter_map(|row| row.heard_as).collect();
        assert!(order.is_sorted(), "{}: {rows:?}", self.dir.display());
        let is_open = |row: &Row| matches!(row.state.as_str(), "waiting" | "handed");
        assert!(
            !rows.iter().any(is_open),
            "{}: {rows:?}",
            self.dir.display()
        );
        let delivered = self.runtime.delivered_to(parent);
        for row in rows.iter().filter(|row| row.id.starts_with("wait:")) {
            let ends = delivered
                .iter()
                .filter(|text| text.contains("You were waiting for"));
            assert!(
                ends.count() <= 1,
                "{}: {row:?}\n{delivered:#?}",
                self.dir.display()
            );
        }
    }

    fn was_told_once(
        &self,
        parent: ThreadId,
        local_device: &LocalDevice,
        child: ThreadId,
        title: &str,
    ) {
        let place = self.dir.display();
        let log = local_device.worker().after(child, 0, 1000).unwrap();
        let lines = |wanted: fn(&EventKind) -> bool| {
            let its = log.iter().filter(move |event| wanted(&event.kind));
            its.map(|event| event.seq).collect::<Vec<_>>()
        };
        let starts = lines(|kind| *kind == EventKind::TurnStarted);
        let ends = lines(|kind| matches!(kind, EventKind::TurnFinished { .. }));
        let news = rows(&self.devices[LOCAL_DEVICE], parent);
        let prefix = format!("over:{child}:");
        let told: Vec<u64> = news
            .iter()
            .filter_map(|row| row.id.strip_prefix(&prefix)?.parse().ok())
            .collect();
        if let Some(last) = ends.last() {
            let is_told = told.last().is_some_and(|told| told >= last);
            assert!(
                is_told,
                "{place}: \"{title}\" ended, and {told:?}\n{log:#?}"
            );
        }
        for two in told.windows(2) {
            let went_on = starts.iter().any(|at| (two[0]..two[1]).contains(at));
            assert!(went_on, "{place}: \"{title}\" was told twice, {told:?}");
        }
        let parents = self.devices[LOCAL_DEVICE]
            .worker()
            .after(parent, 0, 1000)
            .unwrap();
        let shown = parents.iter().filter(|event| {
            matches!(&event.kind, EventKind::SubthreadFinished { thread, .. } if *thread == child)
        });
        assert_eq!(shown.count(), told.len(), "{place}: \"{title}\"");
        let delivered = self.runtime.delivered_to(parent);
        let name = format!("\"{title}\"");
        let mentions = delivered.iter().filter(|text| text.contains(&name)).count();
        let news = format!("subthread \"{title}\"");
        let times: usize = delivered
            .iter()
            .map(|text| text.matches(&news).count())
            .sum();
        assert!(
            times <= told.len(),
            "{place}: \"{title}\" is in it twice\n{delivered:#?}"
        );
        assert_eq!(
            mentions,
            told.len(),
            "{place}: \"{title}\" ended {} times\n{delivered:#?}",
            told.len()
        );
        let is_doubtful = delivered.iter().any(|text| text.contains(MAY_REPEAT));
        assert!(
            !is_doubtful,
            "{place}: its session could say\n{delivered:#?}"
        );
    }

    async fn survives_every_checkpoint(mut self, parent: ThreadId) {
        self.finds_everything_told(parent).await;
        self.running.shutdown().await;
        self.devices.clear();
        let checkpoints = std::mem::take(&mut *self.checkpoints.lock().unwrap());
        assert!(checkpoints.len() > 20, "only {} commits", checkpoints.len());
        for checkpoint in &checkpoints {
            let simulation = self.after(checkpoint);
            simulation.finds_everything_told(parent).await;
        }
    }
}

#[derive(Debug)]
struct Row {
    id: String,
    state: String,
    heard_as: Option<i64>,
}

fn database(local_device: &LocalDevice) -> Connection {
    Connection::open(local_device.home().0.join(DATABASE)).unwrap()
}

fn rows(local_device: &LocalDevice, thread: ThreadId) -> Vec<Row> {
    let db = database(local_device);
    let mut query = db
        .prepare(
            "SELECT id, state, heard_as FROM inbox
             WHERE thread = ?1 AND id NOT GLOB 'message:*' ORDER BY place",
        )
        .unwrap();
    let rows = query.query_map([thread.to_string()], |row| {
        Ok(Row {
            id: row.get(0)?,
            state: row.get(1)?,
            heard_as: row.get(2)?,
        })
    });
    rows.unwrap().collect::<Result<_, _>>().unwrap()
}

fn is_settled(local_device: &LocalDevice) -> bool {
    let all = local_device.worker().all().unwrap();
    let goes_on = all
        .values()
        .any(|(_, summary)| summary.goes_on_by_itself() || summary.now().is_in_a_turn());
    let open = "SELECT (SELECT count(*) FROM outbox)
             + (SELECT count(*) FROM threads WHERE owes_news)
             + (SELECT count(*) FROM inbox WHERE state = 'handed')
             + (SELECT count(*) FROM inbox WHERE state = 'waiting' AND event IS NULL)";
    let open: i64 = database(local_device)
        .query_row(open, [], |row| row.get(0))
        .unwrap();
    !goes_on && open == 0
}
