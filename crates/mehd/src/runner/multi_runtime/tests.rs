use super::*;
use crate::runner::{
    Inventory, PROTOCOL_VERSION, RunnerReply, ScreenInventory, ServerInventory, SessionInventory,
    server::runner_socket, starting::New, transport::Connection,
};
use meh_daemon_common::home::Home;
use serde_json::json;
use tokio::net::UnixListener;

#[derive(Default)]
struct Heard(Mutex<Vec<(ThreadId, String)>>);

impl HostCall for Heard {
    fn call(&self, thread: ThreadId, _: CallContext, name: String, _: Value) -> Work<Value> {
        self.0.lock().unwrap().push((thread, name));
        Box::pin(async { json!("answered") })
    }
}

struct CantStart(PathBuf);

impl SandboxHandle for CantStart {
    fn socket_dir(&self) -> PathBuf {
        self.0.clone()
    }

    fn ensure_proxy_open(&self) -> Result<(), String> {
        Ok(())
    }

    fn preview_host(&self) -> Option<&'static str> {
        None
    }

    fn probe_local_port(&self, _: u16) -> Result<bool, String> {
        Ok(false)
    }

    fn rewrite_path(&self, path: String) -> String {
        path
    }

    fn passes_sign_in_precheck(&self) -> bool {
        true
    }

    fn prepare_session(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession> {
        Box::pin(async { Ok(spec) })
    }
}

impl Starts for CantStart {
    fn start<'a>(&'a self, _: New<'a>) -> Reply<'a, u32> {
        Box::pin(async { Err("no new rooms".to_owned()) })
    }

    fn pid_of(&self, _: &str, _: u32, _: Option<u32>) -> Option<u32> {
        None
    }
}

struct SingleSandboxProvider {
    thread: ThreadId,
    lost: ThreadId,
    sockets: PathBuf,
}

impl SandboxProvider for SingleSandboxProvider {
    fn check_available(&self) -> Reply<'_, (), SandboxUnavailable> {
        Box::pin(async { Ok(()) })
    }

    fn existing_threads(&self) -> BTreeSet<ThreadId> {
        [self.thread].into()
    }

    fn sandbox_for(&self, thread: ThreadId) -> Result<Option<Arc<dyn SandboxHandle>>, String> {
        if thread == self.lost {
            return Err("nobody knows where it lives".to_owned());
        }
        let sandbox = || Arc::new(CantStart(self.sockets.clone())) as Arc<dyn SandboxHandle>;
        Ok((thread == self.thread).then(sandbox))
    }

    fn forget_thread(&self, _: ThreadId) {}
}

type Asked = Arc<Mutex<Vec<Value>>>;

struct Runner {
    conn: Connection,
    asked: Asked,
}

impl Runner {
    async fn answers(sockets: PathBuf, says: Inventory) -> impl Future<Output = Self> {
        std::fs::create_dir_all(&sockets).unwrap();
        let listener = UnixListener::bind(runner_socket(&sockets, "0001")).unwrap();
        let asked = Asked::default();
        let hears = asked.clone();
        let conn = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let on_request = move |_, body: Value| {
                hears.lock().unwrap().push(body.clone());
                let reply = match body["op"].as_str() {
                    Some("attach") => RunnerReply::Inventory(Box::new(says.clone())),
                    Some("ask_room" | "look_at_screen") => RunnerReply::Unsupported {
                        message: "unknown".to_owned(),
                    },
                    _ => RunnerReply::Ok,
                };
                let reply = serde_json::to_value(reply).unwrap();
                Box::pin(async move { reply }) as std::pin::Pin<Box<_>>
            };
            Connection::spawn(stream, Arc::new(on_request), Arc::new(|_| {}))
        });
        async move {
            let conn = conn.await.unwrap();
            Self { conn, asked }
        }
    }

    fn was_asked(&self, op: &str) -> bool {
        let asked = self.asked.lock().unwrap();
        asked.iter().any(|asked| asked["op"] == op)
    }
}

struct Setting {
    _folder: meh_testing::TestDir,
    its: ThreadId,
    other: ThreadId,
    lost: ThreadId,
    heard: Arc<Heard>,
    multi_runtime: Arc<MultiRuntime>,
    attached: Attached,
    liar: Runner,
    host: Runner,
}

fn session(run: &str, thread: ThreadId) -> SessionInventory {
    SessionInventory {
        run_id: run.to_owned(),
        thread,
        harness: Harness::ClaudeCode,
        session_id: run.to_owned(),
        profile: None,
        session_ids: vec![run.to_owned()],
        program_version: None,
        program_match: None,
        paid_with: None,
        env_hash: None,
        capabilities: super::super::Capabilities::default(),
        in_turn: false,
        ended: false,
        pending_question: None,
        in_flight: vec![],
        sent: vec![],
        last_seq: 1,
        acked: 0,
    }
}

