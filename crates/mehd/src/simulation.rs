mod crashes;
mod limits;
mod news;
pub(crate) mod pull_requests;
mod starts;
mod updates;

use crate::{
    adapter::{Asks, Catalog, Command, Inspected, Known, Launch, NotStarted, Prepared, Reply},
    home::Home,
    now_ms,
    outpost::Outpost,
    runner::{
        Capabilities, CloseOutcome, CloseWhen, DurableOutput, InterruptOutcome, NotSent,
        NumberedOutput, ProgramMatch, RunningScript, Runtime, Session, SessionOutput, SignInSpec,
        StartResult, StartScript, StartSession, StartedSession, Uses, pretend, scripts,
    },
    store::Store,
    worker::{NewThread, Worker},
};
use meh_link::{
    answer::{Failure, FailureKind, written},
    api::{Ask, HeardPr, Report, ask},
    shared::{AUTO_FIX, GITHUB, Setup, State},
};
use meh_proto::{
    content::{Block, texts},
    event::{EventKind, ModelChoice, SubthreadEnd, TurnEnd, Usage},
    extension::Kept,
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId, WaitId},
    known::Known as KnownAt,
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
    heard: Vec<DeliveredMessage>,
    outputs: HashMap<ThreadId, mpsc::UnboundedSender<SessionOutput>>,
    next_seq: HashMap<ThreadId, u64>,
    is_led: bool,
    cant_start: bool,
}

#[derive(Clone, Default)]
struct FakeAgentRuntime(Arc<Mutex<FakeRuntimeState>>);

struct FakeSession {
    thread: ThreadId,
    title: String,
    crowd: FakeAgentRuntime,
}

fn turn_ends(end: TurnEnd) -> EventKind {
    EventKind::turn_finished(end, Usage::default())
}

impl FakeAgentRuntime {
    fn led() -> Self {
        let crowd = Self::default();
        crowd.is_led(true);
        crowd
    }

    fn durable(&self, thread: ThreadId, output: DurableOutput) {
        let mut room = self.0.lock().unwrap();
        let next = room.next_seq.entry(thread).or_default();
        *next += 1;
        let seq = *next;
        let _ = room.outputs[&thread].send(SessionOutput::Durable(NumberedOutput { seq, output }));
    }

    fn say(&self, thread: ThreadId, kind: EventKind) {
        self.durable(thread, DurableOutput::Event(kind));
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

    fn finish(&self, thread: ThreadId, title: &str) {
        let said = EventKind::AgentMessage {
            id: MessageId::made_at(now_ms()),
            content: vec![Block::text(format!("result of {title}"))],
        };
        self.say(thread, said);
        self.say(thread, turn_ends(TurnEnd::Finished));
    }

    fn hears(&self, who: ThreadId, handover: &str, content: &[Block]) {
        let text = texts(content).collect::<Vec<_>>().join("\n");
        self.0.lock().unwrap().heard.push(DeliveredMessage {
            who,
            handover: handover.to_owned(),
            text,
        });
    }

    fn times_heard(&self) -> usize {
        self.0.lock().unwrap().heard.len()
    }

    fn is_led(&self, is_led: bool) {
        self.0.lock().unwrap().is_led = is_led;
    }

    fn cant_start(&self, cant_start: bool) {
        self.0.lock().unwrap().cant_start = cant_start;
    }

    fn heard_by(&self, thread: ThreadId) -> Vec<String> {
        let room = self.0.lock().unwrap();
        let its = room.heard.iter().filter(|heard| heard.who == thread);
        its.map(|heard| heard.text.clone()).collect()
    }
}

impl Session for FakeSession {
    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        _: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        self.crowd.hears(self.thread, handover, content);
        self.crowd.say(self.thread, EventKind::TurnStarted);
        self.crowd.names(self.thread, handover);
        if !self.crowd.0.lock().unwrap().is_led {
            self.crowd.finish(self.thread, &self.title);
        }
        Box::pin(async { Ok(()) })
    }
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        self.crowd.hears(self.thread, handover, content);
        self.crowd.names(self.thread, handover);
        Box::pin(async { Ok(()) })
    }
    fn interrupt(&self, _: bool) -> Reply<'_, InterruptOutcome> {
        self.crowd.say(self.thread, turn_ends(TurnEnd::Interrupted));
        Box::pin(async { Ok(InterruptOutcome::Interrupted) })
    }
    fn close(&self, when: CloseWhen) -> Reply<'_, CloseOutcome> {
        let outcome = match when {
            CloseWhen::Idle | CloseWhen::MakeWay => CloseOutcome::Busy,
            CloseWhen::Always => CloseOutcome::Closed,
        };
        Box::pin(async move { Ok(outcome) })
    }
    fn end(&self, _: bool, _: bool, _: bool, _: Option<ProgramMatch>) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn stop_task<'a>(&'a self, _: &'a str) -> Reply<'a, ()> {
        let tasks = vec![];
        self.crowd.say(self.thread, EventKind::Background { tasks });
        Box::pin(async { Ok(()) })
    }
    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(()) })
    }
}

