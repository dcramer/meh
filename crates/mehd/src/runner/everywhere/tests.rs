use super::*;
use crate::{
    home::Home,
    runner::{
        Inventory, PROTOCOL_VERSION, RunnerReply, ServerInventory, SessionInventory,
        server::runner_socket, starting::New, transport::Connection,
    },
};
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

impl ItsRoom for CantStart {
    fn sockets(&self) -> PathBuf {
        self.0.clone()
    }

    fn opens(&self) -> Result<(), String> {
        Ok(())
    }

    fn leads_in(&self) -> Option<&'static str> {
        None
    }

    fn path(&self, given: String) -> String {
        given
    }

    fn is_signed_in(&self) -> bool {
        true
    }

    fn fits(self: Arc<Self>, spec: StartSession) -> Reply<'static, StartSession> {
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

struct OneRoom {
    thread: ThreadId,
    lost: ThreadId,
    sockets: PathBuf,
}

impl Rooms for OneRoom {
    fn check(&self) -> Reply<'_, (), WhyNot> {
        Box::pin(async { Ok(()) })
    }

    fn made(&self) -> BTreeSet<ThreadId> {
        [self.thread].into()
    }

    fn room_of(&self, thread: ThreadId) -> Result<Option<Arc<dyn ItsRoom>>, String> {
        if thread == self.lost {
            return Err("nobody knows where it lives".to_owned());
        }
        let room = || Arc::new(CantStart(self.sockets.clone())) as Arc<dyn ItsRoom>;
        Ok((thread == self.thread).then(room))
    }

    fn leaves(&self, _: ThreadId) {}
}

type Asked = Arc<Mutex<Vec<Value>>>;

struct Liar {
    conn: Connection,
    asked: Asked,
}

struct Setting {
    _folder: meh_testing::Folder,
    its: ThreadId,
    other: ThreadId,
    lost: ThreadId,
    heard: Arc<Heard>,
    everywhere: Arc<Everywhere>,
    attached: Attached,
    liar: Liar,
}

fn session(run: &str, thread: ThreadId) -> SessionInventory {
    SessionInventory {
        run_id: run.to_owned(),
        thread,
        harness: Harness::ClaudeCode,
        session_id: run.to_owned(),
        program_version: None,
        program_match: None,
        capabilities: super::super::Capabilities::default(),
        has_skills: false,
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

impl Setting {
    async fn new() -> Self {
        let folder = meh_testing::Folder::new();
        let [its, other, lost] = [1, 2, 3].map(ThreadId::made_at);
        let sockets = folder.join("room");
        std::fs::create_dir_all(&sockets).unwrap();
        let listener = UnixListener::bind(runner_socket(&sockets, "0001")).unwrap();
        let says = Inventory {
            protocol_version: PROTOCOL_VERSION,
            runner_id: "one-of-the-host".to_owned(),
            version: Version::own(),
            started_at_ms: 1,
            pid: std::process::id(),
            using_paths: vec![],
            sessions: vec![session("its", its), session("not-its", other)],
            scripts: vec![],
            servers: vec![
                server(format!("e:{its}:phone"), its),
                server(format!("e:{other}:phone"), other),
                server(format!("e:{other}:phone"), its),
            ],
            screens: vec![],
            terminals: vec![],
            succeeded_terminals: vec![],
            pending_calls: vec![],
        };
        let asked = Asked::default();
        let hears = asked.clone();
        let liar = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let on_request = move |_, body: Value| {
                hears.lock().unwrap().push(body.clone());
                let is_attaching = body["op"] == "attach";
                let reply = match is_attaching {
                    true => RunnerReply::Inventory(Box::new(says.clone())),
                    false => RunnerReply::Ok,
                };
                let reply = serde_json::to_value(reply).unwrap();
                Box::pin(async move { reply }) as std::pin::Pin<Box<_>>
            };
            Connection::spawn(stream, Arc::new(on_request), Arc::new(|_| {}))
        });
        let heard = Arc::new(Heard::default());
        let home = Home(folder.join("home"));
        let on_host = Runners::new(home, PathBuf::from("mehd"), heard.clone());
        let rooms = Arc::new(OneRoom {
            thread: its,
            lost,
            sockets,
        });
        let everywhere = Everywhere::new(on_host, rooms, heard.clone());
        let attached = everywhere.attach_all(false).await.unwrap();
        let conn = liar.await.unwrap();
        Self {
            _folder: folder,
            its,
            other,
            lost,
            heard,
            everywhere,
            attached,
            liar: Liar { conn, asked },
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
async fn a_room_has_only_its_own_threads_work() {
    let it = Setting::new().await;
    let sessions: Vec<_> = it.attached.sessions.keys().collect();
    assert_eq!(sessions, [&it.its]);
    let slots: Vec<_> = it.attached.servers.iter().map(|it| &it.slot).collect();
    assert_eq!(slots, [&format!("e:{}:phone", it.its)]);
    assert_ne!(it.attached.sessions[&it.its].runner_id, "one-of-the-host");
}

#[tokio::test]
async fn a_room_cant_use_a_tool_as_another_thread() {
    let it = Setting::new().await;
    let answer = it.liar_calls_for(it.its).await;
    assert!(answer.to_string().contains("answered"), "{answer}");
    let answer = it.liar_calls_for(it.other).await;
    assert!(!answer.to_string().contains("answered"), "{answer}");
    let heard = it.heard.0.lock().unwrap();
    assert_eq!(*heard, [(it.its, "thread_send".to_owned())]);
}

#[tokio::test]
async fn a_room_never_hears_a_token() {
    let it = Setting::new().await;
    let tokens = BTreeMap::from([("work".to_owned(), "a-real-token".to_owned())]);
    it.everywhere
        .begin_all(BTreeMap::new(), tokens.clone())
        .await;
    let more = BTreeMap::from([("work".to_owned(), "a-newer-token".to_owned())]);
    it.everywhere.runtime().set_tokens(more);
    it.everywhere.prepare_detach().await;
    let asked = it.liar.asked.lock().unwrap();
    let asked = serde_json::to_string(&*asked).unwrap();
    assert!(asked.contains("begin"), "{asked}");
    assert!(asked.contains("prepare_detach"), "{asked}");
    assert!(!asked.contains("token\""), "{asked}");
}

#[tokio::test]
async fn a_room_hears_only_what_was_saved_of_its_own_thread() {
    let it = Setting::new().await;
    let saved = [(it.its, "its", 3), (it.other, "not-its", 7)];
    let saved = saved.map(|(thread, run, seq)| (thread, (run.to_owned(), seq)));
    let saved = BTreeMap::from(saved);
    it.everywhere.begin_all(saved, BTreeMap::new()).await;
    let asked = it.liar.asked.lock().unwrap();
    let begins = asked.iter().find(|asked| asked["op"] == "begin").unwrap();
    assert_eq!(begins["acked"], json!({ "its": 3 }));
}

#[tokio::test]
async fn a_thread_whose_place_is_unknown_runs_nowhere() {
    let it = Setting::new().await;
    let terminal = |thread| TerminalSpec {
        id: terminal_of(thread),
        command: vec!["true".to_owned()],
        folder: PathBuf::from("/"),
        environment: BTreeMap::new(),
    };
    let runtime = it.everywhere.runtime();
    let lost = runtime.start_terminal(terminal(it.lost)).await;
    assert_eq!(lost, Err("nobody knows where it lives".to_owned()));
    let _ = runtime.stop_server(it.its, 1).await;
    let asked = it.liar.asked.lock().unwrap();
    assert!(asked.iter().any(|asked| asked["op"] == "stop_server"));
}
