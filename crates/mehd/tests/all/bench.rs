use crate::{
    host::Meh,
    mind::{Does, Mind},
    network::{Certificate, PretendAnthropic, is_for_a_name},
};
use axum::{
    Json, Router,
    extract::State,
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
    routing::post,
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{
        Launcher, SignIn, Work,
        agents::{Agents, Programs},
    },
    door::Door,
    install::Installer,
    store::Store,
    worker::{Limits, NewThread, Update, Worker},
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast::Receiver;

type Heard = Arc<Mutex<Vec<String>>>;

async fn as_openai(
    State((heard, mind)): State<(Heard, Mind)>,
    Json(request): Json<Value>,
) -> Response {
    heard.lock().unwrap().push(request["input"].to_string());
    let said = match mind.does(&request) {
        Does::Uses(name, input) => {
            let (server, name) = match name.rsplit_once("__") {
                Some((server, name)) => (Some(server), name),
                None => (None, &*name),
            };
            json!({"type": "function_call", "id": "f",
                "call_id": format!("call_{}", rand::random::<u32>()), "namespace": server,
                "name": name, "arguments": input.to_string()})
        }
        Does::Says(said) => json!({"type": "message", "role": "assistant", "id": "m",
            "content": [{"type": "output_text", "text": said}]}),
    };
    let usage = json!({"input_tokens": 3, "output_tokens": 1, "total_tokens": 4});
    let events = [
        json!({"type": "response.created", "response": {"id": "r"}}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": said}),
        json!({"type": "response.completed", "response": {"id": "r", "usage": usage}}),
    ];
    let line = |event: &Value| {
        let kind = event["type"].as_str().unwrap();
        format!("event: {kind}\ndata: {event}\n\n")
    };
    let body: String = events.iter().map(line).collect();
    ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
}

pub async fn ends(updates: &mut Receiver<Update>) -> TurnEnd {
    ends_with(updates).await.0
}

pub async fn ends_with(updates: &mut Receiver<Update>) -> (TurnEnd, Usage) {
    loop {
        let update = meh_testing::soon(updates.recv()).await;
        if let Update::Event { event, .. } = update.unwrap()
            && let EventKind::TurnFinished { end, usage } = event.kind
        {
            return (end, usage.all);
        }
    }
}

pub struct Bench {
    pub account: PathBuf,
    pub profile: ProfileId,
    pub harness: Harness,
    pub choice: ModelChoice,
    pub dir: PathBuf,
    pub meh: Arc<Meh>,
    sign_in: SignIn,
    door: Arc<Door>,
    anthropic: PretendAnthropic,
    by_codex: Heard,
}

impl Bench {
    pub async fn pretend(harness: Harness, as_it_is: bool) -> Self {
        let certificate = Certificate::for_anthropic();
        let anthropic = PretendAnthropic::as_an_address_and_a_proxy(&certificate).await;
        let by_codex = Heard::default();
        let app = Router::new()
            .route("/v1/responses", post(as_openai))
            .with_state((by_codex.clone(), anthropic.mind.clone()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });

        let dir = std::env::temp_dir().join(format!("meh-bench-{}", ThreadId::made_at(1)));
        let (repo, account) = (dir.join("repo"), dir.join("account"));
        for folder in [&repo, &account, &dir.join("trees")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let trusted = dir.join("network.pem");
        std::fs::write(&trusted, &certificate.pem).unwrap();
        let mut settings = json!({"env": {"HTTPS_PROXY": anthropic.url, "NO_PROXY": "127.0.0.1",
            "NODE_EXTRA_CA_CERTS": trusted}});
        if as_it_is {
            settings["env"]["ANTHROPIC_API_KEY"] = json!("made-up");
        }
        std::fs::write(account.join("settings.json"), settings.to_string()).unwrap();
        let config = format!(
            "model_provider = \"fake\"\n[model_providers.fake]\nname = \"Fake\"\n\
             base_url = \"http://{address}/v1\"\nwire_api = \"responses\"\n\
             requires_openai_auth = true\n"
        );
        std::fs::write(account.join("config.toml"), config).unwrap();
        std::fs::write(repo.join("calc.py"), "def add(a, b):\n    return a - b\n").unwrap();
        let git = "git init -q -b main && git add . && git -c user.name=T -c user.email=t@example.com \
                   -c commit.gpgsign=false commit -q -m first";
        let made = Command::new("sh")
            .args(["-c", git])
            .current_dir(&repo)
            .status();
        assert!(made.unwrap().success());

        let door = Door::new(&dir.join("run"), env!("CARGO_BIN_EXE_mehd").into());
        let meh = Arc::<Meh>::default();
        let nobody = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as Work<_>);
        door.clone().open(meh.clone(), nobody).await.unwrap();
        Self {
            sign_in: SignIn {
                home: Some(account.clone()),
                api_key: (!as_it_is).then(|| "made-up".to_owned()),
                as_it_is,
                ..SignIn::default()
            },
            choice: ModelChoice {
                model: match harness {
                    Harness::ClaudeCode => "sonnet",
                    _ => "fake-model",
                }
                .into(),
                effort: None,
            },
            account,
            profile: ProfileId::made_at(1),
            harness,
            dir,
            meh,
            door,
            anthropic,
            by_codex,
        }
    }

    pub async fn on_your_account(harness: Harness) -> Self {
        let mut bench = Self::pretend(harness, false).await;
        bench.sign_in = SignIn::default();
        bench
    }

    pub fn mind(&self) -> &Mind {
        &self.anthropic.mind
    }

    pub fn start(&self) -> (Arc<Agents>, Worker) {
        self.start_with(Limits::default())
    }

    pub fn start_with(&self, limits: Limits) -> (Arc<Agents>, Worker) {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(Installer::given(folder, "node".into())),
        };
        let agents = Arc::new(Agents::new(programs, self.meh.clone(), self.door.clone()));
        agents.set_profile(self.profile, self.harness, self.sign_in.clone());
        let store = Store::open(&self.dir.join("threads.db")).unwrap();
        let worker = Worker::start_with(store, agents.clone(), limits).unwrap();
        (agents, worker)
    }

    pub async fn thread(&self, worker: &Worker, text: &str) -> ThreadId {
        let new = NewThread {
            is_chat: false,
            id: ThreadId::made_at(1),
            title: None,
            setup: Default::default(),
            project: ProjectId::made_at(1),
            profile: self.profile,
            choice: self.choice.clone(),
            repo: self.dir.join("repo"),
            root: self.dir.join("trees"),
            from: "main".into(),
            parent: None,
            sender: None,
            content: vec![Block::text(text)],
            device: None,
            notes: Default::default(),
        };
        worker.create(new).await.unwrap()
    }

    pub async fn say(&self, worker: &Worker, thread: ThreadId, text: &str) {
        let person = Some(DeviceId::made_at(1));
        let content = vec![Block::text(text)];
        worker.send(thread, content, person).await.unwrap();
    }

    pub fn last_heard(&self, said: &str) -> String {
        let by_claude = self
            .anthropic
            .heard()
            .into_iter()
            .filter(|asked| asked.path == "/v1/messages" && !is_for_a_name(&asked.request));
        let by_claude = by_claude.map(|asked| asked.request["messages"].to_string());
        let mut all: Vec<_> = by_claude.collect();
        all.append(&mut self.by_codex.lock().unwrap());
        all.into_iter().rfind(|heard| heard.contains(said)).unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn processes_of(thread: ThreadId) -> Vec<String> {
    let mark = format!("MEH_THREAD={thread}");
    let all = std::fs::read_dir("/proc").unwrap();
    let all = all.filter_map(|entry| {
        let pid = entry.ok()?.file_name().into_string().ok()?;
        let environment = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let mut variables = environment.split(|byte| *byte == 0);
        variables.find(|variable| *variable == mark.as_bytes())?;
        Some(pid)
    });
    all.collect()
}
