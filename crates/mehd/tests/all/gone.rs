use crate::{
    host::Meh,
    network::{Certificate, PretendAnthropic, is_for_a_name, without_the_internet},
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
    event::{EventKind, ModelChoice, TurnEnd},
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
    worker::{NewThread, Update, Worker},
};
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::broadcast::Receiver;

type Heard = Arc<Mutex<Vec<String>>>;

async fn as_openai(State(heard): State<Heard>, Json(request): Json<Value>) -> Response {
    heard.lock().unwrap().push(request["input"].to_string());
    let said = json!({"type": "message", "role": "assistant", "id": "m",
        "content": [{"type": "output_text", "text": "Done."}]});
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

async fn ends(updates: &mut Receiver<Update>) -> TurnEnd {
    loop {
        let update = tokio::time::timeout(Duration::from_secs(60), updates.recv());
        if let Update::Event { event, .. } = update.await.expect("it took too long").unwrap()
            && let EventKind::TurnFinished { end, .. } = event.kind
        {
            return end;
        }
    }
}

fn allow(folder: &Path, mode: u32) {
    std::fs::set_permissions(folder, PermissionsExt::from_mode(mode)).unwrap();
}

async fn goes_on_without_its_session(harness: Harness, as_it_is: bool) {
    let certificate = Certificate::for_anthropic();
    let anthropic = PretendAnthropic::as_an_address_and_a_proxy(&certificate).await;
    let by_codex = Heard::default();
    let app = Router::new()
        .route("/v1/responses", post(as_openai))
        .with_state(by_codex.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let last_heard = |said: &str| {
        let by_claude = anthropic
            .heard()
            .into_iter()
            .filter(|asked| asked.path == "/v1/messages" && !is_for_a_name(&asked.request));
        let by_claude = by_claude.map(|asked| asked.request["messages"].to_string());
        let mut all: Vec<_> = by_claude.collect();
        all.append(&mut by_codex.lock().unwrap());
        all.into_iter().rfind(|heard| heard.contains(said)).unwrap()
    };

    let dir = std::env::temp_dir().join(format!("meh-gone-{}", ThreadId::made_at(1)));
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
    let git = "git init -q -b main && git -c user.name=T -c user.email=t@example.com \
               -c commit.gpgsign=false commit -q --allow-empty -m first";
    let made = Command::new("sh")
        .args(["-c", git])
        .current_dir(&repo)
        .status();
    assert!(made.unwrap().success());

    let door = Door::new(&dir.join("run"), env!("CARGO_BIN_EXE_mehd").into());
    let meh = Arc::<Meh>::default();
    let nobody = Arc::new(|_, _| Box::pin(async { Err("no".to_owned()) }) as Work<_>);
    door.clone().open(meh.clone(), nobody).await.unwrap();
    let profile = ProfileId::made_at(1);
    let start = || {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
        let programs = Programs {
            openai: String::new(),
            installer: Arc::new(Installer::given(folder, "node".into())),
        };
        let agents = Arc::new(Agents::new(programs, meh.clone(), door.clone()));
        let sign_in = SignIn {
            home: Some(account.clone()),
            api_key: (!as_it_is).then(|| "made-up".to_owned()),
            as_it_is,
            ..SignIn::default()
        };
        agents.set_profile(profile, harness, sign_in);
        let store = Store::open(&dir.join("threads.db")).unwrap();
        let worker = Worker::start(store, agents.clone()).unwrap();
        (agents, worker)
    };

    let (agents, worker) = start();
    let mut updates = worker.updates();
    let model = match harness {
        Harness::ClaudeCode => "sonnet",
        _ => "fake-model",
    };
    let new = NewThread {
        id: ThreadId::made_at(1),
        title: None,
        setup: Default::default(),
        project: ProjectId::made_at(1),
        profile,
        choice: ModelChoice {
            model: model.into(),
            effort: None,
        },
        repo,
        root: dir.join("trees"),
        from: "main".into(),
        parent: None,
        sender: None,
        content: vec![Block::text("What colour is the shed?")],
        device: None,
        notes: Default::default(),
    };
    let thread = worker.create(new).await.unwrap();
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let first = worker.local(thread).unwrap().session.unwrap();
    worker.stop().await;
    drop((worker, updates, agents));

    let records = account.join(match harness {
        Harness::ClaudeCode => "projects",
        _ => "sessions",
    });
    let (agents, worker) = start();
    let mut updates = worker.updates();
    allow(&records, 0o0);
    let person = Some(DeviceId::made_at(1));
    let content = vec![Block::text("Is it dry?")];
    worker.send(thread, content, person).await.unwrap();
    let unreadable = ends(&mut updates).await;
    allow(&records, 0o700);
    let TurnEnd::Failed { error } = unreadable else {
        panic!("{harness:?}: {unreadable:?}");
    };
    assert!(error.contains("it may still be there"), "{error}");
    let content = vec![Block::text("Is it dry now?")];
    worker.send(thread, content, person).await.unwrap();
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
    let session = worker.local(thread).unwrap().session;
    assert_eq!(session.as_ref(), Some(&first));
    let last = last_heard("Is it dry now?");
    for once in ["What colour is the shed?", "Is it dry?", "Is it dry now?"] {
        assert_eq!(last.matches(once).count(), 1, "{once}: {last}");
    }
    worker.stop().await;
    drop((worker, updates));
    agents.forget(profile, &first);
    drop(agents);

    let (_agents, worker) = start();
    let mut updates = worker.updates();
    for said in ["Paint the door too.", "And the fence."] {
        let content = vec![Block::text(said)];
        worker.send(thread, content, person).await.unwrap();
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{harness:?}");
        let heard = last_heard(said);
        for once in ["What colour is the shed?", "Paint the door too.", said] {
            assert_eq!(heard.matches(once).count(), 1, "{once}: {heard}");
        }
        assert!(heard.contains("You: Done."), "{heard}");
    }
    let second = worker.local(thread).unwrap().session.unwrap();
    assert_ne!(first, second);
    let log = worker.after(thread, 0, 100).unwrap();
    let told = log.iter().filter(
        |event| matches!(&event.kind, EventKind::Note { text, .. } if text.contains("is gone")),
    );
    assert_eq!(told.count(), 1);
    worker.delete(thread).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn claude_goes_on_when_its_session_is_gone() {
    without_the_internet(async {
        for as_it_is in [false, true] {
            goes_on_without_its_session(Harness::ClaudeCode, as_it_is).await;
        }
    });
}

#[test]
#[ignore = "needs `npm ci` in agents/"]
fn codex_goes_on_when_its_session_is_gone() {
    without_the_internet(goes_on_without_its_session(Harness::Codex, false));
}
