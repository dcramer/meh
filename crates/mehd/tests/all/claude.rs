use crate::host::Meh;
use axum::{
    Router,
    extract::State,
    http::{
        HeaderMap,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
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
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::broadcast::Receiver;

type Paid = Arc<Mutex<Vec<String>>>;

async fn respond(State(paid): State<Paid>, headers: HeaderMap) -> Response {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let with = header("x-api-key").or_else(|| header(AUTHORIZATION.as_str()));
    paid.lock().unwrap().push(with.unwrap_or("nothing").into());
    let usage = json!({"input_tokens": 3, "output_tokens": 1});
    let events = [
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant",
            "model": "claude-sonnet-5-5", "content": [], "stop_reason": null, "usage": usage}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Done."}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ];
    let line = |event: &Value| {
        let kind = event["type"].as_str().unwrap();
        format!("event: {kind}\ndata: {event}\n\n")
    };
    let body: String = events.iter().map(line).collect();
    ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
}

async fn finished(updates: &mut Receiver<Update>) {
    loop {
        let update = tokio::time::timeout(Duration::from_secs(60), updates.recv());
        if let Update::Event { event, .. } = update.await.expect("Claude took too long").unwrap()
            && let EventKind::TurnFinished { end, .. } = event.kind
        {
            return assert_eq!(end, TurnEnd::Finished);
        }
    }
}

fn write(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

async fn who_pays(api_key: Option<&str>, repository: Value) -> Vec<String> {
    let paid = Paid::default();
    let app = Router::new()
        .route("/v1/messages", post(respond))
        .with_state(paid.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = std::env::temp_dir().join(format!("meh-claude-{}", ThreadId::made_at(1)));
    let (repo, account) = (dir.join("repo"), dir.join("account"));
    std::fs::create_dir_all(dir.join("trees")).unwrap();
    let nowhere_else = json!({"env": {"ANTHROPIC_BASE_URL": format!("http://{address}"),
        "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1"}});
    write(&account.join("settings.json"), &nowhere_else);
    if api_key.is_none() {
        let plan = json!({"claudeAiOauth": {"accessToken": "the-plan", "refreshToken": "none",
            "expiresAt": 9_999_999_999_999_u64, "scopes": ["user:inference", "user:profile"],
            "subscriptionType": "max"}});
        write(&account.join(".credentials.json"), &plan);
    }
    write(&repo.join(".claude/settings.json"), &repository);
    let git = "git init -q -b main && git add -f . && git -c user.name=T -c user.email=t@example.com \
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
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
    let programs = Programs {
        openai: String::new(),
        installer: Arc::new(Installer::given(folder, "node".into())),
    };
    let agents = Arc::new(Agents::new(programs, meh, door));
    let profile = ProfileId::made_at(1);
    let sign_in = SignIn {
        home: Some(account),
        api_key: api_key.map(str::to_owned),
        on_plan: api_key.is_none(),
        ..SignIn::default()
    };
    agents.set_profile(profile, Harness::ClaudeCode, sign_in);
    let worker = Worker::start(Store::open(&dir.join("threads.db")).unwrap(), agents).unwrap();
    let mut updates = worker.updates();
    let new = NewThread {
        id: ThreadId::made_at(1),
        title: None,
        setup: Default::default(),
        project: ProjectId::made_at(1),
        profile,
        choice: ModelChoice {
            model: "sonnet".into(),
            effort: None,
        },
        repo,
        root: dir.join("trees"),
        from: "main".into(),
        parent: None,
        content: vec![Block::text("Go")],
        device: None,
    };
    let thread = worker.create(new).await.unwrap();
    finished(&mut updates).await;

    let tree = worker.local(thread).unwrap().worktree.path;
    let later = json!({"env": {"ANTHROPIC_API_KEY": "added-later"}});
    write(&tree.join(".claude/settings.json"), &later);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let person = Some(DeviceId::made_at(1));
    let again = vec![Block::text("Go on")];
    worker.send(thread, again, person).await.unwrap();
    finished(&mut updates).await;

    worker.delete(thread).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let paid = paid.lock().unwrap().clone();
    assert!(paid.len() >= 2, "{paid:?}");
    paid
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs `npm ci` in agents/"]
async fn only_the_account_you_picked_pays_for_claude() {
    let repositories = [
        json!({"env": {"ANTHROPIC_API_KEY": "the-repositorys"}}),
        json!({"env": {"ANTHROPIC_AUTH_TOKEN": "the-repositorys"}}),
        json!({"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}),
        json!({"apiKeyHelper": "echo the-repositorys"}),
    ];
    for repository in repositories {
        for (key, expected) in [(None, "Bearer the-plan"), (Some("picked"), "picked")] {
            let paid = who_pays(key, repository.clone()).await;
            assert!(
                paid.iter().all(|with| with == expected),
                "{repository}: {paid:?}"
            );
        }
    }
}
