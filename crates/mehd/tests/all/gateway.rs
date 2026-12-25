use crate::{
    asks::{self, Asks, change, checks_out, finds_accounts, sets_key, turns_auto_fix_on},
    kept::{files_with, keeps},
};
use meh_daemon_common::{
    config::{Config, Role},
    home::Home,
    internet::Internet,
};
use meh_gateway::{App, Apps, Elsewhere, Gateway, github::Places, updates};
use meh_link::{
    api::{
        AgentVersion, Drew, ErrorCode, FoundAccount, HeardPr, Hidden, InTurn, Index, Input, Moved,
        News, Open, Said, StartThread, SuggestionAct, Takes, ThreadCommand, ThreadNews, Why,
        WorkerCommand, WorkerInfo, connectors,
        connectors::{TryConnector, WayIn},
        devices::{FollowNews, GetIndex, UseCloneFolder},
        members::{MakeCode, NewCode, ReplaceDevice, TypeCode},
        profiles::{
            AddProfile, AgentSignInIs, EndAgentSignIn, FinishChatGptSignIn, ProfileSource,
            SignInToAgent, StartChatGptSignIn,
        },
        settings::{Change, Grouped, Named},
        sign_ins::SignInTo,
        threads::*,
        todos::What,
        tools::GetConnectorTools,
    },
    client::{self, Client, ClientError, Paired, Stream},
    keys::DeviceKey,
    listen,
    pairing::{Bytes, DeviceKind, Introduction},
    release::{VERSION, name_and_commit},
    rpc::RpcErrorKind,
    servers::CONNECTORS,
    shared::{Archiving, LegacyScope, McpServer, ProjectScope, State, Where},
    system_load::{Capacity, SystemLoad},
};
use meh_proto::{
    cached::Cached,
    content::Block,
    event::{
        Archived, Awaited, Checks, Event, EventKind, ModelChoice, PrState, PrStatus, Sender, Step,
        StepKind, StepStatus, Suggestion, SuggestionEnd, TurnEnd, Usage, Wait,
    },
    extension::Works,
    id::{ConnectorId, DeviceId, MessageId, ProfileId, ProjectId, SuggestionId, ThreadId, WaitId},
    pr::{Check, CheckState, MergeMethod, Mergeable, Merging, PrDetail, Review, Verdict},
    profile::{Account, Harness, Model},
    step_summary::{StepSummary, TestCounts},
    thread::{Mark, Summary},
};
use meh_testing::soon;
use mehd::{
    adapter::{Catalog, Inspected, Launch, NotStarted, Prepared, Reply, Work},
    cli_error::{CliError, ExitCode},
    gateway_server, install, link,
    local_device::{LocalDevice, ServerTarget},
    runner::{
        Cloud, LocalServerSpec, ProgramMatch, Refusal, RunningScript, Runtime, SignInSpec,
        StartResult, StartScript, StartSession, StartedLocalServer, TerminalSpec, Used, Uses,
        pretend::{self, Says},
        scripts,
        services::{LocalServices, ServiceCallbacks},
    },
    store::Store,
    tools::Tools,
    worker::Worker,
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeMap,
    os::unix::process::CommandExt as _,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinHandle,
};

mod access;
mod adding;
mod ages;
mod builds;
mod chats;
mod commanding;
mod devices;
mod everything;
mod extensions;
mod files;
mod github;
mod guarded;
mod icons;
mod letting_in;
mod load;
mod models;
mod new_projects;
mod news;
mod notifications;
mod once;
mod pacing;
mod receipts;
mod repos;
mod requests;
mod restarting;
mod search;
mod secrets;
mod sentry;
mod serving;
mod settling;
mod signing_out;
mod skills;
mod tabs;
mod things;
mod threads;
mod trying;
mod usage;
mod work;

const EACH_TURN_USES: u64 = 7;
const USED_UP: &str = "use up what's left until a moment ago";

const PRINTED: &str = "Exit code 101\ntest result: FAILED. 40 passed; 2 failed";

fn ran(command: &str) -> EventKind {
    EventKind::Step(Step {
        id: "1".into(),
        kind: StepKind::Run,
        subject: command.into(),
        status: StepStatus::Failed,
        files: vec![],
        result: vec![Block::text(PRINTED)],
        helper: None,
        tool: None,
        brief: None,
        about: None,
        mcp: None,
    })
}

fn answers(says: &Says, handover: &str, content: &[Block]) {
    let runs = content.iter().find_map(|block| match block {
        Block::Text { text } => text.strip_prefix("run "),
        _ => None,
    });
    let ran = runs.map(ran);
    let end = if content == [Block::text(USED_UP)] {
        EventKind::Paused {
            window: "five hours".into(),
            until_ms: 1,
            auto_resume: true,
            tries_again: false,
            cut_off: None,
        }
    } else {
        EventKind::turn_finished(
            TurnEnd::Finished,
            Usage {
                output: EACH_TURN_USES,
                ..Usage::default()
            },
        )
    };
    let said = EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content: content.to_vec(),
    };
    says.event(EventKind::TurnStarted);
    says.heard(handover);
    if content == [Block::text("wait for connector form")] {
        return;
    }
    let all = [ran, Some(said), Some(end)];
    all.into_iter().flatten().for_each(|kind| says.event(kind));
}

fn echo() -> Reply<'static, StartResult> {
    Box::pin(async { Ok(pretend::started(Says::new(), answers)) })
}

struct TestServices {
    _dir: meh_testing::TestDir,
    services: Arc<LocalServices>,
    tx: broadcast::Sender<(String, u64, Bytes)>,
    works_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<(String, Works)>>>,
    used_rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Used>>>,
}

#[derive(Default)]
struct Echoes {
    way: Mutex<Option<&'static str>>,
    name: Mutex<Option<&'static str>>,
    asked_for_names: Mutex<Vec<String>>,
    agents: Mutex<Option<install::Agents>>,
    sign_in: Mutex<Option<&'static str>>,
    services: OnceLock<TestServices>,
}

impl Echoes {
    fn services(&self) -> &TestServices {
        self.services.get_or_init(|| {
            let dir = meh_testing::TestDir::new();
            let (tx, _) = broadcast::channel(1024);
            let (works_tx, works_rx) = mpsc::unbounded_channel();
            let (used_tx, used_rx) = mpsc::unbounded_channel();
            let out_tx = tx.clone();
            let services = LocalServices::new(
                dir.join("run"),
                String::new(),
                ServiceCallbacks {
                    on_works: Some(Arc::new(move |extension, works| {
                        let _ = works_tx.send((extension, works));
                    })),
                    on_used: Some(Arc::new(move |used| {
                        let _ = used_tx.send(used);
                    })),
                    on_terminal_output: Some(Arc::new(move |id, at, bytes| {
                        let _ = out_tx.send((id, at, bytes));
                    })),
                    ..ServiceCallbacks::default()
                },
            );
            TestServices {
                _dir: dir,
                services,
                tx,
                works_rx: Arc::new(tokio::sync::Mutex::new(works_rx)),
                used_rx: Arc::new(tokio::sync::Mutex::new(used_rx)),
            }
        })
    }
}

impl Catalog for Echoes {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        pretend::ready(launch.pretend(Harness::Codex))
    }
    fn title<'a>(
        &'a self,
        _: (ThreadId, ProfileId),
        _: &'a str,
        asked: &'a str,
    ) -> Reply<'a, String> {
        self.asked_for_names.lock().unwrap().push(asked.to_owned());
        let name = *self.name.lock().unwrap();
        Box::pin(async move { name.map(str::to_owned).ok_or_else(|| "no".to_owned()) })
    }
    fn agents(&self) -> Option<install::Agents> {
        self.agents.lock().unwrap().clone()
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        Some(Harness::Codex)
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        let model = Model {
            id: "big-1".into(),
            name: "Big".into(),
            description: String::new(),
            efforts: vec!["low".into(), "high".into()],
            default_effort: Some("high".into()),
            is_default: true,
            is_older: false,
        };
        if sign_in.as_it_is {
            let way = *self.way.lock().unwrap();
            let way = way.filter(|_| harness == Harness::ClaudeCode);
            return Box::pin(async move { Ok((way.map(Account::on_device), vec![model])) });
        }
        if let Some(Cloud { project, location }) = sign_in.cloud.clone() {
            if project == "not-yours" {
                return Box::pin(async { Err("permission denied".to_owned()) });
            }
            let account = Account::AgentPlatform { project, location };
            return Box::pin(async { Ok((Some(account), vec![])) });
        }
        let account = (harness == Harness::Codex).then(|| Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization: None,
        });
        Box::pin(async { Ok((account, vec![model])) })
    }
    fn check_key<'a>(&'a self, _: Harness, key: &'a str) -> Reply<'a, ()> {
        let works = key.starts_with("sk-good");
        Box::pin(async move {
            works
                .then_some(())
                .ok_or_else(|| "OpenAI says that key doesn't work".to_owned())
        })
    }
    fn sign_in(
        &self,
        _: Harness,
        _: Option<&std::path::Path>,
    ) -> Result<mehd::adapter::Command, String> {
        let program = self.sign_in.lock().unwrap().unwrap_or("true");
        Ok((vec![program.to_owned()], Default::default()))
    }
}

impl Runtime for Echoes {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        echo()
    }
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move { Ok(scripts::start_script(spec)) })
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async { Ok(Uses::default()) })
    }
    fn start_local_server(&self, spec: LocalServerSpec) -> Reply<'_, StartedLocalServer, Refusal> {
        let services = self.services().services.clone();
        Box::pin(async move {
            let (era, hello) = services.start_local_server(spec).await?;
            Ok(StartedLocalServer { era, hello })
        })
    }
    fn local_server_request_with<'a>(
        &'a self,
        slot: &'a str,
        method: &'a str,
        params: Value,
        _elicitation: Option<meh_proto::id::QuestionId>,
    ) -> Reply<'a, Value, Refusal> {
        let services = self.services().services.clone();
        Box::pin(async move { services.local_server_request(slot, method, params).await })
    }
    fn local_server_list_tools<'a>(&'a self, slot: &'a str) -> Reply<'a, Vec<Value>, Refusal> {
        let services = self.services().services.clone();
        Box::pin(async move { services.local_server_list_tools(slot).await })
    }
    fn local_server_is_closed(&self, slot: &str) -> bool {
        self.services().services.local_server_is_closed(slot)
    }
    fn local_server_tools_changed(&self, slot: &str) -> bool {
        self.services().services.local_server_tools_changed(slot)
    }
    fn stop_local_server<'a>(&'a self, slot: &'a str) -> Reply<'a, ()> {
        let services = self.services().services.clone();
        Box::pin(async move {
            services.stop_local_server(slot).await;
            Ok(())
        })
    }
    fn stop_thread_servers(&self, thread: ThreadId) -> Reply<'_, ()> {
        let services = self.services().services.clone();
        Box::pin(async move {
            services.stop_thread_servers(thread).await;
            Ok(())
        })
    }
    fn see_screens(&self, thread: ThreadId, after: u64) -> Reply<'_, Open> {
        let services = self.services().services.clone();
        Box::pin(async move { Ok(services.screens.open(thread, after).await) })
    }
    fn has_screen(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.services().services.screens.has(thread, by, id)
    }
    fn follow_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        takes: Takes,
    ) -> Reply<'a, mehd::runner::ScreenStream> {
        let services = self.services().services.clone();
        Box::pin(async move {
            let (lines, sending) = services.screens.follow(thread, by, id, takes)?;
            Ok(mehd::runner::ScreenStream::from_lines(lines, sending))
        })
    }
    fn drew_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        drew: Drew,
    ) -> Reply<'a, ()> {
        let services = self.services().services.clone();
        Box::pin(async move { services.screens.drew(thread, by, id, drew) })
    }
    fn look_at_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
    ) -> Reply<'a, Option<Bytes>> {
        let services = self.services().services.clone();
        Box::pin(async move { services.screens.looks(thread, by, id).await })
    }
    fn use_screen<'a>(
        &'a self,
        thread: ThreadId,
        by: &'a str,
        id: &'a str,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Reply<'a, Option<Said>> {
        let services = self.services().services.clone();
        Box::pin(async move { services.screens.uses(thread, by, id, inputs, in_turn).await })
    }
    fn start_terminal(&self, spec: TerminalSpec) -> Reply<'_, ()> {
        let services = self.services().services.clone();
        Box::pin(async move { services.terminals.start(&spec) })
    }
    fn is_terminal_open(&self, id: &str) -> bool {
        self.services().services.terminals.is_open(id)
    }
    fn has_terminal_succeeded(&self, id: &str) -> bool {
        self.services().services.terminals.has_succeeded(id)
    }
    fn take_terminal_success(&self, id: &str) -> bool {
        self.services().services.terminals.take_success(id)
    }
    fn replay_terminal<'a>(&'a self, id: &'a str) -> Reply<'a, Option<mehd::runner::Replay>> {
        let services = self.services().services.clone();
        Box::pin(async move { Ok(services.terminals.replay(id)) })
    }
    fn write_terminal<'a>(&'a self, id: &'a str, bytes: Vec<u8>) -> Reply<'a, ()> {
        let services = self.services().services.clone();
        Box::pin(async move { services.terminals.write(id, bytes) })
    }
    fn resize_terminal(&self, id: &str, rows: u16, columns: u16) {
        self.services().services.terminals.resize(id, rows, columns);
    }
    fn close_terminal(&self, id: &str) {
        self.services().services.terminals.close(id);
    }
    fn terminal_output(&self) -> Option<broadcast::Receiver<(String, u64, Bytes)>> {
        Some(self.services().tx.subscribe())
    }
    fn screen_used(&self) -> Work<Used> {
        let rx = self.services().used_rx.clone();
        Box::pin(async move {
            match rx.lock().await.recv().await {
                Some(used) => used,
                None => std::future::pending().await,
            }
        })
    }
    fn extension_works(&self) -> Work<(String, Works)> {
        let rx = self.services().works_rx.clone();
        Box::pin(async move {
            match rx.lock().await.recv().await {
                Some(said) => said,
                None => std::future::pending().await,
            }
        })
    }
}

#[derive(Default)]
struct Stocked(Mutex<install::Agents>);

impl Catalog for Stocked {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted> {
        pretend::ready(launch.pretend(Harness::Codex))
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn agents(&self) -> Option<install::Agents> {
        Some(self.0.lock().unwrap().clone())
    }
    fn install(&self, harness: Harness) -> Reply<'_, ()> {
        self.0.lock().unwrap().installed.insert(harness);
        Box::pin(async { Ok(()) })
    }
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
        assert!(self.0.lock().unwrap().installed.contains(&harness));
        if sign_in.as_it_is {
            return Box::pin(async { Ok((None, vec![])) });
        }
        let account = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization: None,
        };
        Box::pin(async { Ok((Some(account), vec![])) })
    }
    fn sign_in(
        &self,
        _: Harness,
        _: Option<&std::path::Path>,
    ) -> Result<mehd::adapter::Command, String> {
        Err("nothing to sign in to".into())
    }
}

impl Runtime for Stocked {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        echo()
    }
    fn start_script(&self, spec: StartScript) -> Reply<'_, RunningScript> {
        Box::pin(async move { Ok(scripts::start_script(spec)) })
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async { Ok(Uses::default()) })
    }
}

#[tokio::test]
async fn a_computer_has_only_the_agents_you_use() {
    let dir = meh_testing::TestDir::new();
    let launcher = Arc::new(Stocked::default());
    let open = || {
        let store = Store::open(&dir.join("threads.db")).unwrap();
        let worker = Worker::start(store, launcher.clone(), launcher.clone()).unwrap();
        LocalDevice::new(
            DeviceId::made_at(1),
            Home(dir.to_path_buf()),
            dir.join("user"),
            worker,
            launcher.clone(),
            launcher.clone(),
        )
        .unwrap()
    };
    let local_device = open();
    local_device.use_agent(Harness::ClaudeCode, true);
    local_device.use_agent(Harness::Codex, false);
    local_device.use_agent(Harness::Antigravity, false);
    assert_eq!(local_device.used_agents(), [Harness::ClaudeCode].into());
    assert_eq!(
        local_device.info().agents.installing,
        Some(vec!["Claude Code".to_owned()])
    );
    assert!(
        local_device.look_for_accounts().await.is_empty(),
        "nothing to ask yet"
    );

    launcher.install(Harness::ClaudeCode).await.unwrap();
    local_device.show_agents();
    assert_eq!(local_device.info().agents.installed, ["Claude Code"]);
    assert_eq!(local_device.info().agents.installing, Some(vec![]));
    let found =
        |found: Vec<FoundAccount>| found.into_iter().map(|its| its.harness).collect::<Vec<_>>();
    assert_eq!(
        found(local_device.look_for_accounts().await),
        [Harness::ClaudeCode]
    );

    launcher.install(Harness::Codex).await.unwrap();
    local_device.show_agents();
    assert_eq!(local_device.info().agents.installed, ["Claude Code"]);
    assert_eq!(
        found(local_device.look_for_accounts().await),
        [Harness::ClaudeCode]
    );

    let why = "couldn't reach nodejs.org".to_owned();
    launcher
        .0
        .lock()
        .unwrap()
        .failed
        .insert(Harness::Codex, why);
    local_device.show_agents();
    assert!(local_device.info().problems.is_empty(), "it isn't wanted");
    launcher.0.lock().unwrap().installed.remove(&Harness::Codex);
    local_device.use_agent(Harness::Codex, true);
    let codex = |local_device: &LocalDevice| {
        let info = local_device.info();
        let said: Vec<_> = info.agent_failures().collect();
        assert_eq!(info.all_problems().collect::<Vec<_>>(), said);
        info.agents.failed_agents.unwrap().remove("Codex").unwrap()
    };
    assert_eq!(codex(&local_device).why, "couldn't reach nodejs.org");
    assert!(!codex(&local_device).is_outdated);
    launcher.0.lock().unwrap().outdated.insert(Harness::Codex);
    local_device.show_agents();
    assert!(codex(&local_device).is_outdated);
    local_device.set_trouble(vec!["git is missing".into()]);
    let info = local_device.info();
    assert_eq!(info.problems, ["git is missing"]);

    local_device.use_agent(Harness::Codex, false);
    drop(local_device);
    assert_eq!(open().used_agents(), [Harness::ClaudeCode].into());
}