impl Catalog for FakeAgentRuntime {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        pretend::ready(launch.pretend(Harness::IN_MEH[0]))
    }
    fn ask<'a>(&'a self, asks: &'a Asks) -> Reply<'a, Known> {
        let heard = self.0.lock().unwrap().heard.clone();
        let mut handovers = asks.handovers.clone();
        handovers.retain(|handover| heard.iter().any(|it| it.handover == *handover));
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
    fn start_session(&self, spec: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        if self.0.lock().unwrap().cant_start {
            return Box::pin(async { Ok(StartResult::Failed("It can't start".to_owned())) });
        }
        let (say, outputs) = mpsc::unbounded_channel();
        let thread = spec.thread;
        {
            let mut room = self.0.lock().unwrap();
            room.outputs.insert(thread, say);
            room.next_seq.insert(thread, 0);
        }
        let title = spec.title.unwrap_or_default();
        let id = format!("session of {title}");
        let crowd = self.clone();
        let member = FakeSession {
            thread,
            title,
            crowd,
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
                session: Box::new(member),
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
            scripts::stop_processes(threads, program_match).await;
            Ok(())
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
    let kept = Kept::without_files(&meh_bundle::package(GITHUB));
    let options = [AUTO_FIX.to_owned()].into();
    State {
        extensions: [(GITHUB.to_owned(), kept)].into(),
        options_on: [(GITHUB.parse().unwrap(), options)].into(),
        ..before
    }
}

fn has_settled(outpost: &Outpost, thread: ThreadId) -> bool {
    let its = outpost.worker().pull_requests(thread).unwrap_or_default();
    its.iter().all(|its| !its.fixing.is_unsettled())
}

async fn be_its_gateway(outpost: Outpost, github: FakeGitHub) {
    let all = github.now();
    if all.is_empty() {
        return;
    }
    let (_session, mut reports) = outpost.open(None).await;
    let all = all.iter().map(|pr| github.told(pr.number, BTreeMap::new()));
    let all: Vec<_> = all.flatten().collect();
    outpost.take_prs(&all).await.unwrap();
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
            if !is_new && has_settled(&outpost, thread) {
                continue;
            }
            let Ok(now) = outpost.worker().summary(thread) else {
                continue;
            };
            let told = looks(&now).into_iter().filter_map(|(number, waits, _)| {
                github.told(number, BTreeMap::from([(thread, waits?)]))
            });
            let told: Vec<_> = told.collect();
            if !told.is_empty() {
                outpost.take_prs(&told).await.unwrap();
            }
        }
        let Report::Ask { ask, what } = report else {
            continue;
        };
        let answer = match what {
            Ask::Pr(its) => written::<ask::Pr>(github.look_at(its.pr.number()).unwrap()),
            _ => Err(Failure::new(FailureKind::Unreachable, "not in this test")),
        };
        outpost.answered(ask, Some(answer));
    }
}

type News = (SubthreadEnd, bool, String);

struct Checkpoint {
    folder: PathBuf,
    heard_so_far: usize,
}