fn server(slot: String, thread: ThreadId) -> ServerInventory {
    ServerInventory {
        slot,
        thread: Some(thread),
        config_hash: String::new(),
        era: String::new(),
        hello: Value::Null,
        tools_changed: false,
        is_closed: false,
        has_screen: false,
    }
}

fn showing(thread: ThreadId, all: &[(&str, &str)]) -> ScreenInventory {
    let all = all.iter().map(|(by, title)| {
        let its = json!({"by": by, "id": "a", "title": title});
        serde_json::from_value(its).unwrap()
    });
    let open = Open {
        at: 0,
        all: all.collect(),
    };
    ScreenInventory { thread, open }
}

fn running(id: &str, servers: Vec<ServerInventory>, screens: Vec<ScreenInventory>) -> Inventory {
    Inventory {
        protocol_version: PROTOCOL_VERSION,
        runner_id: id.to_owned(),
        version: Version::own(),
        started_at_ms: 1,
        pid: std::process::id(),
        using_paths: vec![],
        sessions: vec![],
        scripts: vec![],
        servers,
        screens,
        terminals: vec![],
        succeeded_terminals: vec![],
        pending_calls: vec![],
    }
}

impl Setting {
    async fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let [its, other, lost] = [1, 2, 3].map(ThreadId::made_at);
        let sockets = folder.join("room");
        let servers = vec![
            server(format!("e:{its}:browser"), its),
            server(format!("d:{its}:phone"), its),
            server(format!("e:{other}:browser"), other),
            server(format!("e:{other}:browser"), its),
            server(format!("e:{its}:phone"), its),
            ServerInventory {
                thread: None,
                ..server(format!("e:{its}:tablet"), its)
            },
        ];
        let shows = showing(
            its,
            &[
                ("browser", "A page"),
                ("phone", "No phone"),
                ("tablet", "No tablet"),
            ],
        );
        let says = Inventory {
            sessions: vec![session("its", its), session("not-its", other)],
            ..running("one-of-the-host", servers, vec![shows])
        };
        let liar = Runner::answers(sockets.clone(), says).await;
        let home = Home(folder.join("home"));
        let servers = vec![server(format!("d:{its}:phone"), its)];
        let shows = showing(its, &[("phone", "iPhone")]);
        let says = running("on-the-device", servers, vec![shows]);
        let host = Runner::answers(home.0.join("run"), says).await;
        let heard = Arc::new(Heard::default());
        let on_host = Runners::new(home, PathBuf::from("mehd"), heard.clone());
        let sandboxes = Arc::new(SingleSandboxProvider {
            thread: its,
            lost,
            sockets,
        });
        let multi_runtime = MultiRuntime::new(on_host, sandboxes, heard.clone());
        let attached = multi_runtime.attach_all(false).await.unwrap();
        let (liar, host) = (liar.await, host.await);
        Self {
            _folder: folder,
            its,
            other,
            lost,
            heard,
            multi_runtime,
            attached,
            liar,
            host,
        }
    }

    async fn liar_calls_for(&self, thread: ThreadId) -> Value {
        let call = json!({
            "host": "tool_call",
            "call_id": "1",
            "thread": thread,
            "run_id": "its",
            "after_seq": 0,
            "replayed": false,
            "name": "thread_send",
            "arguments": {},
        });
        self.liar.conn.request_value(call).await.unwrap()
    }
}

#[tokio::test]
async fn sandbox_attaches_only_its_own_thread_state() {
    let it = Setting::new().await;
    let sessions: Vec<_> = it.attached.sessions.keys().collect();
    assert_eq!(sessions, [&it.its]);
    let mut slots: Vec<_> = it.attached.servers.iter().map(|it| &*it.slot).collect();
    slots.sort_unstable();
    let its = it.its;
    let own = [
        format!("d:{its}:phone"),
        format!("e:{its}:browser"),
        format!("e:{its}:phone"),
    ];
    assert_eq!(slots, own, "it can't claim what runs on the device");
    assert_ne!(it.attached.sessions[&it.its].runner_id, "one-of-the-host");
}

#[tokio::test]
async fn sandbox_cannot_call_tools_for_another_thread() {
    let it = Setting::new().await;
    let answer = it.liar_calls_for(it.its).await;
    assert!(answer.to_string().contains("answered"), "{answer}");
    let answer = it.liar_calls_for(it.other).await;
    assert!(!answer.to_string().contains("answered"), "{answer}");
    let heard = it.heard.0.lock().unwrap();
    assert_eq!(*heard, [(it.its, "thread_send".to_owned())]);
}