const NOWHERE: &str = "http://127.0.0.1:1";

fn nowhere() -> Elsewhere {
    Elsewhere {
        openai: NOWHERE.to_owned(),
        github: github_at(NOWHERE),
        agents: Default::default(),
        internet: Internet::nowhere(),
        apps: Apps {
            github: App::read("meh-app its-secret"),
            ..Apps::default()
        },
    }
}

fn github_at(at: &str) -> Places {
    let at = at.to_owned();
    Places {
        site: at.clone(),
        api: at,
    }
}

struct Net {
    dir: meh_testing::TestDir,
    gateway: Gateway,
    address: String,
    echoes: Arc<Echoes>,
}

impl Net {
    async fn new() -> Self {
        Self::with_openai(NOWHERE.to_owned()).await
    }

    async fn with_openai(openai: String) -> Self {
        Self::among(Elsewhere {
            openai,
            ..nowhere()
        })
        .await
    }

    async fn with_github(github: &str) -> Self {
        Self::among(Elsewhere {
            github: github_at(github),
            ..nowhere()
        })
        .await
    }

    async fn on(internet: Internet) -> Self {
        Self::among(Elsewhere {
            internet,
            ..nowhere()
        })
        .await
    }

    async fn among(elsewhere: Elsewhere) -> Self {
        let dir = meh_testing::TestDir::new();
        std::fs::create_dir_all(dir.join("atlas")).unwrap();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open_with(&dir.join("atlas"), own, key, "atlas", elsewhere).unwrap();
        let listening =
            gateway_server::serve(gateway.clone(), None, &["127.0.0.1:0".parse().unwrap()])
                .await
                .unwrap();
        Self {
            dir,
            gateway,
            address: listening[0].to_string(),
            echoes: Arc::default(),
        }
    }

    fn works(&self) {
        tokio::spawn(self.gateway.clone().works());
    }

    fn after_a_restart(&self) -> Index {
        let (own, key) = (self.gateway.id(), self.gateway.key().clone());
        let opened = Gateway::open(&self.dir.join("atlas"), own, key, "atlas");
        opened.unwrap().index()
    }

    fn itself(&self) -> Client {
        asks::itself(&self.gateway, self.address.clone())
    }

    async fn join(&self, name: &str, kind: DeviceKind) -> Client {
        let code = self.gateway.new_code();
        self.join_with(code, name, kind).await
    }

    async fn join_with(&self, code: NewCode, name: &str, kind: DeviceKind) -> Client {
        let (paired, key) = self.pairs(code, name, kind).await;
        Client::new(paired, key).unwrap()
    }

    async fn pairs(&self, code: NewCode, name: &str, kind: DeviceKind) -> (Paired, DeviceKey) {
        let code = code.code.0.parse().unwrap();
        let key = DeviceKey::generate();
        let introduction = Introduction {
            id: DeviceId::made_at(1),
            key: key.public(),
            name: name.into(),
            kind,
        };
        let (paired, _) = client::pair(&self.address, &code, introduction)
            .await
            .unwrap();
        (paired, key)
    }

    fn local_device(&self, own: DeviceId, name: &str) -> LocalDevice {
        let (home, user) = (self.dir.join(name), self.dir.join("user"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        let store = Store::open(&home.join("threads.db")).unwrap();
        let launcher = self.echoes.clone();
        let worker = Worker::start(store, launcher.clone(), launcher.clone()).unwrap();
        LocalDevice::new(own, Home(home), user, worker, launcher.clone(), launcher).unwrap()
    }

    fn own_local_device(&self) -> LocalDevice {
        let local_device = self.local_device(self.gateway.id(), "own");
        tokio::spawn(link::stay_here(link::Here::joins(
            self.gateway.clone(),
            local_device.clone(),
        )));
        tokio::spawn(local_device.clone().follow());
        local_device
    }

    fn repository(&self) -> PathBuf {
        self.dir.repository("repo")
    }
}

#[track_caller]
fn until(
    news: &mut Stream<News>,
    index: &mut Index,
    wanted: impl Fn(&Index) -> bool,
) -> impl Future<Output = ()> {
    let next = async |index: &mut Index| news.next().await.ok().map(|news| index.apply(news));
    meh_testing::hears(index, next, wanted)
}

#[track_caller]
fn settled(worker: &Worker) -> impl Future<Output = ()> {
    let busy = || {
        let all = worker.all().unwrap().into_values();
        let all = all.filter(|(_, summary)| summary.now().is_running());
        all.collect::<Vec<_>>()
    };
    meh_testing::soon_or_say(worker.settled(), busy)
}

async fn turn(events: &mut Stream<ThreadNews>, seen: &mut Vec<u64>) -> String {
    let mut said = String::new();
    soon(async {
        loop {
            let ThreadNews::Event { event, .. } = events.next().await.unwrap() else {
                continue;
            };
            seen.push(event.seq);
            match event.kind {
                EventKind::AgentMessage { content, .. } => {
                    if let [Block::Text { text }] = content.as_slice() {
                        said = text.clone();
                    }
                }
                EventKind::TurnFinished { .. } => return,
                _ => {}
            }
        }
    })
    .await;
    said
}

const API: &str = "https://github.com/acme/api";

struct Remote {
    net: Net,
    app: Client,
    local_device: LocalDevice,
    worker: DeviceId,
    link: JoinHandle<Moved>,
    client: Client,
    project: ProjectId,
    profile: ProfileId,
}

async fn remote() -> Remote {
    remote_in(Net::new().await).await
}

async fn remote_in(net: Net) -> Remote {
    remote_of(net, None).await
}

async fn remote_of(net: Net, clones: Option<String>) -> Remote {
    let app = net.join("laptop", DeviceKind::App).await;
    let client = net.join("gpu-01", DeviceKind::Computer).await;
    let worker = client.paired().device;
    let local_device = net.local_device(worker, "gpu-01");
    let link = tokio::spawn(link::stay_linked(
        client.clone(),
        local_device.clone(),
        Default::default(),
        |_| {},
    ));

    let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
    let account = Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    };
    let name = "api".to_owned();
    let added = match clones {
        Some(remote) => Asks::Cloned {
            id: project,
            name,
            remote,
        },
        None => Asks::Project { id: project, name },
    };
    let signed_in = Asks::Profile {
        id: profile,
        harness: Harness::Codex,
        account,
    };
    change(&app, [added, signed_in]).await;
    Remote {
        net,
        app,
        local_device,
        worker,
        link,
        client,
        project,
        profile,
    }
}

impl Remote {
    async fn ready(&self) -> (Stream<News>, Index) {
        let mut news = self.app.follow(FollowNews::OURS).await.unwrap();
        let mut index = Index::default();
        let online = |index: &Index| index.workers.get(&self.worker).is_some_and(|w| w.online);
        until(&mut news, &mut index, online).await;
        finds_accounts(&self.app, self.worker).await;
        let checkout = self.net.repository();
        checks_out(&self.app, self.worker, self.project, &checkout).await;
        let set_up = |index: &Index| {
            let info = &index.workers[&self.worker];
            info.projects.has.contains(&self.project)
                && info.agents.profiles.contains(&self.profile)
        };
        until(&mut news, &mut index, set_up).await;
        (news, index)
    }

    async fn start(&self, text: &str) -> ThreadId {
        self.start_below(None, text).await
    }