struct Simulation {
    dir: PathBuf,
    folder: PathBuf,
    setup: Setup,
    project: ProjectId,
    crowd: FakeAgentRuntime,
    github: FakeGitHub,
    fixes_itself: bool,
    devices: Vec<Outpost>,
    stops: Arc<Mutex<Vec<Checkpoint>>>,
    running: JoinSet<()>,
    _whole: Option<meh_testing::Folder>,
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

async fn carry_letters(from: Outpost, to: Vec<Outpost>) {
    loop {
        for (letter, _) in from.worker().letters().unwrap().next {
            let has_it = |to: &&Outpost| to.worker().summary(letter.to).is_ok();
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
        let mut world = Self::not_started(devices);
        world.start(&world.folder.clone(), true);
        world
    }

    fn not_started(devices: usize) -> Self {
        let whole = meh_testing::Folder::that_stays_if_it_fails();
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
            crowd: FakeAgentRuntime::led(),
            github: FakeGitHub::default(),
            fixes_itself: true,
            devices: vec![],
            stops: Arc::default(),
            running: JoinSet::new(),
        }
    }

    fn after(&self, stop: &Checkpoint) -> Self {
        let crowd = FakeAgentRuntime::default();
        let so_far = self.crowd.0.lock().unwrap().heard[..stop.heard_so_far].to_vec();
        crowd.0.lock().unwrap().heard = so_far;
        let mut world = Self {
            _whole: None,
            dir: stop.folder.clone(),
            folder: stop.folder.clone(),
            setup: Setup::default(),
            project: self.project,
            crowd,
            github: self.github.clone(),
            fixes_itself: self.fixes_itself,
            devices: vec![],
            stops: Arc::default(),
            running: JoinSet::new(),
        };
        world.start(&stop.folder, false);
        world
    }

    fn start(&mut self, folder: &Path, is_copied: bool) {
        let count = std::fs::read_dir(folder).unwrap().count();
        let homes: Vec<_> = (0..count).map(|at| folder.join(at.to_string())).collect();
        let databases: Vec<_> = homes.iter().map(|home| home.join(DATABASE)).collect();
        for (at, home) in homes.into_iter().enumerate() {
            let mut store = Store::open(&databases[at]).unwrap();
            if is_copied {
                let (stops, crowd) = (self.stops.clone(), self.crowd.clone());
                let (databases, dir) = (databases.clone(), self.dir.join("stops"));
                store.after_each_commit(move || {
                    let mut stops = stops.lock().unwrap();
                    let folder = dir.join(stops.len().to_string());
                    let heard_so_far = crowd.times_heard();
                    copy_databases(&databases, &folder);
                    stops.push(Checkpoint {
                        folder,
                        heard_so_far,
                    });
                });
            }
            let crowd = Arc::new(self.crowd.clone());
            let worker = Worker::start(store, crowd.clone(), crowd.clone()).unwrap();
            let own = DeviceId::made_at(at as u64 + 1);
            let outpost = Outpost::new(
                own,
                Home(home),
                self.dir.join("user"),
                worker,
                crowd.clone(),
                crowd,
            )
            .unwrap();
            self.running.spawn(outpost.clone().bring_facts_to_threads());
            self.devices.push(outpost);
        }
        for outpost in &self.devices {
            let from = outpost.clone();
            self.running
                .spawn(carry_letters(from, self.devices.clone()));
            if self.fixes_itself && !self.github.now().is_empty() {
                outpost.set_state(fixes_pull_requests(outpost.state()));
            }
            self.running
                .spawn(be_its_gateway(outpost.clone(), self.github.clone()));
        }
    }

    async fn restart(&mut self) {
        self.running.shutdown().await;
        self.devices.clear();
        self.start(&self.folder.clone(), false);
    }

    async fn thread(&self, on: usize, title: &str, parent: Option<ThreadId>) -> ThreadId {
        let thread = self.create(on, title, parent).await;
        self.until_heard(thread, 1).await;
        thread
    }

    async fn create(&self, on: usize, title: &str, parent: Option<ThreadId>) -> ThreadId {
        let new = NewThread {
            sandbox: None,
            message: None,
            is_chat: false,
            is_folder: false,
            id: ThreadId::made_at(now_ms()),
            title: Some(title.to_owned()),
            setup: self.setup.clone(),
            project: self.project,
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
            content: vec![Block::text(format!("do {title}"))],
            notes: Default::default(),
            device: Some(DeviceId::made_at(1)),
        };
        self.devices[on].worker().create(new).await.unwrap()
    }

    async fn tell(&self, on: usize, thread: ThreadId, text: &str) {
        let times = self.crowd.heard_by(thread).len();
        let (content, person) = (vec![Block::text(text)], Some(DeviceId::made_at(1)));
        let worker = self.devices[on].worker();
        worker.send(thread, content, person).await.unwrap();
        self.until_heard(thread, times + 1).await;
    }

    async fn until_heard(&self, thread: ThreadId, times: usize) {
        let what = format!("{thread} should have heard {times} messages");
        self.until(&what, || self.crowd.heard_by(thread).len() >= times)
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
            let heard = self.crowd.0.lock().unwrap().heard.clone();
            (what.to_owned(), &self.dir, heard)
        };
        soon_or_say(wait, state).await;
    }