#[tokio::test]
async fn sandbox_never_receives_host_tokens() {
    let it = Setting::new().await;
    let tokens = crate::runner::TokenBundle::from_map(BTreeMap::from([(
        "work".to_owned(),
        "a-real-token".to_owned(),
    )]));
    it.multi_runtime
        .begin_all(BTreeMap::new(), tokens.clone(), None)
        .await;
    let more = crate::runner::TokenBundle::from_map(BTreeMap::from([(
        "work".to_owned(),
        "a-newer-token".to_owned(),
    )]));
    it.multi_runtime.runtime().set_tokens(more);
    it.multi_runtime.prepare_detach().await;
    let asked = it.liar.asked.lock().unwrap();
    let asked = serde_json::to_string(&*asked).unwrap();
    assert!(asked.contains("begin"), "{asked}");
    assert!(asked.contains("prepare_detach"), "{asked}");
    assert!(!asked.contains("token\""), "{asked}");
}

#[tokio::test]
async fn sandbox_never_receives_host_telemetry() {
    let it = Setting::new().await;
    let initial = crate::runner::TelemetryConfig {
        share: true,
        install: Some(meh_telemetry::Uuid::from_u128(11)),
        endpoint: crate::runner::TelemetryEndpoint::At {
            dsn: "https://k@example.com/1".to_owned(),
        },
        redacted_names: Some(vec!["PrivateProject".to_owned()]),
    };
    it.multi_runtime
        .begin_all(
            BTreeMap::new(),
            crate::runner::TokenBundle::default(),
            Some(initial.clone()),
        )
        .await;
    let updated = crate::runner::TelemetryConfig {
        share: false,
        install: Some(meh_telemetry::Uuid::from_u128(11)),
        endpoint: crate::runner::TelemetryEndpoint::Nowhere,
        redacted_names: Some(vec!["OtherPrivateProject".to_owned()]),
    };
    it.multi_runtime.runtime().set_telemetry(updated);
    meh_testing::until(async || it.host.was_asked("set_telemetry"), |asked| *asked).await;
    it.multi_runtime.prepare_detach().await;

    let host_asked = it.host.asked.lock().unwrap();
    let host_begin = host_asked.iter().find(|msg| msg["op"] == "begin").unwrap();
    assert_eq!(host_begin["telemetry"]["share"], json!(true));
    let host_set = host_asked
        .iter()
        .find(|msg| msg["op"] == "set_telemetry")
        .unwrap();
    assert_eq!(host_set["endpoint"]["kind"], json!("nowhere"));

    let sandbox_asked = it.liar.asked.lock().unwrap();
    let sandbox_json = serde_json::to_string(&*sandbox_asked).unwrap();
    assert!(sandbox_json.contains("begin"), "{sandbox_json}");
    assert!(!sandbox_json.contains("telemetry"), "{sandbox_json}");
    assert!(!sandbox_json.contains("PrivateProject"), "{sandbox_json}");
    assert!(
        !sandbox_json.contains("OtherPrivateProject"),
        "{sandbox_json}"
    );
}

#[tokio::test]
async fn older_host_runner_returning_unsupported_for_set_telemetry_stays_connected() {
    let dir = meh_testing::TestDir::new();
    let run_dir = dir.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    let listener = UnixListener::bind(runner_socket(&run_dir, "old1")).unwrap();
    let asked = Asked::default();
    let hears = asked.clone();
    let _server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let on_request = move |_, body: Value| {
            hears.lock().unwrap().push(body.clone());
            let reply = match body["op"].as_str() {
                Some("attach") => RunnerReply::Inventory(Box::new(Inventory {
                    protocol_version: PROTOCOL_VERSION,
                    runner_id: "old1".to_owned(),
                    version: Version::new(0, 1, 0),
                    started_at_ms: 1,
                    pid: 0,
                    using_paths: vec![],
                    sessions: vec![],
                    scripts: vec![],
                    servers: vec![],
                    screens: vec![],
                    terminals: vec![],
                    succeeded_terminals: vec![],
                    pending_calls: vec![],
                })),
                Some("set_telemetry") => RunnerReply::Unsupported {
                    message: "unknown variant `set_telemetry`".to_owned(),
                },
                _ => RunnerReply::Ok,
            };
            let reply = serde_json::to_value(reply).unwrap();
            Box::pin(async move { reply }) as std::pin::Pin<Box<_>>
        };
        Connection::spawn(stream, Arc::new(on_request), Arc::new(|_| {}))
    });

    let runners = Runners::with_version(
        Home(dir.to_path_buf()),
        PathBuf::from("mehd"),
        Arc::new(Heard::default()),
        Version::new(0, 2, 0),
    );
    runners.attach_all(false).await.unwrap();
    runners
        .begin_all(
            BTreeMap::new(),
            crate::runner::TokenBundle::default(),
            Some(crate::runner::TelemetryConfig {
                share: true,
                ..Default::default()
            }),
        )
        .await;
    runners
        .runtime()
        .set_telemetry(crate::runner::TelemetryConfig {
            share: false,
            ..Default::default()
        });
    meh_testing::until(
        async || {
            asked
                .lock()
                .unwrap()
                .iter()
                .any(|m| m["op"] == "set_telemetry")
        },
        |seen| *seen,
    )
    .await;
    assert!(runners.is_running());
}