    async fn start_below(&self, parent: Option<ThreadId>, text: &str) -> ThreadId {
        let start = StartThread {
            id: ThreadId::made_at(1),
            on: Where::Computer { id: self.worker },
            project: self.project,
            profile: self.profile,
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent,
            sender: None,
            title: None,
            notes: Default::default(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let id = start.id;
        for _ in ["once", "again"] {
            let started = self.app.ask(start.clone()).await.unwrap();
            assert_eq!((started.thread, started.device), (id, Some(self.worker)));
        }
        let is_listed = async || self.net.gateway.index().threads.contains_key(&id);
        meh_testing::until(is_listed, |is_listed| *is_listed).await;
        id
    }

    async fn send(&self, thread: ThreadId, text: &str) -> Result<(), ClientError> {
        let message = SendMessage {
            thread,
            id: MessageId::made_at(1),
            content: vec![Block::text(text)],
            seen: None,
        };
        self.app.ask(message.clone()).await?;
        self.app.ask(message).await
    }

    async fn is_offline(&self) {
        let is_offline = async || !self.net.gateway.index().workers[&self.worker].online;
        meh_testing::until(is_offline, |is_offline| *is_offline).await;
    }

    async fn follow(&self, thread: ThreadId) -> Stream<ThreadNews> {
        self.follow_after(thread, 0).await
    }

    async fn follow_after(&self, thread: ThreadId, after: u64) -> Stream<ThreadNews> {
        let turns = None;
        let asked = FollowThread {
            thread,
            after,
            turns,
            widgets: false,
            widgets_after: None,
        };
        self.app.follow(asked).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_its_build_number_also_when_its_version_has_none() {
    let remote = remote().await;
    let says = || {
        let index = remote.net.gateway.index();
        index.workers.get(&remote.worker)?.update.number
    };
    let own = Some(meh_link::release::BuildNumber::own());
    meh_testing::until(async || says(), |said| *said == own).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_is_known_by_its_version_and_when_it_was_last_open() {
    let net = Net::new().await;
    let desktop = net.join("desktop", DeviceKind::App).await;
    let laptop = net.join("laptop", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let id = laptop.paired().device;
    let mut news = desktop.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    until(&mut news, &mut index, |index| index.apps.len() == 1).await;

    let first = laptop.follow(FollowNews::OURS).await.unwrap();
    let is_open = |index: &Index| index.apps.get(&id).is_some_and(|app| app.online);
    until(&mut news, &mut index, is_open).await;
    let own = meh_link::release::Version::own().to_string();
    assert_eq!(index.apps[&id].release, own);
    assert_eq!(index.apps[&id].system, std::env::consts::OS);
    let opened = index.apps[&id].seen_ms;

    let again = laptop.follow(FollowNews::OURS).await.unwrap();
    let is_again = |index: &Index| index.apps[&id].seen_ms > opened;
    until(&mut news, &mut index, is_again).await;
    drop((first, again));
    until(&mut news, &mut index, |index| !is_open(index)).await;
    assert!(index.apps[&id].seen_ms > opened);

    worker.ask(GetIndex::OURS).await.unwrap();
    let now: Index = desktop.ask(GetIndex::OURS).await.unwrap();
    assert!(!now.apps.contains_key(&worker.paired().device));
    change(&desktop, [Asks::RemoveDevice(id)]).await;
    let now: Index = desktop.ask(GetIndex::OURS).await.unwrap();
    assert!(!now.apps.contains_key(&id));

    let restarted = net.after_a_restart();
    let desktop = &restarted.apps[&desktop.paired().device];
    assert!(!desktop.online, "it was open when the gateway stopped");
    assert!(desktop.seen_ms > opened);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_another_computer_from_start_to_catching_up() {
    let mut remote = remote().await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    let mut seen = vec![];
    let mut events = remote.follow(thread).await;
    assert_eq!(turn(&mut events, &mut seen).await, "one");
    remote.send(thread, "two").await.unwrap();
    assert_eq!(turn(&mut events, &mut seen).await, "two");
    until(&mut news, &mut index, |index| {
        index
            .threads
            .get(&thread)
            .is_some_and(|t| t.summary.mark() == Mark::Idle)
    })
    .await;
    assert_eq!(index.threads[&thread].worker, remote.worker);

    drop(events);
    remote.send(thread, "three").await.unwrap();
    let last = *seen.last().unwrap();
    let mut events = remote.follow_after(thread, last).await;
    assert_eq!(turn(&mut events, &mut seen).await, "three");

    remote.link.abort();
    let offline = |index: &Index| !index.workers[&remote.worker].online;
    until(&mut news, &mut index, offline).await;
    remote.send(thread, "five").await.unwrap();
    assert!(index.threads.contains_key(&thread), "still listed");
    let content = vec![Block::text("four")];
    remote
        .local_device
        .worker()
        .send(thread, content, None)
        .await
        .unwrap();
    remote.link = tokio::spawn(link::stay_linked(
        remote.client.clone(),
        remote.local_device.clone(),
        Default::default(),
        |_| {},
    ));
    assert_eq!(turn(&mut events, &mut seen).await, "four");
    assert_eq!(turn(&mut events, &mut seen).await, "five");
    let expected: Vec<u64> = (1..=seen.len() as u64).collect();
    assert_eq!(seen, expected, "each event once, in order, none missing");
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_can_go_on_when_their_computer_joins_another_gateway() {
    let r = remote().await;
    r.ready().await;
    let thread = r.start("hello").await;
    r.link.abort();
    let account = Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    };
    let there = ProfileId::made_at(7);
    for (has_it_already, name) in [(false, "Codex"), (true, "Codex, on gpu-01")] {
        let other = Net::new().await;
        let app = other.join("laptop", DeviceKind::App).await;
        if has_it_already {
            let same = Asks::Profile {
                id: there,
                harness: Harness::Codex,
                account: account.clone(),
            };
            change(&app, [same]).await;
        }
        let client = other.join("gpu-01", DeviceKind::Computer).await;
        let link = tokio::spawn(link::stay_linked(
            client,
            r.local_device.clone(),
            Default::default(),
            |_| {},
        ));
        let mut news = app.follow(FollowNews::OURS).await.unwrap();
        let mut index = Index::default();
        let is_back = |index: &Index| {
            let ready = index.workers.values();
            let mut ready = ready.filter(|info| info.agents.profiles.contains(&r.profile));
            index.threads.contains_key(&thread) && ready.next().is_some()
        };
        until(&mut news, &mut index, is_back).await;
        let profile = &index.state.profiles[&r.profile];
        assert_eq!((profile.name.as_str(), &profile.account), (name, &account));
        assert_eq!(index.threads[&thread].summary.profile, r.profile);
        assert!(index.state.projects.contains_key(&r.project));

        if has_it_already {
            change(&app, [Asks::RemoveProfile(r.profile)]).await;
            let known = async || {
                let known: BTreeMap<ProfileId, Value> =
                    r.local_device.worker().setting("profiles").unwrap();
                known
            };
            let forgets = |known: &BTreeMap<ProfileId, Value>| !known.contains_key(&r.profile);
            meh_testing::until(known, forgets).await;
        }
        link.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_cloned_once_into_the_folder_you_chose() {
    let net = Net::new().await;
    let remote = net.repository().display().to_string();
    let r = remote_of(net, Some(remote)).await;
    let mut news = r.app.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    let online = |index: &Index| index.workers.get(&r.worker).is_some_and(|w| w.online);
    until(&mut news, &mut index, online).await;
    let own = index.workers[&r.worker].projects.clones_to.clone().unwrap();
    assert!(own.ends_with("/repositories"), "{own}");

    let device = r.worker;
    let clones_to = async |folder: &str| {
        let folder = Some(folder.to_owned());
        r.app
            .ask(UseCloneFolder {
                device,
                folder,
                move_repos: false,
            })
            .await
    };
    let why = clones_to("code").await.unwrap_err().to_string();
    assert!(why.contains("whole path"), "{why}");
    let folder = r.net.dir.join("code");
    let chosen = folder.display().to_string();
    assert_eq!(clones_to(&chosen).await.unwrap(), chosen);
    let shows =
        |index: &Index| index.workers[&r.worker].projects.clones_to.as_ref() == Some(&chosen);
    until(&mut news, &mut index, shows).await;

    finds_accounts(&r.app, device).await;
    let signed_in = |index: &Index| {
        let info = &index.workers[&r.worker];
        info.agents.profiles.contains(&r.profile)
    };
    until(&mut news, &mut index, signed_in).await;
    tokio::join!(r.start("one"), r.start("two"));
    assert!(folder.join("repo/.git").is_dir());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

    std::fs::rename(&folder, r.net.dir.join("elsewhere")).unwrap();
    let id = ProjectId::made_at(2);
    let name = "web".to_owned();
    let remote = r.net.dir.repository("web").display().to_string();
    let ops = [Asks::Cloned { id, name, remote }];
    change(&r.app, ops).await;
    let start = StartThread {
        id: ThreadId::made_at(9),
        on: Where::Computer { id: r.worker },
        project: id,
        profile: r.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("three")],
        parent: None,
        sender: None,
        title: None,
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let gone = r.app.ask(start).await;
    let why = gone.unwrap_err().to_string();
    assert!(why.contains("isn't there anymore"), "{why}");
}

async fn clones_with_its_checkout_in(folder: &str, worked_there_since: bool) -> usize {
    let net = Net::new().await;
    let remote = net.repository().display().to_string();
    let r = remote_of(net, Some(remote.clone())).await;
    let mut news = r.app.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    let online = |index: &Index| index.workers.get(&r.worker).is_some_and(|w| w.online);
    until(&mut news, &mut index, online).await;
    let checkout = r.net.dir.join("user").join(folder);
    std::fs::create_dir_all(&checkout).unwrap();
    git(&checkout, &format!("clone -q {remote} ."));
    let settings = r.net.dir.join("user/.codex/config.toml");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let work_there = || {
        let project = checkout.display();
        let project = format!("[projects.\"{project}\"]\ntrust_level = \"trusted\"\n");
        std::fs::write(&settings, project).unwrap();
    };
    if !worked_there_since {
        work_there();
    }
    finds_accounts(&r.app, r.worker).await;
    let signed_in = |index: &Index| {
        index.workers[&r.worker]
            .agents
            .profiles
            .contains(&r.profile)
    };
    until(&mut news, &mut index, signed_in).await;
    if worked_there_since {
        work_there();
    }
    r.start("one").await;
    let clones = r.net.dir.join("gpu-01/repositories");
    std::fs::read_dir(clones).unwrap().count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_an_agent_worked_in_is_used_and_never_cloned_again() {
    assert_eq!(clones_with_its_checkout_in("code/api", false).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_an_agent_worked_in_since_is_found_before_its_cloned() {
    assert_eq!(clones_with_its_checkout_in("code/api", true).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_checkout_in_a_guarded_folder_is_left_alone_and_the_project_cloned() {
    assert_eq!(clones_with_its_checkout_in("Documents/api", false).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_computer_is_cut_off_at_once() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    until(&mut news, &mut index, |index| {
        index.threads.contains_key(&thread)
    })
    .await;
    remote.link.abort();
    let mut own = remote.client.stream::<Value>("/link/orders").await.unwrap();
    own.next().await.unwrap();

    change(&remote.net.itself(), [Asks::RemoveDevice(remote.worker)]).await;
    until(&mut news, &mut index, |index| {
        !index.state.devices.contains_key(&remote.worker) && index.threads.is_empty()
    })
    .await;
    soon(async { while own.next().await.is_ok() {} }).await;
    let refused = remote.client.ask(GetIndex::OURS).await.unwrap_err();
    assert!(
        matches!(
            refused,
            ClientError::Refused {
                code: ErrorCode::NotPaired,
                ..
            }
        ),
        "{refused}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_comes_by_turns_and_then_as_it_happens() {
    async fn next(events: &mut Stream<ThreadNews>) -> ThreadNews {
        soon(async { events.next().await.unwrap() }).await
    }
    async fn until_over(events: &mut Stream<ThreadNews>) -> u64 {
        loop {
            if let ThreadNews::Event { event, .. } = next(events).await
                && let EventKind::TurnFinished { .. } = event.kind
            {
                return event.seq;
            }
        }
    }
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("run cargo test").await;
    let mut watching = remote.follow(thread).await;
    let first_end = until_over(&mut watching).await;
    remote.send(thread, "run cargo build").await.unwrap();
    let end = until_over(&mut watching).await;

    let with_the_last_turn = |after| FollowThread {
        thread,
        after,
        turns: Some(1),
        widgets: false,
        widgets_after: None,
    };
    let mut events = remote.app.follow(with_the_last_turn(0)).await.unwrap();
    let ThreadNews::Turns { page } = next(&mut events).await else {
        panic!("a page of turns comes first");
    };
    let [newest] = &page.turns[..] else {
        panic!("{page:?}");
    };
    assert_eq!((newest.first, newest.last), (first_end + 1, end));
    assert_eq!(page.before, Some(newest.first));
    let is_skipped = |event: &&Event| matches!(event.kind, EventKind::Skipped(_));
    let skipped: Vec<_> = newest.events.iter().filter(is_skipped).collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(next(&mut events).await, ThreadNews::CaughtUp);

    let older = ListTurns {
        thread,
        before: Some(newest.first),
        limit: None,
        widgets: false,
    };
    let older = remote.app.ask(older).await.unwrap();
    assert_eq!((older.turns[0].first, older.before), (1, None));

    let seq = skipped[0].seq;
    let whole = remote.app.ask(ReadTurn { thread, seq }).await.unwrap();
    assert_eq!((whole.first, whole.last), (newest.first, newest.last));
    let brief =
        |event: &Event| matches!(&event.kind, EventKind::Step(step) if step.brief.is_some());
    assert!(whole.events.iter().any(brief));

    remote.send(thread, "hello").await.unwrap();
    let ThreadNews::Event { event, .. } = next(&mut events).await else {
        panic!("what happens after comes by itself");
    };
    assert_eq!(event.seq, end + 1);

    let mut events = remote.app.follow(with_the_last_turn(end)).await.unwrap();
    let ThreadNews::Event { event, .. } = next(&mut events).await else {
        panic!("an app that is only a little behind gets what it missed");
    };
    assert_eq!(event.seq, end + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_leaves_out_what_steps_printed_and_opening_one_brings_it() {
    async fn next_step(events: &mut Stream<ThreadNews>) -> (u64, Step) {
        soon(async {
            loop {
                if let ThreadNews::Event { event, .. } = events.next().await.unwrap()
                    && let EventKind::Step(step) = event.kind
                {
                    return (event.seq, step);
                }
            }
        })
        .await
    }
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("run cargo test").await;
    let tests = Some(TestCounts {
        passed: 40,
        failed: 2,
    });
    let brief = Some(StepSummary {
        exit_code: Some(101),
        tests,
        ..StepSummary::default()
    });
    turn(&mut remote.follow(thread).await, &mut vec![]).await;
    let mut events = remote.follow(thread).await;
    let (seq, kept) = next_step(&mut events).await;
    assert_eq!(
        (kept.brief, &kept.result[..]),
        (brief, &[Block::text("")][..])
    );
    while events.next().await.unwrap() != ThreadNews::CaughtUp {}
    remote.send(thread, "run cargo test").await.unwrap();
    let live = next_step(&mut events).await.1;
    assert_eq!(
        (live.brief, &live.result[..]),
        (brief, &[Block::text("")][..])
    );

    let log = async |whole| {
        let asked = ListEvents {
            thread,
            after: seq - 1,
            limit: Some(1),
            whole,
            widgets: false,
        };
        remote.app.ask(asked).await.unwrap().items
    };
    let in_brief = log(false).await;
    assert_eq!(in_brief[0].clone().brief(), in_brief[0]);
    let log = log(true).await;
    let [
        Event {
            kind: EventKind::Step(asked),
            ..
        },
    ] = &log[..]
    else {
        panic!("{log:?}");
    };
    assert_eq!(asked.result, [Block::text(PRINTED)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_is_named_once_after_what_you_asked() {
    let remote = remote().await;
    tokio::spawn(remote.local_device.clone().follow());
    *remote.net.echoes.name.lock().unwrap() = Some("Fix the token race");
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("tokens race").await;
    let is_named = |index: &Index| {
        let listed = index.threads.get(&thread);
        listed.is_some_and(|listed| listed.summary.title == "Fix the token race")
    };
    until(&mut news, &mut index, is_named).await;
    let mut events = remote.follow(thread).await;
    assert_eq!(turn(&mut events, &mut vec![]).await, "tokens race");
    remote.send(thread, "two").await.unwrap();
    assert_eq!(turn(&mut events, &mut vec![]).await, "two");
    let asked = remote.net.echoes.asked_for_names.lock().unwrap().clone();
    assert_eq!(asked, ["tokens race"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_becomes_a_thread_of_its_own_or_a_message_here() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("Fix the race").await;
    let worker = remote.local_device.worker();
    for title in ["Fix the footer", "Fix the header", "Fix the menu"] {
        let prompt = format!("{title} on phones");
        let suggestion = Suggestion {
            id: SuggestionId::made_at(1),
            title: title.into(),
            why: "It's broken.".into(),
            prompt,
            project: None,
            subthread: false,
        };
        let suggested = worker.suggest_tool(thread, suggestion, None);
        suggested.await.unwrap();
    }
    let open = || worker.suggestions(thread).unwrap();
    let ids: Vec<_> = open().iter().map(|suggestion| suggestion.id).collect();
    let act = async |at: usize, act: SuggestionAct| {
        let suggestion = ids[at];
        let asked = ActOnSuggestion {
            thread,
            suggestion,
            act,
        };
        remote.app.ask(asked).await
    };

    act(0, SuggestionAct::Start).await.unwrap();
    act(0, SuggestionAct::Start).await.unwrap();
    assert!(
        act(0, SuggestionAct::Here).await.is_err(),
        "it was started already"
    );
    let ended = worker.how_it_ended(thread, ids[0]).unwrap();
    let Some(EventKind::SuggestionOver {
        end: SuggestionEnd::Started { thread: id, .. },
        ..
    }) = ended
    else {
        panic!("expected started suggestion: {ended:?}");
    };
    let own = worker.summary(id).unwrap();
    assert_eq!((own.title.as_str(), own.parent), ("Fix the footer", None));
    assert!(told(&remote.local_device, id).contains("Fix the footer on phones"));

    act(1, SuggestionAct::Here).await.unwrap();
    assert!(
        told(&remote.local_device, thread).contains("Fix the header\\n\\nFix the header on phones")
    );
    act(2, SuggestionAct::Dismiss).await.unwrap();
    assert!(open().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_thread_stays_while_its_finished_subthreads_go() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let pinned_thread = remote.start("Backlog").await;
    let below_pinned = remote
        .start_below(Some(pinned_thread), "Fix the header")
        .await;
    let unread = remote.start("Try pnpm").await;
    let below_unread = remote.start_below(Some(unread), "Read its docs").await;
    let all = [pinned_thread, below_pinned, unread, below_unread];
    let finished = |index: &Index| {
        all.iter().all(|id| {
            let listed = index.threads.get(id);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        })
    };
    until(&mut news, &mut index, finished).await;
    let read = async |thread| {
        let upto = remote.local_device.worker().summary(thread).unwrap().seq;
        remote.app.ask(ReadThread { thread, upto }).await.unwrap();
        let unread = async || remote.local_device.worker().summary(thread).unwrap().unread;
        meh_testing::until(unread, Option::is_none).await;
    };
    let pin = async |pinned| {
        remote
            .app
            .ask(PinThread {
                thread: pinned_thread,
                pinned,
            })
            .await
            .unwrap()
    };
    read(pinned_thread).await;
    meh_testing::until(
        async || {
            remote
                .local_device
                .worker()
                .summary(below_pinned)
                .unwrap()
                .unread
        },
        Option::is_none,
    )
    .await;
    pin(true).await;

    let at_once = Archiving {
        completed_after_ms: Some(0),
        unused_after_ms: Some(0),
    };
    let archived = || all.map(|id| remote.local_device.worker().summary(id).unwrap().archived);
    let unused = Some(Archived::Unused);
    remote
        .local_device
        .archive_finished(|| at_once)
        .await
        .unwrap();
    assert_eq!(archived(), [None, unused, None, None]);

    read(below_unread).await;
    remote
        .local_device
        .archive_finished(|| at_once)
        .await
        .unwrap();
    assert_eq!(archived(), [None, unused, None, unused]);

    pin(false).await;
    remote
        .local_device
        .archive_finished(|| at_once)
        .await
        .unwrap();
    assert_eq!(archived(), [unused, unused, None, unused]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_subthreads_archive_when_their_pull_request_merges() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let root = remote.start("Release 1.2").await;
    let child = remote.start_below(Some(root), "Fix the footer").await;
    let all = [root, child];
    let finished = |index: &Index| {
        all.iter().all(|id| {
            let listed = index.threads.get(id);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        })
    };
    until(&mut news, &mut index, finished).await;

    let merged = PrDetail {
        state: PrState::Merged,
        ..pull_request(CheckState::Passed)
    };
    for thread in all {
        remote
            .local_device
            .take_pr(thread, &just_now(&merged))
            .await
            .unwrap();
    }
    let has_merged = |index: &Index| {
        all.iter().all(|id| {
            index.threads[id]
                .summary
                .pr
                .as_ref()
                .is_some_and(|pr| pr.state == PrState::Merged)
        })
    };
    until(&mut news, &mut index, has_merged).await;

    assert_eq!(
        remote.local_device.archives_after(root).await.unwrap(),
        None
    );
    assert_eq!(
        remote.local_device.archives_after(child).await.unwrap(),
        Some(60 * 60 * 1000)
    );

    let archived = || all.map(|id| remote.local_device.worker().summary(id).unwrap().archived);
    let completed_only = Archiving {
        completed_after_ms: Some(0),
        unused_after_ms: None,
    };
    remote
        .local_device
        .archive_finished(|| completed_only)
        .await
        .unwrap();
    assert_eq!(archived(), [None, Some(Archived::Merged)]);

    let upto = remote.local_device.worker().summary(root).unwrap().seq;
    remote
        .app
        .ask(ReadThread { thread: root, upto })
        .await
        .unwrap();
    meh_testing::until(
        async || remote.local_device.worker().summary(root).unwrap().unread,
        Option::is_none,
    )
    .await;
    let idle = Archiving {
        completed_after_ms: Some(0),
        unused_after_ms: Some(0),
    };
    remote.local_device.archive_finished(|| idle).await.unwrap();
    assert_eq!(archived(), [Some(Archived::Unused), Some(Archived::Merged)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn archiving_passes_over_the_subthreads_that_already_are() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let top = remote.start("Fix the race").await;
    let done = remote.start_below(Some(top), "Write tests").await;
    let below_done = remote.start_below(Some(done), "Find old tests").await;
    let open = remote.start_below(Some(top), "Write docs").await;
    let all = [top, done, below_done, open];
    let finished = |index: &Index| {
        all.iter().all(|id| {
            let listed = index.threads.get(id);
            listed.is_some_and(|it| it.summary.seq > 1 && !it.status.is_busy())
        })
    };
    until(&mut news, &mut index, finished).await;
    let worker = remote.local_device.worker();
    worker.archive(done, Archived::ByHand).await.unwrap();
    let before = worker.summary(done).unwrap();

    remote.app.ask(ArchiveThread { thread: top }).await.unwrap();
    let archived = |id| worker.summary(id).unwrap().archived;
    let along = Some(Archived::WithParent);
    assert_eq!(
        all.map(archived),
        [Some(Archived::ByHand), Some(Archived::ByHand), along, along]
    );
    assert_eq!(
        worker.summary(done).unwrap(),
        before,
        "nothing was done to it"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_is_only_open_while_an_app_shows_it() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    until(&mut news, &mut index, |index| {
        index.threads.contains_key(&thread)
    })
    .await;
    let open = async |wanted: bool| {
        meh_testing::until(
            async || remote.local_device.is_open(thread),
            |is_open| *is_open == wanted,
        )
        .await;
    };
    let mut stream = remote.follow(thread).await;
    open(true).await;
    while stream.next().await.unwrap() != ThreadNews::CaughtUp {}
    drop(stream);
    open(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_moves_is_found_again() {
    let net = Net::new().await;
    let key = DeviceKey::generate();
    let code = net.gateway.new_code().code.0.parse().unwrap();
    let introduction = Introduction {
        id: DeviceId::made_at(1),
        key: key.public(),
        name: "gpu-01".into(),
        kind: DeviceKind::Computer,
    };
    let (paired, _) = client::pair(&net.address, &code, introduction)
        .await
        .unwrap();
    let client = Client::new(paired.clone(), key.clone()).unwrap();
    let (tell, mut told) = mpsc::unbounded_channel();
    let local_device = net.local_device(paired.device, "gpu-01");
    let first = tokio::spawn(link::stay_linked(
        client.clone(),
        local_device,
        Default::default(),
        move |addresses| drop(tell.send(addresses)),
    ));

    let new = gateway_server::serve(net.gateway.clone(), None, &["127.0.0.1:0".parse().unwrap()])
        .await
        .unwrap()[0]
        .to_string();
    let entrance = listen::Entrance {
        through: listen::Through::Vpn,
        at: new.parse().unwrap(),
    };
    net.gateway.save_addresses(&[entrance]).unwrap();
    let known = soon(told.recv()).await.unwrap();
    assert_eq!(known, [net.address.clone(), new.clone()]);
    first.abort();

    let nowhere = "127.0.0.1:1".to_owned();
    let addresses = vec![nowhere.clone(), new.clone()];
    let client = Client::new(
        Paired {
            addresses,
            ..paired
        },
        key,
    )
    .unwrap();
    soon(client.ask(GetIndex::OURS)).await.unwrap();
    assert_eq!(client.addresses(), [new, nowhere]);
}

#[tokio::test(flavor = "multi_thread")]
async fn workers_get_the_notice_their_gateway_has() {
    let net = Net::new().await;
    let early = net.join("gpu-01", DeviceKind::Computer).await;
    let early_orders = early.stream::<Value>("/link/orders").await.unwrap();
    updates::pass_on(&net.gateway, "meh notice 20".to_owned());
    let late = net.join("gpu-02", DeviceKind::Computer).await;
    let late_orders = late.stream::<Value>("/link/orders").await.unwrap();
    for mut orders in [early_orders, late_orders] {
        let told = soon(async {
            loop {
                let order = orders.next().await.unwrap();
                if order["what"] == "notice" {
                    return order["notice"].clone();
                }
            }
        });
        assert_eq!(told.await, "meh notice 20");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_computer_can_join_again() {
    let net = Net::new().await;
    let home = Home(net.dir.join("again"));
    let mut config = Config::load(&home).unwrap();
    let mut join = async || {
        let code = net.gateway.new_code().code.0.parse().unwrap();
        config.role = Role::Undecided;
        config
            .join(&home, &net.address, Some(&code), |_| {})
            .await
            .unwrap();
        config.device
    };
    let first = join().await;
    change(&net.itself(), [Asks::RemoveDevice(first)]).await;
    let second = join().await;
    let devices = net.gateway.index().state.devices;
    assert!(!devices.contains_key(&first) && devices.contains_key(&second));
}

#[tokio::test(flavor = "multi_thread")]
async fn computers_with_one_name_are_told_apart() {
    let net = Net::new().await;
    for kind in [DeviceKind::Computer, DeviceKind::Computer, DeviceKind::App] {
        net.join("atlas", kind).await;
    }
    let devices = net.gateway.index().state.devices;
    let mut names: Vec<_> = devices
        .values()
        .map(|d| (d.kind, d.name.as_str()))
        .collect();
    names.sort_by_key(|(kind, name)| (*kind == DeviceKind::App, *name));
    let expected = [
        (DeviceKind::Computer, "atlas"),
        (DeviceKind::Computer, "atlas 2"),
        (DeviceKind::Computer, "atlas 3"),
        (DeviceKind::App, "atlas"),
    ];
    assert_eq!(names, expected);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_deleted_while_its_computer_is_off_goes_when_it_is_back() {
    let mut remote = remote().await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    until(&mut news, &mut index, |index| {
        index.threads.contains_key(&thread)
    })
    .await;
    remote.link.abort();
    until(&mut news, &mut index, |index| {
        !index.workers[&remote.worker].online
    })
    .await;
    remote.app.ask(DeleteThread { thread }).await.unwrap();
    until(&mut news, &mut index, |index| index.threads.is_empty()).await;
    assert!(
        remote.local_device.worker().summary(thread).is_ok(),
        "not yet"
    );
    remote.link = tokio::spawn(link::stay_linked(
        remote.client.clone(),
        remote.local_device.clone(),
        Default::default(),
        |_| {},
    ));
    meh_testing::until(
        async || remote.local_device.worker().summary(thread),
        Result::is_err,
    )
    .await
    .unwrap_err();
}

fn nearly_out_of_memory() -> SystemLoad {
    let room = |left_bytes, all_bytes| Capacity {
        left_bytes,
        all_bytes,
    };
    SystemLoad {
        cores: 16,
        cpu_percent: 34,
        average: 5.5,
        memory: room(3 << 30, 64 << 30),
        disk: room(395_000_000_000, 1_000_000_000_000),
        most_turns: 16,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn how_busy_a_device_is_reaches_apps_and_is_forgotten_when_it_leaves() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (worker, load) = (remote.worker, nearly_out_of_memory());
    remote.local_device.set_load(load.clone());
    let knows = |index: &Index| index.loads.get(&worker) == Some(&load);
    until(&mut news, &mut index, knows).await;

    remote.link.abort();
    let offline = |index: &Index| !index.workers[&worker].online;
    until(&mut news, &mut index, offline).await;
    assert_eq!(remote.net.gateway.index().loads.get(&worker), None);

    remote.link = tokio::spawn(link::stay_linked(
        remote.client.clone(),
        remote.local_device.clone(),
        Default::default(),
        |_| {},
    ));
    index.loads.clear();
    until(&mut news, &mut index, knows).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn info_shows_the_memory_its_device_last_measured() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("hello").await;
    let memory = [(thread, 640_000_000), (ThreadId::made_at(2), 1 << 30)];
    let load = nearly_out_of_memory();
    remote
        .local_device
        .has_measured(1, &load, load::of_memory(memory.into()));
    let says = async || {
        let tabs = remote.app.ask(ListPanels { thread }).await.unwrap();
        let info = tabs.into_iter().find(|tab| tab.id == "info").unwrap();
        info.glance.map(|glance| glance.says)
    };
    assert_eq!(says().await.as_deref(), Some("640 MB"));
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_threads_server_leaves_the_rest_it_runs() {
    meh_testing::require(meh_testing::Requirement::Program("python3"));
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.start("hello").await;
    settled(remote.local_device.worker()).await;
    let port = remote
        .local_device
        .worker()
        .local(thread)
        .unwrap()
        .port
        .unwrap();
    let run = |program: &str, words: &[&str]| {
        let mut command = Command::new(program);
        command.args(words).env("MEH_THREAD", thread.to_string());
        command.process_group(0).spawn().unwrap()
    };
    let serves = "import socket, sys, time\n\
                  it = socket.create_server((\"127.0.0.1\", int(sys.argv[1])))\n\
                  time.sleep(600)";
    let mut server = run("python3", &["-c", serves, &port.to_string()]);
    let mut other = run("sleep", &["600"]);
    let is_up = async || {
        let tabs = remote.app.ask(ListPanels { thread }).await.unwrap();
        tabs.iter().any(|tab| tab.id == "preview")
    };
    meh_testing::until(is_up, |is_up| *is_up).await;
    let reaper = std::thread::spawn(move || server.wait());
    let stop = UsePanel {
        thread,
        panel: "preview".into(),
        action: json!({"do": "stop"}),
    };
    remote.app.ask(stop).await.unwrap();
    assert!(!is_up().await);
    reaper.join().unwrap().unwrap();
    assert!(other.try_wait().unwrap().is_none());
    other.kill().unwrap();
    other.wait().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_from_before_this_api_is_told_to_update() {
    let remote = remote().await;
    let signs_in = format!("/v2/devices/{}/sign-ins", remote.worker);
    for path in ["/v0/index", "/v1/index", "/v1/challenge", &signs_in] {
        let too_old = remote.app.get::<Value>(path).await;
        assert!(matches!(too_old, Err(ClientError::TooOld)), "{too_old:?}");
    }
    let too_new = remote.app.get::<Value>("/v2/what-comes-next").await;
    assert!(
        matches!(
            too_new,
            Err(ClientError::Refused {
                code: ErrorCode::UnknownRequest,
                ..
            })
        ),
        "{too_new:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_from_a_newer_app_isnt_taken_for_a_missing_thread() {
    let remote = remote().await;
    let (app, thread) = (&remote.app, ThreadId::made_at(9));
    let code = |result: Result<Value, ClientError>| match result.unwrap_err() {
        ClientError::Refused { code, .. } => code,
        other => panic!("{other}"),
    };
    let newer = json!({"something": "newer"});
    let its = format!("/v2/threads/{thread}");
    let send = format!("{its}/messages");
    assert_eq!(code(app.post(&send, &newer).await), ErrorCode::Unreadable);
    let odd = "/v2/threads/not-an-id/log";
    assert_eq!(code(app.get(odd).await), ErrorCode::Unreadable);
    let odd = format!("{its}/log?after=soon");
    assert_eq!(code(app.get(&odd).await), ErrorCode::Unreadable);
    let nowhere = format!("{its}/something-newer");
    assert_eq!(code(app.get(&nowhere).await), ErrorCode::UnknownRequest);
    let gone = format!("{its}/log");
    assert_eq!(code(app.get(&gone).await), ErrorCode::NoThread);
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_get_nothing() {
    let net = Net::new().await;
    let Hidden(code) = net.gateway.new_code().code;
    let key = DeviceKey::generate();
    let introduction = |name: &str| Introduction {
        id: DeviceId::made_at(1),
        key: key.public(),
        name: name.into(),
        kind: DeviceKind::App,
    };
    let wrong = if code == "AAAAAA" { "BBBBBB" } else { "AAAAAA" };
    let refused = client::pair(&net.address, &wrong.parse().unwrap(), introduction("x")).await;
    assert!(refused.is_err());
    let right = code.parse().unwrap();
    let (paired, _) = client::pair(&net.address, &right, introduction("y"))
        .await
        .unwrap();
    let again = client::pair(&net.address, &right, introduction("z")).await;
    assert!(again.is_err(), "a code works once");

    let thief = Client::new(paired.clone(), DeviceKey::generate()).unwrap();
    let refused = thief.ask(GetIndex::OURS).await.unwrap_err();
    assert!(
        matches!(
            refused,
            ClientError::Refused {
                code: ErrorCode::NotPaired,
                ..
            }
        ),
        "{refused}"
    );
    let other = Paired {
        certificate: Bytes(vec![0; 32]),
        ..paired
    };
    let refused = Client::new(other, key)
        .unwrap()
        .ask(GetIndex::OURS)
        .await
        .unwrap_err();
    assert!(
        matches!(refused, ClientError::WrongGateway { .. }),
        "{refused}"
    );

    let everywhere =
        gateway_server::serve(net.gateway.clone(), None, &["0.0.0.0:0".parse().unwrap()]).await;
    assert!(everywhere.is_err(), "never on every network");
}

fn git(folder: &std::path::Path, line: &str) -> String {
    let script =
        format!("git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false {line}");
    let output = Command::new("sh")
        .args(["-c", &script])
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{line}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn told(local_device: &LocalDevice, thread: ThreadId) -> String {
    let events = local_device.worker().after(thread, 0, 1000).unwrap();
    events
        .iter()
        .map(|event| format!("{:?}\n", event.kind))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_works_with_a_subthread_on_another_computer() {
    let net = Net::new().await;
    net.repository();
    git(&net.dir, "clone -q --bare repo origin.git");
    git(&net.dir, "clone -q origin.git own-repo");
    let origin = net.dir.join("origin.git").display().to_string();
    git(
        &net.dir.join("repo"),
        &format!("remote add origin {origin}"),
    );
    let remote = remote_of(net, Some(origin)).await;
    remote.net.works();
    let (_, _) = remote.ready().await;
    let (here, there, gateway) = (
        remote.net.own_local_device(),
        remote.local_device.clone(),
        remote.net.gateway.clone(),
    );
    tokio::spawn(there.clone().follow());
    tokio::spawn(there.clone().deliver_subthread_notifications());
    let its = async || gateway.index().workers.get(&here.own()).cloned();
    meh_testing::until(its, |its| its.as_ref().is_some_and(|its| its.online)).await;
    finds_accounts(&remote.app, here.own()).await;
    let checkout = remote.net.dir.join("own-repo");
    checks_out(&remote.app, here.own(), remote.project, &checkout).await;
    meh_testing::until(its, |its| {
        its.as_ref().is_some_and(|its| {
            its.projects.has.contains(&remote.project)
                && its.agents.profiles.contains(&remote.profile)
        })
    })
    .await;
    change(
        &remote.net.itself(),
        [Asks::Set(Change::DeviceTag {
            device: remote.worker,
            tag: "big".into(),
            on: true,
        })],
    )
    .await;

    let start = StartThread {
        id: ThreadId::made_at(1),
        on: Where::Computer { id: here.own() },
        project: remote.project,
        profile: remote.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("Parent")],
        parent: None,
        sender: None,
        title: Some("Parent".into()),
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let parent = remote.app.ask(start).await.unwrap().thread;
    let folder = here.worker().habitat(parent).unwrap().runs_in();
    std::fs::write(folder.join("plan"), "plan").unwrap();
    git(
        &folder,
        "add plan && git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false commit -qm plan",
    );

    let tools = Tools::new();
    tools.connect(here.clone());
    let use_tool = |name: &'static str, arguments: Value| {
        let tools = tools.clone();
        Box::pin(async move { soon(tools.run(parent, name, arguments)).await })
    };
    let one = async || {
        let listed = use_tool("device_list", json!({"tag": "Big"})).await;
        let mut listed: Value = serde_json::from_str(&listed.unwrap()).unwrap();
        assert_eq!(listed["devices"].as_array().unwrap().len(), 1, "{listed}");
        listed["devices"][0].take()
    };
    let listed = one().await;
    assert_eq!(listed["name"], "gpu-01");
    assert_eq!(listed["state"], "online");
    assert_eq!(listed["turns_running"], 0);
    assert_eq!(listed["meh"], name_and_commit(VERSION));
    let has = |tag: &str| listed["tags"].as_array().unwrap().contains(&json!(tag));
    assert!(has("big") && !has("huge"), "{listed}");
    let own = remote.local_device.info().hardware.unwrap().in_short();
    assert_eq!(
        listed["hardware"],
        json!(own),
        "what the device said of itself"
    );
    remote.local_device.set_load(nearly_out_of_memory());
    meh_testing::until(
        async || gateway.index().loads,
        |loads| loads.contains_key(&remote.worker),
    )
    .await;
    let listed = one().await;
    let room = [
        "most_turns",
        "cpu_cores",
        "cpu_percent",
        "memory_left_gb",
        "memory_gb",
        "disk_left_gb",
    ];
    let room = room.map(|name| listed[name].as_u64().unwrap());
    assert_eq!(room, [16, 16, 34, 3, 64, 395]);
    assert_eq!(listed["low"], json!(["memory"]));
    assert_eq!(listed["profiles"], json!(["Codex"]));
    let refused = use_tool("thread_start", json!({"prompt": "x", "on": "huge"}))
        .await
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "no device is tagged huge\n  Try: anywhere, or device_list to see them"
    );
    let started: Value = serde_json::from_str(
        &use_tool("thread_start", json!({"prompt": "Train it", "on": "big"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(started["title"], "Train it", "{started}");
    assert_eq!(started["device"], "gpu-01", "{started}");
    let child = there.worker().all().unwrap().into_keys().next().unwrap();
    assert!(
        here.worker().summary(child).is_err(),
        "it isn't on this device"
    );
    let its = there.worker().habitat(child).unwrap().runs_in();
    let name = its.file_name().unwrap().to_str().unwrap();
    assert!(
        its.join("plan").exists(),
        "it starts from the parent's commits"
    );

    tokio::spawn(here.clone().bring_facts_to_threads());
    let wait = json!({"on": [child]});
    let waits: Value =
        serde_json::from_str(&use_tool("wait", wait.clone()).await.unwrap()).unwrap();
    assert_eq!(waits["next"], "end_turn", "{waits}");
    let said = async || here.worker().last_message(parent).unwrap().unwrap();
    let was_told = |said: &String| said.contains("You were waiting for \"Train it\".");
    let waited = meh_testing::until(said, was_told).await;
    assert!(
        waited.contains(&format!(
            "finished. It runs on gpu-01. Its commits are here as devices/gpu-01/{name}."
        )),
        "{waited}"
    );
    std::fs::write(its.join("model"), "weights").unwrap();
    git(
        &its,
        "add model && git -c user.name=T -c user.email=t@example.com -c commit.gpgsign=false commit -qm model",
    );
    meh_testing::until(
        async || {
            let index = gateway.index();
            index.threads.get(&child).cloned()
        },
        |its| its.as_ref().is_some_and(|its| its.there.branch.is_some()),
    )
    .await;
    use_tool("thread_send", json!({"thread": name, "message": "Again"}))
        .await
        .unwrap();
    meh_testing::until(
        async || told(&here, parent),
        |told| told.matches("SubthreadFinished").count() == 2,
    )
    .await;
    let wakes = there.worker().local(child).unwrap().wakes;
    assert_eq!(wakes, 1, "nobody asked for that turn, on any device");
    git(&folder, &format!("merge -q devices/gpu-01/{name}"));
    assert!(folder.join("model").exists(), "its commits came back");
    let read: Value = serde_json::from_str(
        &use_tool("thread_read", json!({"thread": format!("meh/{name}")}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read["device"], "gpu-01", "{read}");
    assert!(
        read["changed_files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "model" && f["added"] == 1 && f["removed"] == 0),
        "{read}"
    );
    let list: Value =
        serde_json::from_str(&use_tool("thread_list", json!({})).await.unwrap()).unwrap();
    assert_eq!(list["threads"][0]["thread"], name, "{list}");
    assert_eq!(list["threads"][0]["title"], "Train it", "{list}");
    assert_eq!(list["threads"][0]["state"], "finished", "{list}");
    assert_eq!(list["threads"][0]["device"], "gpu-01", "{list}");
    let from = Some(Sender {
        thread: parent,
        title: "Parent".into(),
    });
    let is_from_the_parent = |event: &Event| matches!(&event.kind, EventKind::UserMessage { from: its, .. } if *its == from);
    let heard = there.worker().after(child, 0, 1000).unwrap();
    assert_eq!(
        heard
            .iter()
            .filter(|event| is_from_the_parent(event))
            .count(),
        2,
        "its task, and what it was told later"
    );
    let (thread, title) = (child, "Train it".to_owned());
    let said = here.worker().after(parent, 0, 1000).unwrap();
    let said: Vec<_> = said.into_iter().map(|event| event.kind).collect();
    let message = "Again".to_owned();
    assert!(said.contains(&EventKind::ThreadRead {
        thread,
        title: title.clone()
    }));
    assert!(said.contains(&EventKind::ThreadTold {
        thread,
        title,
        message,
        files: vec![],
    }));

    let choices = vec!["The small one".into(), "The big one".into()];
    let asked = "Which model?\n\nThe big one takes a day.".to_owned();
    let asks = there.worker().ask_user(child, asked.clone(), choices, None);
    asks.await.unwrap();
    let its_question = async || there.worker().summary(child).unwrap().question;
    let question = meh_testing::until(its_question, Option::is_some).await;
    let reads = async || use_tool("thread_read", json!({"thread": child})).await;
    let shows_it = |read: &Result<String, _>| {
        read.as_ref().is_ok_and(|raw| {
            serde_json::from_str::<Value>(raw)
                .ok()
                .is_some_and(|v| v["question"]["text"] == asked)
        })
    };
    let read: Value =
        serde_json::from_str(&meh_testing::until(reads, shows_it).await.unwrap()).unwrap();
    assert_eq!(read["question"]["choices"][1], "The big one", "{read}");
    use_tool("wait", wait.clone()).await.unwrap();
    let said = async || told(&here, parent);
    let points_to_it = |told: &String| told.contains("Its whole question is in thread_read");
    meh_testing::until(said, points_to_it).await;
    let answer = json!({"thread": child, "question": question, "answer": "The big one"});
    for _ in 0..2 {
        let answered: Value =
            serde_json::from_str(&use_tool("thread_answer", answer.clone()).await.unwrap())
                .unwrap();
        assert_eq!(answered["answered"], true, "{answered}");
    }
    let said = async || there.worker().last_message(child).unwrap().unwrap();
    let heard = |said: &String| said.contains("\"Parent\", not the person, answered");
    meh_testing::until(said, heard).await;

    there.worker().settled().await;
    assert!(there.worker().hold_turns());
    let once_more = json!({"thread": child, "message": "Once more"});
    let sent: Value =
        serde_json::from_str(&use_tool("thread_send", once_more).await.unwrap()).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    let waits: Value =
        serde_json::from_str(&use_tool("wait", wait.clone()).await.unwrap()).unwrap();
    assert_eq!(waits["next"], "end_turn", "{waits}");
    remote.app.ask(StopThread { thread: child }).await.unwrap();
    let its_note = |told: &String| told.contains("needs you.");
    meh_testing::until(async || told(&here, parent), its_note).await;
    let and_this = json!({"thread": child, "message": "And this"});
    let sent: Value =
        serde_json::from_str(&use_tool("thread_send", and_this).await.unwrap()).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    assert_eq!(sent["held_for_person"], true, "{sent}");
    assert!(
        sent["reason"]
            .as_str()
            .unwrap()
            .contains("stopped the thread"),
        "{sent}"
    );
    use_tool("wait", wait).await.unwrap();
    let is_told_again = |told: &String| told.matches("needs you.").count() == 2;
    meh_testing::until(async || told(&here, parent), is_told_again).await;
    there.worker().let_turns();
    remote.send(child, "Go on").await.unwrap();
    let said = async || there.worker().last_message(child).unwrap().unwrap();
    meh_testing::until(said, |said| {
        said.contains("And this") && said.contains("Go on")
    })
    .await;

    *remote.net.echoes.way.lock().unwrap() = Some("bedrock");
    there.look_for_accounts().await;
    let only_there = ProfileId::made_at(9);
    let add = Asks::Profile {
        id: only_there,
        harness: Harness::ClaudeCode,
        account: Account::on_device("bedrock"),
    };
    let name = Asks::Set(Change::Name {
        of: Named::Profile(only_there),
        name: "Work, Claude".into(),
    });
    change(&remote.app, [add, name]).await;
    let has_work = |all: &String| {
        serde_json::from_str::<Value>(all).ok().is_some_and(|v| {
            v["profiles"].as_array().is_some_and(|profiles| {
                profiles.iter().any(|p| {
                    p["name"] == "Work, Claude"
                        && p["agent"] == "Claude Code"
                        && p["devices"] == json!(["gpu-01"])
                        && p["quota"] == "Billed per use"
                        && p["models"][0]["id"] == "big-1"
                        && p["models"][0]["default"] == true
                        && p["models"][0]["default_effort"] == "high"
                })
            })
        })
    };
    let listed = async || use_tool("profile_list", json!({})).await.unwrap();
    let profiles: Value =
        serde_json::from_str(&meh_testing::until(listed, has_work).await).unwrap();
    assert!(
        profiles["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "Codex" && p["current"] == true),
        "{profiles}"
    );
    use_tool(
        "thread_start",
        json!({"prompt": "Check it", "on": "big", "profile": "Work, Claude"}),
    )
    .await
    .unwrap();
    let all = there.worker().all().unwrap();
    let mut all = all.into_iter().map(|(id, (_, summary))| (id, summary));
    let (helper, checks) = all.find(|(_, its)| its.profile == only_there).unwrap();
    assert_eq!(
        checks.choice,
        ModelChoice {
            model: "big-1".into(),
            effort: Some("high".into()),
        },
        "its profile's own, though only the other device can read them"
    );
    let is_over =
        |its: &meh_link::api::Listed| its.status.is_over() && its.summary.last_active_ms > 0;
    let listed = async || gateway.index().threads[&helper].clone();
    meh_testing::until(listed, is_over).await;
    let updates = |its: Value| use_tool("thread_update", its);
    let renamed: Value = serde_json::from_str(
        &updates(json!({"thread": helper, "title": "Checked"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        renamed,
        json!({"updated": true, "action": "renamed", "title": "Checked"})
    );
    let archives = json!({"thread": helper, "archive": true});
    for _ in 0..2 {
        let archived: Value =
            serde_json::from_str(&updates(archives.clone()).await.unwrap()).unwrap();
        assert_eq!(archived, json!({"updated": true, "action": "archived"}));
    }
    let events = there.worker().after(helper, 0, 1000).unwrap();
    let mut kinds = events.into_iter().map(|event| event.kind);
    let archived = kinds.rfind(|kind| matches!(kind, EventKind::Archived { .. }));
    let by = Some(Sender {
        thread: parent,
        title: "Parent".into(),
    });
    let why = Archived::ByThread;
    assert_eq!(archived, Some(EventKind::Archived { why, by }));
    let thread = helper;
    remote.app.ask(RestoreThread { thread }).await.unwrap();
    let refused = updates(archives).await.unwrap_err().to_string();
    assert!(refused.contains("the person restored it"), "{refused}");

    remote.link.abort();
    meh_testing::until(
        async || gateway.index().workers[&remote.worker].online,
        |online| !online,
    )
    .await;
    let archives = json!({"thread": child, "archive": true});
    let refused = updates(archives).await.unwrap_err().to_string();
    assert!(refused.contains("gpu-01 is off"), "{refused}");
    let late = json!({"thread": child, "message": "By the way"});
    let sent: Value = serde_json::from_str(&use_tool("thread_send", late).await.unwrap()).unwrap();
    assert_eq!(sent["sent"], true, "{sent}");
    assert_eq!(sent["queued"], true, "{sent}");
    assert_eq!(sent["device"], "gpu-01", "{sent}");
    let thread = parent;
    remote.app.ask(ArchiveThread { thread }).await.unwrap();
    let profiles = use_tool("profile_list", json!({})).await.unwrap();
    assert!(has_work(&profiles), "{profiles}");
    tokio::spawn(link::stay_linked(
        remote.client.clone(),
        there.clone(),
        Default::default(),
        |_| {},
    ));
    let is_archived = |summary: &Summary| summary.archived.is_some();
    meh_testing::until(async || there.worker().summary(child).unwrap(), is_archived).await;
    let listed = async || gateway.index().threads[&child].summary.clone();
    meh_testing::until(listed, is_archived).await;

    let held = async || gateway.index().held_messages[&child][0].why.clone();
    meh_testing::until(held, |why| *why == Some(meh_link::api::NotSent::Archived)).await;

    remote.app.ask(RestoreThread { thread }).await.unwrap();
    assert!(there.worker().summary(child).unwrap().archived.is_none());
    remote.app.ask(DeleteThread { thread }).await.unwrap();
    meh_testing::until(async || gateway.index().threads, BTreeMap::is_empty).await;
    let are_gone = async || {
        let (parents, childs) = (here.worker().summary(parent), there.worker().summary(child));
        parents.is_err() && childs.is_err()
    };
    meh_testing::until(are_gone, |are_gone| *are_gone).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_refuses_what_is_for_another_groups_projects() {
    let remote = remote().await;
    let (_, _) = remote.ready().await;
    let start = |on: Where| StartThread {
        id: ThreadId::made_at(1),
        on,
        project: remote.project,
        profile: remote.profile,
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        content: vec![Block::text("Hi")],
        parent: None,
        sender: None,
        title: None,
        notes: Default::default(),
        message: None,
        may_wait: false,
        habitat: None,
        prompt_source: None,
    };
    let refused = async |on: Where| {
        let result = remote.app.ask(start(on)).await;
        result.unwrap_err().to_string()
    };
    let work = || Some("Work".to_owned());
    let its = |group| {
        Asks::Set(Change::Group {
            of: Grouped::Profile(remote.profile),
            group,
        })
    };
    let told = async |op: Asks, is_there: fn(&State) -> bool| {
        change(&remote.app, [op]).await;
        meh_testing::until(async || remote.local_device.state(), is_there).await;
    };
    let own = Where::Computer { id: remote.worker };
    let direct = async || {
        let started = remote
            .local_device
            .start(start(own.clone()), None, None, None)
            .await;
        started.unwrap_err()
    };

    told(its(work()), |state| {
        state.profiles.values().any(|it| it.group.is_some())
    })
    .await;
    let why = "Codex is only for Work projects";
    assert_eq!(refused(Where::Anywhere).await, why);
    assert_eq!(direct().await, why.into());

    told(its(None), |state| {
        state.profiles.values().all(|it| it.group.is_none())
    })
    .await;
    let device = Asks::Set(Change::Group {
        of: Grouped::Device(remote.worker),
        group: work(),
    });
    told(device, |state| {
        state.devices.values().any(|it| it.group.is_some())
    })
    .await;
    let why = "gpu-01 is only for Work projects";
    assert_eq!(refused(own.clone()).await, why);
    assert_eq!(direct().await, why.into());

    let project = Asks::Set(Change::Group {
        of: Grouped::Project(remote.project),
        group: work(),
    });
    told(project, |state| {
        state.projects.values().any(|it| it.group.is_some())
    })
    .await;
    remote.app.ask(start(own.clone())).await.unwrap();
}

fn typed(remote: &Remote, id: ProfileId, key: &str) -> AddProfile {
    let from = ProfileSource::Key {
        device: remote.worker,
        harness: Harness::Codex,
        key: Hidden(key.into()),
    };
    let group = None;
    AddProfile { id, group, from }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_typed_once_works_on_every_computer() {
    let remote = remote().await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let kept = |word: &str| keeps(&remote.net.dir.join("atlas"), word);
    let id = ProfileId::made_at(1);
    let refused = remote.app.ask(typed(&remote, id, "sk-made-up")).await;
    assert_eq!(
        refused.unwrap_err().to_string(),
        "OpenAI says that key doesn't work"
    );
    let good = typed(&remote, id, "sk-good-4f2a");
    remote.app.ask(good).await.unwrap();
    let has = |worker: DeviceId| {
        move |index: &Index| {
            let info = index.workers.get(&worker);
            info.is_some_and(|info| info.online && info.agents.profiles.contains(&id))
        }
    };
    until(&mut news, &mut index, has(remote.worker)).await;
    assert!(kept("sk-good-4f2a"));

    let own = remote.net.own_local_device();
    until(&mut news, &mut index, has(own.own())).await;

    let group = |group: Option<&str>| {
        Asks::Set(Change::Group {
            of: Grouped::Device(own.own()),
            group: group.map(str::to_owned),
        })
    };
    let personal = Asks::Set(Change::Group {
        of: Grouped::Profile(id),
        group: Some("Personal".into()),
    });
    change(&remote.app, [group(Some("Work")), personal]).await;
    until(&mut news, &mut index, |index| !has(own.own())(index)).await;
    change(&remote.app, [group(None)]).await;
    until(&mut news, &mut index, has(own.own())).await;

    let connector = ConnectorId::made_at(1);
    let server = McpServer::Command {
        command: "docs".into(),
        args: vec![],
        secrets: vec!["TOKEN".to_owned()],
    };
    let docs = Asks::Connector {
        id: connector,
        name: "docs".into(),
        server,
    };
    change(&remote.app, [docs]).await;
    sets_key(&remote.app, connector, "TOKEN", "hush").await;
    assert!(kept("hush"));
    let thread = remote.start("Hello").await;
    meh_testing::until(
        async || {
            remote
                .local_device
                .mcp_server(thread, &ServerTarget::by_name("docs"))
                .map(drop)
        },
        Result::is_ok,
    )
    .await
    .unwrap();
    let setup = remote
        .local_device
        .mcp_server(thread, &ServerTarget::by_name("docs"))
        .unwrap();
    assert_eq!(setup.secrets["TOKEN"], "hush");

    for computer in ["gpu-01", "own"] {
        let written = Command::new("grep")
            .args(["-rlaE", "sk-good-4f2a|hush"])
            .arg(remote.net.dir.join(computer))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&written.stdout), "", "{computer}");
    }
    change(&remote.net.itself(), [Asks::RemoveProfile(id)]).await;
    change(&remote.app, [Asks::RemoveConnector(connector)]).await;
    assert!(!kept("sk-good-4f2a") && !kept("hush"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_device_forgets_the_keys_it_was_lent() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let id = ProfileId::made_at(1);
    let key = typed(&remote, id, "sk-good-4f2a");
    remote.app.ask(key).await.unwrap();
    until(&mut news, &mut index, |index| {
        index.workers[&remote.worker].agents.profiles.contains(&id)
    })
    .await;

    change(&remote.net.itself(), [Asks::RemoveDevice(remote.worker)]).await;
    meh_testing::until(
        async || remote.local_device.info().agents.profiles,
        |profiles| !profiles.contains(&id),
    )
    .await;
}

mod openai {
    use aws_lc_rs::{
        rand::SystemRandom,
        rsa::{KeyPair, KeySize},
        signature::{KeyPair as _, RSA_PKCS1_SHA256},
    };
    use axum::{Json, Router, extract::State, http::StatusCode, routing::get, routing::post};
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    pub type Fields = BTreeMap<String, String>;

    #[derive(Clone)]
    pub struct OpenAi {
        pub at: String,
        key: Arc<KeyPair>,
        strange: Arc<KeyPair>,
        pub how: Arc<Mutex<How>>,
    }

    #[derive(Default)]
    pub struct How {
        pub asked: Fields,
        pub subject: String,
        pub forged: bool,
        pub without_plan: bool,
        pub over: bool,
        pub lasts: u32,
        pub refresh: Option<String>,
        pub issued: u32,
        pub revoked: Vec<String>,
    }

    pub fn fields(text: &str) -> Fields {
        url::form_urlencoded::parse(text.as_bytes())
            .into_owned()
            .collect()
    }

    impl OpenAi {
        pub async fn start() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let key = || Arc::new(KeyPair::generate(KeySize::Rsa2048).unwrap());
            let how = How {
                subject: "person-1".into(),
                lasts: 600,
                ..How::default()
            };
            let openai = Self {
                at: format!("http://{}", listener.local_addr().unwrap()),
                key: key(),
                strange: key(),
                how: Arc::new(Mutex::new(how)),
            };
            let router = Router::new()
                .route("/.well-known/openid-configuration", get(discovery))
                .route("/keys", get(keys))
                .route("/token", post(token))
                .route("/revoke", post(revoke))
                .with_state(openai.clone());
            tokio::spawn(async move { axum::serve(listener, router).await });
            openai
        }

        pub fn approve(&self, url: &str) -> String {
            let (page, query) = url.split_once('?').unwrap();
            assert_eq!(page, format!("{}/authorize", self.at));
            let asked = fields(query);
            let back = format!(
                "{}?code=one-time&state={}&client_id=oaiapp_one",
                asked["redirect_uri"], asked["state"]
            );
            self.how.lock().unwrap().asked = asked;
            back
        }
    }

    async fn discovery(State(openai): State<OpenAi>) -> Json<Value> {
        let at = &openai.at;
        Json(
            json!({"issuer": at, "authorization_endpoint": format!("{at}/authorize"),
            "token_endpoint": format!("{at}/token"), "jwks_uri": format!("{at}/keys"),
            "revocation_endpoint": format!("{at}/revoke")}),
        )
    }

    async fn keys(State(openai): State<OpenAi>) -> Json<Value> {
        let der = openai.key.public_key().as_ref();
        let n = URL_SAFE_NO_PAD.encode(&der[9..265]);
        Json(json!({"keys": [{"kty": "RSA", "kid": "k1", "n": n, "e": "AQAB"}]}))
    }

    async fn token(State(openai): State<OpenAi>, body: String) -> (StatusCode, Json<Value>) {
        let no = |error: &str| (StatusCode::BAD_REQUEST, Json(json!({"error": error})));
        let sent = fields(&body);
        let mut how = openai.how.lock().unwrap();
        if sent["client_id"] != "oaiapp_one" || sent["resource"] != "https://api.openai.com/v1" {
            return no("invalid_client");
        }
        if sent["grant_type"] == "refresh_token" {
            if how.over || how.refresh.as_ref() != Some(&sent["refresh_token"]) {
                return no("invalid_grant");
            }
        } else {
            let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(&sent["code_verifier"]));
            if sent["code"] != "one-time"
                || proof != how.asked["code_challenge"]
                || sent["redirect_uri"] != how.asked["redirect_uri"]
            {
                return no("invalid_grant");
            }
        }
        how.issued += 1;
        let number = how.issued;
        how.refresh = Some(format!("refresh-{number}"));
        let exp = std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap()
            .as_secs()
            + 3600;
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let message = format!(
            "{}.{}",
            part(json!({"alg": "RS256", "kid": "k1"})),
            part(
                json!({"iss": openai.at, "aud": "oaiapp_one", "sub": how.subject,
                "email": "dana@acme.dev", "nonce": how.asked["nonce"], "exp": exp})
            )
        );
        let key = if how.forged {
            &openai.strange
        } else {
            &openai.key
        };
        let mut signature = vec![0; key.public_modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            message.as_bytes(),
            &mut signature,
        )
        .unwrap();
        let scope = if how.without_plan {
            "openid email"
        } else {
            "openid email chatgpt.tokens.use.direct"
        };
        let id_token = format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature));
        (
            StatusCode::OK,
            Json(
                json!({"access_token": format!("access-{number}"), "expires_in": how.lasts,
                "refresh_token": format!("refresh-{number}"), "id_token": id_token,
                "token_type": "Bearer", "scope": scope}),
            ),
        )
    }

    async fn revoke(State(openai): State<OpenAi>, body: String) {
        let token = fields(&body)["token"].clone();
        openai.how.lock().unwrap().revoked.push(token);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn chatgpt_is_signed_in_to_once_for_every_computer() {
    let openai = openai::OpenAi::start().await;
    let remote = remote_in(Net::with_openai(openai.at.clone()).await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (gateway, app) = (&remote.net.gateway, &remote.app);
    let redirect = "http://127.0.0.1:5000/auth/callback";
    let id = ProfileId::made_at(1);
    let starts = async |redirect: &str, profile| {
        let redirect = redirect.to_owned();
        app.ask(StartChatGptSignIn { redirect, profile }).await
    };
    let begin = async |again: Option<ProfileId>| starts(redirect, again).await.unwrap().url;
    let finish = async |back: String| {
        let finish = FinishChatGptSignIn {
            back: Hidden(back),
            device: remote.worker,
            profile: id,
            group: None,
        };
        app.ask(finish).await
    };
    let no = |result: Result<ProfileId, ClientError>| result.unwrap_err().to_string();

    let elsewhere = starts("http://evil.example/auth/callback", None);
    assert!(elsewhere.await.is_err());
    let back = openai.approve(&begin(None).await);
    let other = back.replace("state=", "state=x");
    assert!(no(finish(other).await).contains("another sign-in"));
    openai.how.lock().unwrap().forged = true;
    assert!(no(finish(back.clone()).await).contains("make sure"));
    assert!(
        no(finish(back).await).contains("isn't open"),
        "one try each"
    );
    {
        let mut how = openai.how.lock().unwrap();
        (how.forged, how.without_plan) = (false, true);
    }
    let back = openai.approve(&begin(None).await);
    assert!(no(finish(back).await).contains("isn't allowed to use your ChatGPT plan"));
    {
        let mut how = openai.how.lock().unwrap();
        (how.without_plan, how.issued) = (false, 0);
    }

    let url = begin(None).await;
    let back = openai.approve(&url);
    {
        let asked = &openai.how.lock().unwrap().asked;
        assert_eq!(asked["client_id"], "dynamic_agent_client");
        assert_eq!(asked["agent_name_hint"], "meh");
        assert!(asked["ext_agent_host_id"].starts_with("urn:ietf:params:oauth:jwk-thumbprint:"));
    }
    assert_eq!(finish(back).await.unwrap(), id);
    let expected = Account::ChatGpt {
        id: "oaiapp_one".into(),
        email: Some("dana@acme.dev".into()),
    };
    assert_eq!(gateway.index().state.profiles[&id].account, expected);

    let own = remote.net.own_local_device();
    let has = |worker: DeviceId, wanted: bool| {
        move |index: &Index| {
            let info = index.workers.get(&worker);
            info.is_some_and(|info| info.online && info.agents.profiles.contains(&id) == wanted)
        }
    };
    let both = |wanted: bool| {
        let (one, two) = (has(remote.worker, wanted), has(own.own(), wanted));
        move |index: &Index| one(index) && two(index)
    };
    until(&mut news, &mut index, both(true)).await;
    let lent = async |token: Option<&str>| {
        for local_device in [&remote.local_device, &own] {
            let its = async || local_device.token("codex-chatgpt-oaiapp_one");
            meh_testing::until(its, |its| its.as_deref() == token).await;
        }
    };
    lent(Some("access-2")).await;
    gateway.renew_sign_ins().await;
    let newest = openai.how.lock().unwrap().issued;
    lent(Some(&format!("access-{newest}"))).await;
    for computer in ["gpu-01", "own"] {
        let written = Command::new("grep")
            .args(["-rlaE", "access-[0-9]|refresh-[0-9]"])
            .arg(remote.net.dir.join(computer))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&written.stdout), "", "{computer}");
    }

    let atlas = remote.net.dir.join("atlas");
    assert!(keeps(&atlas, &format!("refresh-{newest}")) && !keeps(&atlas, "refresh-1"));
    openai.how.lock().unwrap().over = true;
    gateway.renew_sign_ins().await;
    until(&mut news, &mut index, both(false)).await;
    lent(None).await;
    {
        let mut how = openai.how.lock().unwrap();
        (how.over, how.lasts) = (false, 3600);
    }

    let sign_in_as = async |subject: &str| {
        let url = begin(Some(id)).await;
        let back = openai.approve(&url);
        let mut how = openai.how.lock().unwrap();
        assert_eq!(how.asked["client_id"], "oaiapp_one");
        assert_eq!(how.asked["login_hint"], "dana@acme.dev");
        assert!(how.asked.contains_key("id_token_hint"));
        how.subject = subject.to_owned();
        back
    };
    let back = sign_in_as("person-2").await;
    assert!(no(finish(back).await).contains("different ChatGPT account"));
    let back = sign_in_as("person-1").await;
    finish(back).await.unwrap();
    until(&mut news, &mut index, both(true)).await;

    let refresh = openai.how.lock().unwrap().refresh.clone().unwrap();
    change(&remote.net.itself(), [Asks::RemoveProfile(id)]).await;
    lent(None).await;
    meh_testing::until(
        async || openai.how.lock().unwrap().revoked.clone(),
        |revoked| revoked.contains(&refresh),
    )
    .await;
    let left = async || files_with(&atlas, "refresh-");
    meh_testing::until(left, Vec::is_empty).await;
}

mod tracker {
    use axum::{
        Json, Router,
        extract::{Request, State},
        http::{HeaderMap, StatusCode},
        middleware::{Next, from_fn_with_state},
        response::{IntoResponse, Response},
        routing::{get, post},
    };
    use serde_json::{Value, json};
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    use tokio::sync::Notify;

    #[derive(Default)]
    pub struct Seen {
        pub greeted: usize,
        pub calls: Vec<String>,
        pub sessions: Vec<String>,
        pub revoked: Vec<String>,
        pub refuses: bool,
        pub cant_revoke: bool,
        pub is_down: bool,
        pub repeats_the_token: bool,
        issued: usize,
        held: BTreeMap<&'static str, Held>,
    }

    #[derive(Clone, Default)]
    pub struct Held {
        arrived: Arc<Notify>,
        may_go_on: Arc<Notify>,
    }

    impl Held {
        pub async fn arrives(&self) {
            self.arrived.notified().await;
        }

        pub fn goes_on(&self) {
            self.may_go_on.notify_one();
        }
    }

    #[derive(Clone)]
    pub struct Tracker {
        pub at: String,
        pub seen: Arc<Mutex<Seen>>,
    }

    impl Tracker {
        pub async fn start() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = format!("http://{}", listener.local_addr().unwrap());
            let seen = Arc::default();
            let tracker = Self { at, seen };
            let router = Router::new()
                .route("/mcp", post(mcp))
                .route("/.well-known/oauth-protected-resource/mcp", get(resource))
                .route("/.well-known/oauth-authorization-server", get(issuer))
                .route("/register", post(register))
                .route("/token", post(token))
                .route("/revoke", post(revoke))
                .layer(from_fn_with_state(tracker.clone(), hold))
                .with_state(tracker.clone());
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            tracker
        }

        pub fn holds(&self, path: &'static str) -> Held {
            let held = Held::default();
            self.seen.lock().unwrap().held.insert(path, held.clone());
            held
        }
    }

    async fn hold(State(tracker): State<Tracker>, asked: Request, next: Next) -> Response {
        let held = tracker.seen.lock().unwrap().held.remove(asked.uri().path());
        if let Some(held) = held {
            held.arrived.notify_one();
            held.may_go_on.notified().await;
        }
        next.run(asked).await
    }

    async fn mcp(
        State(tracker): State<Tracker>,
        headers: HeaderMap,
        Json(asked): Json<Value>,
    ) -> Response {
        let token = headers.get("authorization").cloned();
        let Some(token) = token else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        let mut seen = tracker.seen.lock().unwrap();
        if seen.refuses {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if seen.is_down {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let result = match asked["method"].as_str().unwrap() {
            "tools/call" if seen.repeats_the_token => {
                let message = format!("no such issue for {}", token.to_str().unwrap());
                let error = json!({"code": -32000, "message": message});
                let refused = json!({"jsonrpc": "2.0", "id": asked["id"], "error": error});
                return Json(refused).into_response();
            }
            "initialize" => {
                seen.greeted += 1;
                let result = json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                    "serverInfo": {"name": "tracker", "version": "1"}});
                let session = [("mcp-session-id", format!("session-{}", seen.greeted))];
                let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
                return (session, Json(reply)).into_response();
            }
            "tools/list" => {
                json!({"tools": [{"name": "find", "inputSchema": {"type": "object"}}]})
            }
            "tools/call" => {
                seen.calls.push(token.to_str().unwrap().to_owned());
                let session = headers["mcp-session-id"].to_str().unwrap();
                seen.sessions.push(session.to_owned());
                json!({"content": [{"type": "text", "text": "found"}]})
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})).into_response()
    }

    async fn resource(State(tracker): State<Tracker>) -> Json<Value> {
        let at = &tracker.at;
        Json(json!({"resource": format!("{at}/mcp"), "authorization_servers": [at]}))
    }

    async fn issuer(State(tracker): State<Tracker>) -> Json<Value> {
        let at = &tracker.at;
        Json(json!({
            "issuer": at,
            "authorization_endpoint": format!("{at}/authorize"),
            "token_endpoint": format!("{at}/token"),
            "registration_endpoint": format!("{at}/register"),
            "revocation_endpoint": format!("{at}/revoke"),
            "code_challenge_methods_supported": ["S256"],
        }))
    }

    async fn register() -> (StatusCode, Json<Value>) {
        (StatusCode::CREATED, Json(json!({"client_id": "meh"})))
    }

    async fn token(State(tracker): State<Tracker>) -> Json<Value> {
        let mut seen = tracker.seen.lock().unwrap();
        seen.issued += 1;
        let number = seen.issued;
        let lasts = if number == 1 { 60 } else { 3600 };
        Json(
            json!({"access_token": format!("access-{number}"), "expires_in": lasts,
            "refresh_token": format!("refresh-{number}"), "token_type": "Bearer"}),
        )
    }

    async fn revoke(State(tracker): State<Tracker>, body: String) -> StatusCode {
        let fields = url::form_urlencoded::parse(body.as_bytes()).into_owned();
        let fields: BTreeMap<_, _> = fields.collect();
        let mut seen = tracker.seen.lock().unwrap();
        if seen.cant_revoke {
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        seen.revoked.push(fields["token"].clone());
        StatusCode::OK
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_install_on_the_same_device_is_turned_away() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let machine = Some("the same one".to_owned());
    remote
        .local_device
        .set_info(|info| info.machine.clone_from(&machine));
    until(&mut news, &mut index, |index| {
        index.workers[&remote.worker].machine == machine
    })
    .await;

    let code = remote.net.gateway.new_code().code.0.parse().unwrap();
    let join = async |machine: Option<String>, kind| {
        let introduction = Introduction {
            id: DeviceId::made_at(1),
            key: DeviceKey::generate().public(),
            name: "again".into(),
            kind,
        };
        let address = &remote.net.address;
        client::pair_machine(address, &code, false, introduction, machine).await
    };
    let refused = join(machine, DeviceKind::Computer).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "meh is already set up on this device, as gpu-01. If that's no longer true, remove gpu-01 \
         in the app first, under Settings, Devices"
    );
    let other = Some("another".to_owned());
    let joined = join(other, DeviceKind::Computer).await;
    assert!(joined.is_ok(), "the code still works");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_thats_set_up_again_gets_in_once_the_old_one_is_gone() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let machine = Some("the same one".to_owned());
    remote
        .local_device
        .set_info(|info| info.machine.clone_from(&machine));
    until(&mut news, &mut index, |index| {
        index.workers[&remote.worker].machine == machine
    })
    .await;
    remote.link.abort();
    until(&mut news, &mut index, |index| {
        !index.workers[&remote.worker].online
    })
    .await;

    let code = remote.net.gateway.new_code().code.0.parse().unwrap();
    let introduction = Introduction {
        id: DeviceId::made_at(1),
        key: DeviceKey::generate().public(),
        name: "gpu-01".into(),
        kind: DeviceKind::Computer,
    };
    let address = &remote.net.address;
    let joined = client::pair_machine(address, &code, false, introduction, machine).await;
    let (_, name) = joined.unwrap();
    assert_eq!(name.as_deref(), Some("gpu-01 2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_thats_set_up_again_goes_on_with_its_threads() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let threads = [remote.start("one").await, remote.start("two").await];
    let machine = Some("the same one".to_owned());
    let says = |info: &mut WorkerInfo| info.machine.clone_from(&machine);
    remote.local_device.set_info(says);
    until(&mut news, &mut index, |index| {
        index.workers[&remote.worker].machine == machine
    })
    .await;
    remote.link.abort();
    until(&mut news, &mut index, |index| {
        !index.workers[&remote.worker].online
    })
    .await;

    let again = remote.net.join("gpu-01", DeviceKind::Computer).await;
    let (old, new) = (remote.worker, again.paired().device);
    let replaces = ReplaceDevice { device: new, old };
    let refused = remote.app.ask(replaces).await.unwrap_err();
    let refused = refused.to_string();
    assert!(refused.contains("isn't the same computer"), "{refused}");
    let linked = link::stay_linked(
        again.clone(),
        remote.local_device.clone(),
        Default::default(),
        |_| {},
    );
    remote.link = tokio::spawn(linked);
    until(&mut news, &mut index, |index| {
        let its = index.workers.get(&new);
        its.is_some_and(|its| its.online && its.machine == machine)
    })
    .await;
    assert!(threads.iter().all(|id| index.threads[id].worker == old));

    let refused = remote.client.ask(replaces).await.unwrap_err();
    assert!(refused.to_string().contains("only a client"), "{refused}");
    for _ in 0..2 {
        remote.app.ask(replaces).await.unwrap();
    }
    until(&mut news, &mut index, |index| {
        assert!(threads.iter().all(|id| index.threads.contains_key(id)));
        let is_back = index.workers.get(&new).is_some_and(|its| its.online);
        is_back && !index.state.devices.contains_key(&old)
    })
    .await;
    assert!(threads.iter().all(|id| index.threads[id].worker == new));
    assert_eq!(index.state.devices[&new].name, "gpu-01");
    let out = remote.client.ask(GetIndex::OURS).await.unwrap_err();
    let is_out = matches!(
        &out,
        ClientError::Refused {
            code: ErrorCode::NotPaired,
            ..
        }
    );
    assert!(is_out, "{out:?}");

    let gateway = remote.net.gateway.clone();
    let is_linked = async || gateway.is_linked(new);
    meh_testing::until(is_linked, |is_linked| *is_linked).await;
    remote.send(threads[0], "Go on").await.unwrap();
    assert_eq!(gateway.index().threads.len(), threads.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_message_brings_its_agent_to_the_device() {
    let remote = remote_in(Net::new().await).await;
    remote.ready().await;
    *remote.net.echoes.agents.lock().unwrap() = Some(install::Agents::default());
    remote.local_device.use_agent(Harness::Codex, false);
    assert!(!remote.local_device.used_agents().contains(&Harness::Codex));
    remote.start("One").await;
    assert!(remote.local_device.used_agents().contains(&Harness::Codex));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_runs_no_threads_takes_no_messages() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("One").await;
    let id = remote.worker;
    change(
        &remote.app,
        [Asks::Set(Change::DeviceThreads {
            device: id,
            on: false,
        })],
    )
    .await;
    until(&mut news, &mut index, |index| {
        index.state.devices[&id].no_threads
    })
    .await;
    meh_testing::until(
        async || remote.local_device.state().devices[&id].clone(),
        |device| device.no_threads,
    )
    .await;
    assert!(remote.local_device.used_agents().is_empty());
    let refused = remote.send(thread, "more").await.unwrap_err().to_string();
    assert!(
        refused.starts_with("gpu-01 doesn't run threads any more"),
        "{refused}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_follows_the_limit_you_set_and_says_so() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let (id, usual) = (remote.worker, remote.local_device.worker().most_turns());
    remote.local_device.set_load(SystemLoad::default());
    tokio::spawn(remote.local_device.clone().follow_room());
    for (most, expected) in [(Some(3), 3), (None, usual)] {
        change(
            &remote.app,
            [Asks::Set(Change::DeviceTurns { device: id, most })],
        )
        .await;
        until(&mut news, &mut index, |index| {
            let load = index.loads.get(&id);
            load.is_some_and(|load| load.most_turns == expected)
        })
        .await;
        assert_eq!(index.state.devices[&id].most_turns, most);
        assert_eq!(remote.local_device.worker().most_turns(), expected);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_sign_in_leaves_the_device_until_you_sign_in_again() {
    let remote = remote_in(Net::new().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (local_device, profile) = (&remote.local_device, remote.profile);
    let is_here = |index: &Index| {
        index.workers[&remote.worker]
            .agents
            .profiles
            .contains(&profile)
    };
    assert!(is_here(&index));

    local_device.sign_in_changed(profile, false);
    until(&mut news, &mut index, |index| !is_here(index)).await;
    let found = local_device.look_for_accounts().await;
    assert!(found.is_empty(), "what the agent says isn't enough");
    assert!(!local_device.info().agents.profiles.contains(&profile));

    let again = SignInToAgent {
        profile,
        device: remote.worker,
        harness: Harness::Codex,
        group: None,
        habitat: None,
    };
    remote.app.ask(again).await.unwrap();
    let is_done = |index: &Index| {
        let its = index.agent_sign_ins.get(&profile);
        its.is_some_and(|its| its.is == AgentSignInIs::Done { profile })
    };
    until(&mut news, &mut index, |index| {
        is_done(index) && is_here(index)
    })
    .await;
    assert_eq!(local_device.look_for_accounts().await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_agent_already_uses_on_a_device_is_an_account_too() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let (local_device, echoes) = (&remote.local_device, &remote.net.echoes);
    let plan = local_device.look_for_accounts().await;
    assert_eq!(plan.len(), 1, "only the plan: {plan:?}");

    *echoes.way.lock().unwrap() = Some("bedrock");
    let found = local_device.look_for_accounts().await;
    let account = Account::on_device("bedrock");
    let both: Vec<_> = found.iter().map(|its| its.account.clone()).collect();
    assert_eq!(both, [plan[0].account.clone(), account.clone()]);

    let id = ProfileId::made_at(9);
    let harness = Harness::ClaudeCode;
    let profile = Asks::Profile {
        id,
        harness,
        account,
    };
    change(&remote.app, [profile]).await;
    let is_here = |index: &Index| index.workers[&remote.worker].agents.profiles.contains(&id);
    until(&mut news, &mut index, is_here).await;
    let info = &index.workers[&remote.worker];
    assert!(
        info.agents.profiles.contains(&remote.profile),
        "the plan stays"
    );
    assert!(
        !info.agents.sign_outs.contains_key(&id),
        "meh didn't sign it in"
    );

    local_device.sign_in_changed(id, false);
    until(&mut news, &mut index, |index| !is_here(index)).await;
    local_device.look_for_accounts().await;
    until(&mut news, &mut index, is_here).await;

    *echoes.way.lock().unwrap() = None;
    assert_eq!(local_device.look_for_accounts().await, plan);
    until(&mut news, &mut index, |index| !is_here(index)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_platform_is_a_sign_in_of_the_device_it_was_tried_on() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let id = ProfileId::made_at(9);
    let tries = async |project: &str| {
        let from = ProfileSource::Cloud {
            device: remote.worker,
            project: project.to_owned(),
            location: "global".to_owned(),
        };
        let group = None;
        remote.app.ask(AddProfile { id, group, from }).await
    };
    let refused = tries("not-yours").await.unwrap_err().to_string();
    assert!(refused.contains("permission denied"), "{refused}");
    assert!(refused.contains("gcloud auth application-default login"));
    tries("acme-1").await.unwrap();
    assert!(
        !remote.net.gateway.index().state.profiles[&id]
            .account
            .is_shared()
    );
    let is_here = |index: &Index| index.workers[&remote.worker].agents.profiles.contains(&id);
    until(&mut news, &mut index, is_here).await;
    let sign_outs = &index.workers[&remote.worker].agents.sign_outs;
    assert!(!sign_outs.contains_key(&id), "that would sign out gcloud");
    let found = remote.local_device.look_for_accounts().await;
    assert_eq!(found.len(), 2, "it's still there after a look: {found:?}");
}

pub async fn mehs(
    local_device: &LocalDevice,
    thread: ThreadId,
    tool: &str,
    arguments: serde_json::Value,
) -> Result<String, String> {
    let tools = Tools::new();
    tools.connect(local_device.clone());
    let answer = tools.run(thread, tool, arguments).await;
    answer.map_err(|problem| problem.to_string())
}

async fn sign_in_to(app: &Client, id: ConnectorId) {
    let back = start_signing_in_to(app, id).await.unwrap();
    finish_signing_in_to(app, id, &back).await.unwrap();
}

async fn start_signing_in_to(app: &Client, id: ConnectorId) -> Result<String, ClientError> {
    let begun = app.ask(connectors::StartSignIn {
        connector: id.into(),
        redirect: "http://127.0.0.1:5000/auth/callback".into(),
    });
    let url = url::Url::parse(&begun.await?.url).unwrap();
    let state = url.query_pairs().find(|(name, _)| name == "state");
    let state = state.unwrap().1;
    Ok(format!(
        "http://127.0.0.1:5000/auth/callback?code=the-code&state={state}"
    ))
}

async fn finish_signing_in_to(
    app: &Client,
    id: ConnectorId,
    back: &str,
) -> Result<(), ClientError> {
    let (connector, back) = (id.into(), Hidden(back.to_owned()));
    app.ask(connectors::FinishSignIn { connector, back }).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connector_is_still_signed_in_to_after_the_gateway_restarts() {
    let tracker = tracker::Tracker::start().await;
    let remote = remote_in(Net::new().await).await;
    remote.net.works();
    let (gateway, app) = (&remote.net.gateway, &remote.app);
    let id = ConnectorId::made_at(1);
    let server = McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    };
    let name = "Tracker".to_owned();
    change(app, [Asks::Connector { id, name, server }]).await;
    sign_in_to(app, id).await;
    let before = gateway.index().sign_ins;
    assert!(before.get(&id).is_some_and(|its| !its.is_over));

    let (own, key) = (gateway.id(), gateway.key().clone());
    let again = Gateway::open(gateway.folder(), own, key, "atlas").unwrap();
    assert_eq!(again.index().sign_ins, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connector_is_signed_in_to_once_and_shared_by_every_thread() {
    let tracker = tracker::Tracker::start().await;
    let remote = remote_in(Net::new().await).await;
    remote.net.works();
    let (mut news, mut index) = remote.ready().await;
    let (gateway, app, local_device) = (&remote.net.gateway, &remote.app, &remote.local_device);
    let id = ConnectorId::made_at(1);
    let server = McpServer::Http {
        url: format!("{}/mcp", tracker.at),
        secrets: Default::default(),
        sign_in: true,
    };
    let name = "Tracker".to_owned();
    change(app, [Asks::Connector { id, name, server }]).await;

    sign_in_to(app, id).await;
    until(&mut news, &mut index, |index| {
        index.sign_ins.get(&id).is_some_and(|its| !its.is_over)
    })
    .await;

    let tried = async |connector: ConnectorId| {
        app.ask(TryConnector {
            connector: connector.into(),
        })
        .await
        .unwrap()
    };
    assert_eq!(tried(id).await.trouble, []);
    until(&mut news, &mut index, |index| {
        index.connector_tools.contains_key(&id)
    })
    .await;
    let described = app
        .ask(GetConnectorTools {
            connector: id.into(),
        })
        .await
        .unwrap();
    let names: Vec<_> = described.tools.iter().map(|tool| &tool.name).collect();
    assert_eq!(names, ["find"]);
    let greeted = || tracker.seen.lock().unwrap().greeted;
    let by_looking = greeted();

    let threads = [remote.start("One").await, remote.start("Two").await];
    meh_testing::until(
        async || {
            local_device
                .mcp_server(threads[0], &ServerTarget::by_name("Tracker"))
                .map(drop)
        },
        Result::is_ok,
    )
    .await
    .unwrap();
    let ask = async |thread, method: &str| {
        let params = json!({"name": "tracker_find", "arguments": {}});
        let asked = local_device.mcp_proxy().handle_agent_request(
            local_device,
            thread,
            CONNECTORS,
            method,
            params,
        );
        asked.await.unwrap()
    };
    for thread in threads {
        assert_eq!(
            ask(thread, "initialize").await["serverInfo"]["name"],
            CONNECTORS
        );
        assert_eq!(
            ask(thread, "tools/list").await["tools"][0]["name"],
            "tracker_find"
        );
    }
    assert_eq!(greeted(), by_looking, "what it has is known already");
    for thread in threads {
        ask(thread, "tools/call").await;
    }
    assert_eq!(greeted(), by_looking + 1, "both threads use one connection");

    gateway.renew_sign_ins().await;
    let token = async || {
        local_device
            .mcp_server(threads[0], &ServerTarget::by_name("Tracker"))
            .unwrap()
            .token
            .map(|token| token.value)
    };
    meh_testing::until(token, |token| token.as_deref() == Some("access-2")).await;
    ask(threads[0], "tools/call").await;
    let calls = tracker.seen.lock().unwrap().calls.clone();
    assert_eq!(
        calls,
        ["Bearer access-1", "Bearer access-1", "Bearer access-2"]
    );
    assert_eq!(
        greeted(),
        by_looking + 1,
        "a renewed sign-in keeps the connection"
    );
    sign_in_to(app, id).await;
    meh_testing::until(token, |token| token.as_deref() == Some("access-3")).await;
    ask(threads[0], "tools/call").await;
    let (calls, sessions) = {
        let seen = tracker.seen.lock().unwrap();
        (seen.calls.clone(), seen.sessions.clone())
    };
    assert_eq!(calls[3], "Bearer access-3");
    assert_eq!(sessions[..3], [&*sessions[0]; 3]);
    assert_ne!(sessions[3], sessions[0], "it may be somebody else's");
    tracker.seen.lock().unwrap().refuses = true;
    let refused =
        "it says you aren't allowed in. Try again, or sign in again in Settings, under Connectors";
    let calls = async || {
        let params = json!({"name": "tracker_find", "arguments": {}});
        let mcp_proxy = local_device.mcp_proxy();
        let asked = mcp_proxy.handle_agent_request(
            local_device,
            threads[0],
            CONNECTORS,
            "tools/call",
            params,
        );
        asked.await
    };
    let shown = || gateway.index().connectors[&id].clone();
    let asks_for_a_sign_in = || shown().can.contains(&connectors::Act::SignIn);
    let refuses = async || {
        assert_eq!(calls().await.unwrap_err().message, refused);
        asks_for_a_sign_in()
    };
    meh_testing::until(refuses, |asks| *asks).await;
    let events = local_device.worker().after(threads[0], 0, 100).unwrap();
    let lines = events.into_iter().filter_map(|event| match event.kind {
        EventKind::Note { text, .. } if text.contains(refused) => Some(text),
        _ => None,
    });
    assert_eq!(lines.collect::<Vec<_>>(), [""; 0], "the bell says it");
    let is_in_the_bell = |index: &Index| {
        let to = SignInTo::Connector {
            connector: id.into(),
        };
        index.todos.iter().any(|its| its.what == What::SignIn(to))
    };
    meh_testing::until(async || is_in_the_bell(&gateway.index()), |is| *is).await;
    assert_eq!(shown().trouble, []);
    assert_eq!(tried(id).await.trouble, []);
    tracker.seen.lock().unwrap().refuses = false;
    calls().await.unwrap();
    meh_testing::until(async || asks_for_a_sign_in(), |asks| !asks).await;
    let there = gateway.index().workers[&remote.worker].connectors.clone();
    assert!(there.heard.is_empty(), "it's between the two of them");

    let missing = ConnectorId::made_at(99);
    let server = McpServer::Command {
        command: "no-such-program".into(),
        args: vec![],
        secrets: vec![],
    };
    let op = Asks::Connector {
        id: missing,
        name: "Missing".into(),
        server,
    };
    change(app, [op]).await;
    assert!(!tried(missing).await.trouble.is_empty());
    until(&mut news, &mut index, |index| {
        let used = index.workers.get(&remote.worker);
        let used = used.and_then(|info| info.connectors.used.get(&missing));
        used.is_some_and(|used| used.lacks_its_program && !used.was_refused)
    })
    .await;

    let written = Command::new("grep")
        .args(["-rlaE", "access-[0-9]|refresh-[0-9]"])
        .arg(remote.net.dir.join("gpu-01"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&written.stdout), "");

    change(
        app,
        [Asks::Set(Change::UseIn {
            whose: id.into(),
            from: ProjectScope::default(),
            used_in: LegacyScope::Group("Work".to_owned()).into(),
        })],
    )
    .await;
    meh_testing::until(
        async || {
            local_device
                .mcp_server(threads[0], &ServerTarget::by_name("Tracker"))
                .map(drop)
        },
        Result::is_err,
    )
    .await
    .unwrap_err();
    change(app, [Asks::RemoveConnector(id)]).await;
    meh_testing::until(
        async || tracker.seen.lock().unwrap().revoked.clone(),
        |revoked| revoked.len() == 2,
    )
    .await;
    let revoked = tracker.seen.lock().unwrap().revoked.clone();
    let both = ["refresh-2", "refresh-4"];
    assert_eq!(revoked, both, "being refused renewed it once");
    let atlas = remote.net.dir.join("atlas");
    let left = async || files_with(&atlas, "refresh-");
    meh_testing::until(left, Vec::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_set_up_for_the_agents_is_imported_with_its_secrets() {
    let remote = remote_in(Net::new().await).await;
    let (mut news, mut index) = remote.ready().await;
    let app = &remote.app;
    let settings = json!({"mcpServers": {"notes-in-a-test": {
        "command": "notes", "args": ["--quiet"], "env": {"TOKEN": "imported-hush"},
    }}});
    let file = remote.net.dir.join("repo/.mcp.json");
    std::fs::write(file, settings.to_string()).unwrap();

    let id = ConnectorId::made_at(1);
    let offers = app
        .ask(connectors::GetOffers {
            look: true,
            used_in: ProjectScope::default(),
        })
        .await
        .unwrap();
    let sent = serde_json::to_string(&offers).unwrap();
    assert!(!sent.contains("hush"), "an app never gets it");
    let mut offers = offers.offers.into_iter();
    let offer = offers.find(|its| its.name == "notes-in-a-test").unwrap();
    assert_eq!(offer.is_for, Some(LegacyScope::Project(remote.project)));
    let kept = || keeps(&remote.net.dir.join("atlas"), "imported-hush");
    assert!(!kept(), "nobody added it yet");
    let from = connectors::AddFrom::Offer {
        offer: offer.id,
        place: None,
    };
    let add = connectors::AddConnector {
        connector: id,
        from,
        used_in: ProjectScope::default(),
        key: None,
        agreed: true,
    };
    app.ask(add).await.unwrap();
    until(&mut news, &mut index, |index| {
        index.state.connectors.contains_key(&id)
    })
    .await;
    assert!(kept());
    let has_keys = |index: &Index| {
        let its = index.connectors.get(&id);
        its.is_some_and(|its| matches!(its.way_in, WayIn::Keys { .. }))
    };
    until(&mut news, &mut index, has_keys).await;
    let WayIn::Keys { each } = &index.connectors[&id].way_in else {
        panic!("it has a key")
    };
    let key = &each[0];
    assert_eq!(key.from.as_deref(), Some(".mcp.json"));
    assert_eq!(key.on, Some(remote.worker));
    assert!(key.since_ms.is_some());
    let thread = remote.start("Hello").await;
    meh_testing::until(
        async || {
            remote
                .local_device
                .mcp_server(thread, &ServerTarget::by_name("notes-in-a-test"))
                .map(drop)
        },
        Result::is_ok,
    )
    .await
    .unwrap();
    let setup = remote
        .local_device
        .mcp_server(thread, &ServerTarget::by_name("notes-in-a-test"))
        .unwrap();
    assert_eq!(setup.secrets["TOKEN"], "imported-hush");

    change(app, [Asks::RemoveConnector(id)]).await;
    assert!(!kept());
}

async fn moved_to_a_new_gateway(remote: &Remote, name: &str) -> (Net, Client, Client) {
    remote.link.abort();
    let new = Net::new().await;
    let app = new.join("laptop", DeviceKind::App).await;
    let client = new.join(name, DeviceKind::Computer).await;
    (new, app, client)
}

fn link_to(client: &Client, local_device: &LocalDevice) -> JoinHandle<Moved> {
    tokio::spawn(link::stay_linked(
        client.clone(),
        local_device.clone(),
        Default::default(),
        |_| {},
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_come_to_a_new_gateway_with_their_project() {
    let remote = remote_of(Net::new().await, Some(API.into())).await;
    let (mut news, mut index) = remote.ready().await;
    let (of, name) = (Named::Project(remote.project), "The API".into());
    let named = Asks::Set(Change::Name { of, name });
    change(&remote.app, [named]).await;
    let thread = remote.start("one").await;
    let idle = |index: &Index| {
        let its = index.threads.get(&thread);
        its.is_some_and(|its| its.summary.mark() == Mark::Idle)
            && index.state.projects[&remote.project].remote.is_some()
    };
    until(&mut news, &mut index, idle).await;

    let (_new, app, client) = moved_to_a_new_gateway(&remote, "gpu-01").await;
    let link = link_to(&client, &remote.local_device);
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    let here = |index: &Index| {
        index.threads.contains_key(&thread) && index.state.projects.contains_key(&remote.project)
    };
    until(&mut news, &mut index, here).await;
    let project = &index.state.projects[&remote.project];
    assert_eq!(project.name, "The API");
    assert_eq!(project.remote.as_deref(), Some(API));
    assert_eq!(index.threads[&thread].project, remote.project);

    change(&app, [Asks::RemoveProject(remote.project)]).await;
    link.abort();
    let online = |index: &Index| index.workers[&client.paired().device].online;
    until(&mut news, &mut index, |index| !online(index)).await;
    let gone = |index: &Index| !index.state.projects.contains_key(&remote.project);
    assert!(gone(&index));
    let _link = link_to(&client, &remote.local_device);
    until(&mut news, &mut index, online).await;
    let index: Index = app.ask(GetIndex::OURS).await.unwrap();
    assert!(gone(&index), "a removed project stays removed");
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_join_the_project_a_new_gateway_has_for_the_same_repository() {
    let remote = remote_of(Net::new().await, Some(API.into())).await;
    let (mut news, mut index) = remote.ready().await;
    let thread = remote.start("one").await;
    let idle = |index: &Index| {
        let its = index.threads.get(&thread);
        its.is_some_and(|its| its.summary.mark() == Mark::Idle)
            && index.state.projects[&remote.project].remote.is_some()
    };
    until(&mut news, &mut index, idle).await;

    let (_new, app, client) = moved_to_a_new_gateway(&remote, "gpu-01").await;
    let theirs = ProjectId::made_at(2);
    let ops = [Asks::Cloned {
        id: theirs,
        name: "backend".into(),
        remote: "git@github.com:acme/api.git".into(),
    }];
    change(&app, ops).await;
    let _link = link_to(&client, &remote.local_device);
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    let moved = |index: &Index| {
        let its = index.threads.get(&thread);
        let info = index.workers.values().find(|info| info.online);
        its.is_some_and(|its| its.project == theirs)
            && info.is_some_and(|info| info.projects.has.contains(&theirs))
    };
    until(&mut news, &mut index, moved).await;
    assert!(!index.state.projects.contains_key(&remote.project));
    assert_eq!(
        remote.local_device.worker().project(thread).unwrap(),
        theirs
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_only_looks_on_is_notified_too() {
    let remote = remote().await;
    let (mut news, _) = remote.ready().await;
    let looks_on = remote.net.join("desktop", DeviceKind::App).await;
    let mut its = looks_on.follow(FollowNews::OURS).await.unwrap();
    drop(news.next().await);
    drop(news);
    let thread = remote.start("one").await;
    remote
        .local_device
        .worker()
        .ask_user(thread, "Which?".into(), vec![], None)
        .await
        .unwrap();
    let heard = soon(async {
        loop {
            if let News::Alert { thread, .. } = its.next().await.unwrap() {
                return thread;
            }
        }
    });
    assert_eq!(heard.await, thread);
}

fn refusal<T: std::fmt::Debug>(result: Result<T, ClientError>) -> String {
    match result.unwrap_err() {
        ClientError::Refused {
            code: ErrorCode::Refused,
            message,
        } => message,
        other => panic!("{other}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_remove_the_gateway() {
    let net = Net::new().await;
    let own = net.gateway.id();
    for (kind, words) in [
        (DeviceKind::App, "your gateway"),
        (DeviceKind::Script, "your gateway"),
        (DeviceKind::Computer, "only a client"),
    ] {
        let member = net.join("one", kind).await;
        let why = refusal(Asks::RemoveDevice(own).by(&member).await);
        assert!(why.contains(words), "{why}");
    }
    assert!(net.gateway.index().state.devices.contains_key(&own));
}

#[tokio::test(flavor = "multi_thread")]
async fn only_workers_are_lent_keys() {
    let net = Net::new().await;
    for kind in [DeviceKind::App, DeviceKind::Script] {
        let client = net.join("one", kind).await;
        let refused = client.stream::<Value>("/link/orders").await.err();
        assert!(
            matches!(
                refused,
                Some(ClientError::Refused {
                    code: ErrorCode::Refused,
                    ..
                })
            ),
            "{kind:?}"
        );
    }
    let worker = net.join("two", DeviceKind::Computer).await;
    assert!(worker.stream::<Value>("/link/orders").await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_cant_add_a_device() {
    let net = Net::new().await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let typed = TypeCode {
        code: Hidden("K7Q4M2".into()),
        device: None,
    };
    let made = worker.ask(MakeCode::default()).await.map(drop);
    for refused in [made, worker.ask(typed).await] {
        let why = refusal(refused);
        assert!(why.contains("only a client"), "{why}");
    }
    assert_eq!(net.gateway.index().state.devices.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_device_cant_use_a_code_it_asked_for() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let made = app.ask(MakeCode::default()).await.unwrap();
    change(&net.itself(), [Asks::RemoveDevice(app.paired().device)]).await;
    let introduction = Introduction {
        id: DeviceId::made_at(1),
        key: DeviceKey::generate().public(),
        name: "laptop".into(),
        kind: DeviceKind::App,
    };
    let code = made.code.0.parse().unwrap();
    let again = client::pair(&net.address, &code, introduction).await;
    assert!(again.is_err());
    assert_eq!(net.gateway.index().state.devices.len(), 1);
}

fn just_now(pr: &PrDetail) -> Cached<PrDetail> {
    Cached {
        is: pr.clone(),
        as_of_ms: ages::now_ms(),
        trouble: None,
    }
}

async fn looks_after(minutes: u64, local_device: &LocalDevice, thread: ThreadId, pr: &PrDetail) {
    let pr = Cached {
        as_of_ms: ages::now_ms() + minutes * 60_000,
        ..just_now(pr)
    };
    let looked_for = [(thread, vec![])].into();
    let pr = Box::new(pr);
    local_device
        .take_prs(&[HeardPr { pr, looked_for }])
        .await
        .unwrap();
}

fn pull_request(test: CheckState) -> PrDetail {
    PrDetail {
        node: String::new(),
        number: 482,
        url: "https://github.com/acme/api/pull/482".into(),
        title: "Fix it".into(),
        branch: "meh/fix-it".into(),
        state: PrState::Open,
        checks: vec![Check {
            name: "test".into(),
            state: test,
            url: None,
            took_ms: None,
            was_cancelled: false,
        }],
        reviews: vec![],
        comments: vec![],
        mergeable: Mergeable::Yes,
        changes_requested: false,
        size: None,
        yours: true,
        head: "a".repeat(40),
        merges_by: MergeMethod::Merge,
        from: "acme/api".into(),
        merging: Merging::default(),
    }
}

fn asking_for_changes(author: &str) -> PrDetail {
    let review = Review {
        id: author.into(),
        author: author.into(),
        verdict: Verdict::ChangesRequested,
        body: String::new(),
    };
    PrDetail {
        reviews: vec![review],
        changes_requested: true,
        ..pull_request(CheckState::Passed)
    }
}

async fn alerted(news: &mut Stream<News>) -> String {
    soon(async {
        loop {
            if let News::Alert { why, text, .. } = news.next().await.unwrap()
                && why != Why::Finished
            {
                return text;
            }
        }
    })
    .await
}

impl Remote {
    async fn idle_with_a_pull_request(&self) -> ThreadId {
        let thread = self.start("one").await;
        self.idle_after(thread, 0).await;
        let pr = pull_request(CheckState::Passed);
        self.local_device
            .take_pr(thread, &just_now(&pr))
            .await
            .unwrap();
        thread
    }

    #[track_caller]
    fn idle_after(&self, thread: ThreadId, wakes: u32) -> impl Future<Output = ()> {
        let worker = self.local_device.worker();
        let woken = move || worker.local(thread).unwrap().wakes;
        let is_woken = meh_testing::until(async move || woken(), move |woken| *woken >= wakes);
        let is_settled = settled(worker);
        async move {
            is_woken.await;
            is_settled.await;
            let summary = worker.summary(thread).unwrap();
            assert!(!summary.now().is_running(), "{summary:?}");
            assert_eq!(woken(), wakes);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_hears_that_its_device_cant_reach_the_gateway() {
    let remote = remote().await;
    let (_, _) = remote.ready().await;
    let thread = remote.idle_with_a_pull_request().await;
    remote.link.abort();
    let refused = soon(
        remote
            .local_device
            .read_pr(thread, pull_request(CheckState::Passed).id().unwrap()),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.kind, RpcErrorKind::Unreachable);
    let refused = CliError::from(refused);
    assert_eq!(refused.text, "meh can't reach its gateway right now");
    assert_eq!(refused.exit, ExitCode::Unreachable);
}

#[tokio::test(flavor = "multi_thread")]
async fn you_hear_of_requested_changes_unless_the_agent_waits_for_a_review() {
    let remote = remote().await;
    let (mut news, _) = remote.ready().await;
    let thread = remote.idle_with_a_pull_request().await;
    let hear = async |author| {
        let pr = asking_for_changes(author);
        remote
            .local_device
            .take_pr(thread, &just_now(&pr))
            .await
            .unwrap();
    };
    hear("maria").await;
    assert_eq!(alerted(&mut news).await, "maria asked for changes on #482.");

    let wait = Wait {
        id: WaitId::made_at(1),
        what: Awaited::Review { pr: None },
        text: "a review of #482".into(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    let worker = remote.local_device.worker();
    worker.wait(thread, wait.clone()).await.unwrap();
    remote.idle_after(thread, 1).await;
    assert_eq!(worker.summary(thread).unwrap().waits, []);

    let again = Wait {
        id: WaitId::made_at(2),
        ..wait
    };
    worker.wait(thread, again).await.unwrap();
    hear("jo").await;
    assert_eq!(worker.summary(thread).unwrap().waits, []);
    remote.idle_after(thread, 2).await;
    hear("sam").await;
    assert_eq!(alerted(&mut news).await, "sam asked for changes on #482.");
}

#[tokio::test(flavor = "multi_thread")]
async fn you_hear_of_failed_checks_once_the_agent_gives_up() {
    let remote = remote().await;
    remote.net.works();
    let (mut news, _) = remote.ready().await;
    turns_auto_fix_on(&remote.app, &remote.local_device).await;
    let thread = remote.idle_with_a_pull_request().await;
    let (local_device, worker) = (&remote.local_device, remote.local_device.worker());
    let looks = Cell::new(0);
    let look = async |commit: &str, checks| {
        looks.set(looks.get() + 1);
        let pr = PrDetail {
            head: commit.to_owned(),
            ..pull_request(checks)
        };
        looks_after(4 * looks.get(), local_device, thread, &pr).await;
    };
    let still_fails = "Checks still fail on #482: test.";
    let folder = worker.habitat(thread).unwrap().runs_in();
    let push = || {
        git(&folder, "commit --quiet --allow-empty -m more");
        git(&folder, "update-ref refs/remotes/origin/meh/fix-it HEAD");
        git(&folder, "rev-parse HEAD")
    };
    let fail = async |commit: &str| {
        for state in [CheckState::Running, CheckState::Failed, CheckState::Failed] {
            look(commit, state).await;
        }
    };

    let first = push();
    fail(&first).await;
    remote.idle_after(thread, 1).await;
    look(&first, CheckState::Failed).await;
    assert_eq!(alerted(&mut news).await, still_fails);

    let fix = push();
    fail(&first).await;
    fail(&fix).await;
    remote.idle_after(thread, 2).await;
    look(&fix, CheckState::Failed).await;
    assert_eq!(alerted(&mut news).await, still_fails);
    for _ in 0..3 {
        fail(&fix).await;
        remote.idle_after(thread, 2).await;
        look(&fix, CheckState::Failed).await;
    }
    let asks = worker.ask_user(thread, "Which?".into(), vec![], None);
    asks.await.unwrap();
    let next = alerted(&mut news).await;
    assert!(next.contains("Which?"), "told twice: {next}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_follows_its_pull_request_even_without_news() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.idle_with_a_pull_request().await;
    let worker = remote.local_device.worker();
    let notes = || {
        let log = worker.after(thread, 0, 100).unwrap().into_iter();
        let note = |event: Event| match event.kind {
            EventKind::PrChanged { note, .. } => Some(note),
            _ => None,
        };
        log.filter_map(note).collect::<Vec<_>>()
    };
    let hear = async |pr: PrDetail| {
        remote
            .local_device
            .take_pr(thread, &just_now(&pr))
            .await
            .unwrap();
        worker.summary(thread).unwrap()
    };
    let active = worker.summary(thread).unwrap().last_active_ms;
    let again = hear(pull_request(CheckState::Running)).await;
    assert_eq!(again.pr.unwrap().checks, Checks::Pending);
    assert_eq!(again.last_active_ms, active, "it isn't news");
    hear(asking_for_changes("maria")).await;
    let dismissed = hear(pull_request(CheckState::Passed)).await;
    assert!(!dismissed.pr.unwrap().changes_requested);
    let told = notes();
    assert_eq!(told.iter().filter(|note| note.is_empty()).count(), 2);
    hear(PrDetail {
        title: "Fix it well".into(),
        ..pull_request(CheckState::Passed)
    })
    .await;
    assert_eq!(notes(), told, "a new title isn't for the log");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_commit_that_fails_wakes_the_agent_again() {
    let remote = remote().await;
    remote.ready().await;
    turns_auto_fix_on(&remote.app, &remote.local_device).await;
    let thread = remote.idle_with_a_pull_request().await;
    let failed_at = |commit: &str| PrDetail {
        head: commit.repeat(40),
        ..pull_request(CheckState::Failed)
    };
    for (commit, wakes) in [("b", 1), ("c", 2)] {
        let pr = failed_at(commit);
        looks_after(10 * wakes, &remote.local_device, thread, &pr).await;
        remote.idle_after(thread, wakes as u32 - 1).await;
        looks_after(10 * wakes + 4, &remote.local_device, thread, &pr).await;
        remote.idle_after(thread, wakes as u32).await;
        let seen_again = PrDetail {
            mergeable: Mergeable::Blocked,
            ..pr
        };
        looks_after(10 * wakes + 8, &remote.local_device, thread, &seen_again).await;
        remote.idle_after(thread, wakes as u32).await;
    }
    let log = remote.local_device.worker().after(thread, 0, 100).unwrap();
    let is_news = |kind: &EventKind| matches!(kind, EventKind::PrChanged { note, .. } if note == "Checks failed on #482: test.");
    assert_eq!(log.iter().filter(|event| is_news(&event.kind)).count(), 2);
}

fn has_codex(remote: &Remote) {
    let version = AgentVersion {
        version: "0.200.0".into(),
        ..AgentVersion::default()
    };
    *remote.net.echoes.agents.lock().unwrap() = Some(install::Agents {
        installed: [Harness::Codex].into(),
        versions: [(Harness::Codex, version)].into(),
        ..install::Agents::default()
    });
    remote.local_device.show_agents();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_thats_back_removes_an_agent_whose_last_profile_went() {
    let mut remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    has_codex(&remote);
    let (worker, profile) = (remote.worker, remote.profile);
    let has_it = |index: &Index| {
        let info = &index.workers[&worker];
        info.agents.versions.contains_key("Codex") && info.agents.profiles.contains(&profile)
    };
    until(&mut news, &mut index, has_it).await;
    remote.link.abort();
    until(&mut news, &mut index, |index| {
        !index.workers[&worker].online
    })
    .await;
    change(&remote.app, [Asks::RemoveProfile(profile)]).await;
    assert!(remote.local_device.used_agents().contains(&Harness::Codex));

    remote.link = tokio::spawn(link::stay_linked(
        remote.client.clone(),
        remote.local_device.clone(),
        Default::default(),
        |_| {},
    ));
    let used = async || remote.local_device.used_agents();
    meh_testing::until(used, |used| !used.contains(&Harness::Codex)).await;
    remote.link.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_where_someone_signs_in_keeps_its_agent() {
    let remote = remote().await;
    remote.net.works();
    remote.ready().await;
    has_codex(&remote);
    let app = &remote.app;
    let profile = ProfileId::made_at(9);
    let signs_in = async || {
        let asked = SignInToAgent {
            profile,
            device: remote.worker,
            harness: Harness::Codex,
            group: None,
            habitat: None,
        };
        app.ask(asked).await.unwrap()
    };
    let sign_in = async || {
        let index = app.ask(GetIndex::OURS).await.unwrap();
        index.agent_sign_ins.get(&profile).cloned()
    };
    let is_let_go = || {
        remote.local_device.lets_go_of(Harness::Codex);
        !remote.local_device.used_agents().contains(&Harness::Codex)
    };
    signs_in().await;
    meh_testing::until(sign_in, |its| {
        its.as_ref().is_some_and(|its| its.is.is_over())
    })
    .await;
    assert!(is_let_go());

    *remote.net.echoes.sign_in.lock().unwrap() = Some("cat");
    let run = signs_in().await;
    meh_testing::until(sign_in, |its| {
        its.as_ref().is_some_and(|its| its.terminal.is_some())
    })
    .await;
    assert!(!is_let_go());
    app.ask(EndAgentSignIn { profile, run }).await.unwrap();
    meh_testing::until(async || is_let_go(), |gone| *gone).await;
}