    async fn ends(&self, on: usize, thread: ThreadId, title: &str) {
        let before = self.turns_over(on, thread);
        self.crowd.finish(thread, title);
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
        for outpost in &self.devices {
            for (thread, (_, summary)) in outpost.worker().all().unwrap() {
                if summary.parent == Some(parent) {
                    self.was_told_once(parent, outpost, thread, &summary.title);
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
        let heard = self.crowd.heard_by(parent);
        for row in rows.iter().filter(|row| row.id.starts_with("wait:")) {
            let ends = heard
                .iter()
                .filter(|text| text.contains("You were waiting for"));
            assert!(
                ends.count() <= 1,
                "{}: {row:?}\n{heard:#?}",
                self.dir.display()
            );
        }
    }

    fn was_told_once(&self, parent: ThreadId, outpost: &Outpost, child: ThreadId, title: &str) {
        let place = self.dir.display();
        let log = outpost.worker().after(child, 0, 1000).unwrap();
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
        let heard = self.crowd.heard_by(parent);
        let name = format!("\"{title}\"");
        let mentions = heard.iter().filter(|text| text.contains(&name)).count();
        let news = format!("subthread \"{title}\"");
        let times: usize = heard.iter().map(|text| text.matches(&news).count()).sum();
        assert!(
            times <= told.len(),
            "{place}: \"{title}\" is in it twice\n{heard:#?}"
        );
        assert_eq!(
            mentions,
            told.len(),
            "{place}: \"{title}\" ended {} times\n{heard:#?}",
            told.len()
        );
        let is_doubtful = heard.iter().any(|text| text.contains(MAY_REPEAT));
        assert!(!is_doubtful, "{place}: its session could say\n{heard:#?}");
    }

    async fn survives_every_stop(mut self, parent: ThreadId) {
        self.finds_everything_told(parent).await;
        self.running.shutdown().await;
        self.devices.clear();
        let stops = std::mem::take(&mut *self.stops.lock().unwrap());
        assert!(stops.len() > 20, "only {} commits", stops.len());
        for stop in &stops {
            let world = self.after(stop);
            world.finds_everything_told(parent).await;
        }
    }
}

#[derive(Debug)]
struct Row {
    id: String,
    state: String,
    heard_as: Option<i64>,
}

fn database(outpost: &Outpost) -> Connection {
    Connection::open(outpost.home().0.join(DATABASE)).unwrap()
}

fn rows(outpost: &Outpost, thread: ThreadId) -> Vec<Row> {
    let db = database(outpost);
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

fn is_settled(outpost: &Outpost) -> bool {
    let all = outpost.worker().all().unwrap();
    let goes_on = all
        .values()
        .any(|(_, summary)| summary.goes_on_by_itself() || summary.now().is_in_a_turn());
    let open = "SELECT (SELECT count(*) FROM outbox)
             + (SELECT count(*) FROM threads WHERE owes_news)
             + (SELECT count(*) FROM inbox WHERE state = 'handed')
             + (SELECT count(*) FROM inbox WHERE state = 'waiting' AND event IS NULL)";
    let open: i64 = database(outpost)
        .query_row(open, [], |row| row.get(0))
        .unwrap();
    !goes_on && open == 0
}