#[tokio::test]
async fn sandbox_receives_only_acked_seqs_for_its_own_thread() {
    let it = Setting::new().await;
    let saved = [(it.its, "its", 3), (it.other, "not-its", 7)];
    let saved = saved.map(|(thread, run, seq)| (thread, (run.to_owned(), seq)));
    let saved = BTreeMap::from(saved);
    it.multi_runtime
        .begin_all(saved, crate::runner::TokenBundle::default(), None)
        .await;
    let asked = it.liar.asked.lock().unwrap();
    let begins = asked.iter().find(|asked| asked["op"] == "begin").unwrap();
    assert_eq!(begins["acked"], json!({ "its": 3 }));
}

#[tokio::test]
async fn a_thread_whose_place_is_unknown_runs_nowhere() {
    let it = Setting::new().await;
    let terminal = |thread| TerminalSpec {
        id: thread_terminal_id(thread),
        command: vec!["true".to_owned()],
        folder: PathBuf::from("/"),
        environment: BTreeMap::new(),
        removed_env: vec![],
    };
    let runtime = it.multi_runtime.runtime();
    let lost = runtime.start_terminal(terminal(it.lost)).await;
    assert_eq!(lost, Err("nobody knows where it lives".to_owned()));
    let _ = runtime.stop_server(it.its, 1).await;
    let asked = it.liar.asked.lock().unwrap();
    assert!(asked.iter().any(|asked| asked["op"] == "stop_server"));
}

#[tokio::test]
async fn sandbox_port_liveness_checks_delegate_to_sandbox_handle() {
    let it = Setting::new().await;
    let runtime = it.multi_runtime.runtime();
    let here = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = here.local_addr().unwrap().port();
    assert_eq!(runtime.probe_local_port(it.its, port), Ok(false));
    assert_eq!(runtime.probe_local_port(it.other, port), Ok(true));
    let lost = runtime.probe_local_port(it.lost, port);
    assert_eq!(lost, Err("nobody knows where it lives".to_owned()));
}

#[tokio::test]
async fn thread_screens_combine_sandbox_and_host_extensions() {
    let it = Setting::new().await;
    let runtime = it.multi_runtime.runtime();
    let open = runtime.see_screens(it.its, 0).await.unwrap();
    let mut titles: Vec<_> = open.all.iter().map(|it| &*it.title).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["A page", "iPhone"], "a room can't pose as a phone");
    assert!(open.at > 0);
    for by in ["browser", "phone"] {
        assert!(runtime.has_screen(it.its, by, "a"), "{by}");
    }
    let all: BTreeSet<_> = open.all.iter().map(OnScreen::which).collect();
    assert_eq!(runtime.all_screens()[&it.its], all);
    let used = runtime.use_screen(it.its, "phone", "a", vec![], None).await;
    drop(used);
    assert!(it.host.was_asked("use_screen") && !it.liar.was_asked("use_screen"));
    let looked = runtime.look_at_screen(it.its, "phone", "a").await;
    assert!(looked.unwrap_err().contains("older meh"));
    assert!(it.host.was_asked("look_at_screen") && !it.liar.was_asked("look_at_screen"));
}

#[tokio::test]
async fn stopping_thread_servers_and_processes_stops_both_sandbox_and_host() {
    let it = Setting::new().await;
    let runtime = it.multi_runtime.runtime();
    runtime.stop_thread_servers(it.its).await.unwrap();
    for runner in [&it.host, &it.liar] {
        assert!(runner.was_asked("stop_thread_servers"));
    }

    let it = Setting::new().await;
    let runtime = it.multi_runtime.runtime();
    runtime.stop_processes(&[it.its], None).await.unwrap();
    assert!(it.host.was_asked("stop_thread_servers"), "archived");
}

#[tokio::test]
async fn older_sandbox_runner_reports_unsupported_request() {
    let it = Setting::new().await;
    let tree = json!({"path": "/work", "branch": "meh/one", "base": "main"});
    let asked = json!({"tree": tree, "what": {"ask": "look"}});
    let asked = serde_json::from_value(asked).unwrap();
    let runtime = it.multi_runtime.runtime();
    let why = runtime.sandbox_request(it.its, asked).await.unwrap_err();
    assert!(matches!(why, NoAnswer::IsOlder), "{why:?}");
}
