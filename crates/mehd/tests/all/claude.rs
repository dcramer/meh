use crate::host::Meh;
use axum::{
    Json, Router,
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
    tools::definitions::INSTRUCTIONS,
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

struct Asked {
    paid_with: String,
    request: Value,
}

type Heard = Arc<Mutex<Vec<Asked>>>;

fn is_for_a_name(request: &Value) -> bool {
    request["output_config"]["format"]["type"] == "json_schema"
}

async fn respond(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let with = header("x-api-key").or_else(|| header(AUTHORIZATION.as_str()));
    let paid_with = with.unwrap_or("nothing").to_owned();
    let said = if is_for_a_name(&request) {
        r#"{"title":"Token refresh race"}"#
    } else {
        "Done."
    };
    heard.lock().unwrap().push(Asked { paid_with, request });
    let usage = json!({"input_tokens": 3, "output_tokens": 1});
    let events = [
        json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant",
            "model": "claude-sonnet-5-5", "content": [], "stop_reason": null, "usage": usage}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": said}}),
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

enum Way {
    Plan,
    Key(&'static str),
    SetUpThere(&'static str),
}

async fn run(way: Way, repository: Value) -> Vec<Asked> {
    let heard = Heard::default();
    let app = Router::new()
        .route("/v1/messages", post(respond))
        .with_state(heard.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = std::env::temp_dir().join(format!("meh-claude-{}", ThreadId::made_at(1)));
    let (repo, account) = (dir.join("repo"), dir.join("account"));
    std::fs::create_dir_all(dir.join("trees")).unwrap();
    let mut nowhere_else = json!({"env": {"ANTHROPIC_BASE_URL": format!("http://{address}"),
        "HTTPS_PROXY": "http://127.0.0.1:9", "NO_PROXY": "127.0.0.1"}});
    if let Way::SetUpThere(key) = way {
        nowhere_else["env"]["ANTHROPIC_API_KEY"] = json!(key);
    }
    write(&account.join("settings.json"), &nowhere_else);
    if matches!(way, Way::Plan) {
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
    let claude = programs.installer.ready(Harness::ClaudeCode).unwrap().path;
    let agents = Arc::new(Agents::new(programs, meh, door));
    let profile = ProfileId::made_at(1);
    let sign_in = SignIn {
        home: Some(account.clone()),
        api_key: match way {
            Way::Key(key) => Some(key.to_owned()),
            _ => None,
        },
        on_plan: matches!(way, Way::Plan),
        as_it_is: matches!(way, Way::SetUpThere(_)),
        ..SignIn::default()
    };
    agents.set_profile(profile, Harness::ClaudeCode, sign_in);
    let worker = Worker::start(
        Store::open(&dir.join("threads.db")).unwrap(),
        agents.clone(),
    )
    .unwrap();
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
        repo: repo.clone(),
        root: dir.join("trees"),
        from: "main".into(),
        parent: None,
        content: vec![Block::text("Fix the token refresh race")],
        device: None,
    };
    let thread = worker.create(new).await.unwrap();
    finished(&mut updates).await;
    let named = async {
        while worker.summary(thread).unwrap().title != "Token refresh race" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let named = tokio::time::timeout(Duration::from_secs(20), named).await;
    named.expect("the thread has the name Claude Code gave it");

    let tree = worker.local(thread).unwrap().worktree.path;
    let later = json!({"env": {"ANTHROPIC_API_KEY": "added-later"}});
    write(&tree.join(".claude/settings.json"), &later);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let person = Some(DeviceId::made_at(1));
    let again = vec![Block::text("Go on")];
    worker.send(thread, again, person).await.unwrap();
    finished(&mut updates).await;

    if matches!(way, Way::SetUpThere(_)) {
        let said = json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": "On its own"}});
        let streamed = "printf '%s\\n' \"$1\" | \"$0\" -p --verbose --model sonnet \
                        --input-format stream-json --output-format stream-json";
        let alone = Command::new("sh")
            .args(["-c", streamed])
            .arg(claude)
            .arg(said.to_string())
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| name == "PATH" || name == "HOME"))
            .env("CLAUDE_CONFIG_DIR", &account)
            .current_dir(&repo)
            .output();
        assert!(alone.unwrap().status.success());
    }

    worker.delete(thread).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let heard = std::mem::take(&mut *heard.lock().unwrap());
    assert!(heard.len() >= 2, "{}", heard.len());
    heard
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs `npm ci` in agents/"]
async fn claude_code_keeps_its_own_prompt_and_tools() {
    let (first, _) = INSTRUCTIONS.split_once("\n\n").unwrap();
    let heard = run(Way::SetUpThere("picked"), json!({})).await;
    let is_alone = |asked: &Asked| asked.request["messages"].to_string().contains("On its own");
    let (names, heard): (Vec<_>, Vec<_>) = heard
        .into_iter()
        .partition(|asked| is_for_a_name(&asked.request));
    let (alone, heard): (Vec<_>, Vec<_>) = heard.into_iter().partition(is_alone);
    let of_mehs = names.iter().filter(|asked| !is_alone(asked));
    assert_eq!(of_mehs.count(), 1, "a thread is named once");
    let mut alone = alone.iter().map(|asked| &asked.request);
    let its_work = |it: &&Value| !it["tools"].as_array().unwrap().is_empty();
    let alone = alone.find(its_work).unwrap();
    for asked in &heard {
        let system = asked.request["system"].to_string();
        assert!(
            system.contains("IMPORTANT: Assist with authorized security"),
            "{system}"
        );
        assert!(!system.contains(first), "{system}");
        let messages = asked.request["messages"].to_string();
        assert!(messages.contains(first), "{messages}");
    }
    for asked in &heard {
        assert_eq!(asked.request["tools"], alone["tools"]);
        if asked.request["model"] == alone["model"] {
            let but_its_version = |it: &Value| it["system"].as_array().unwrap()[1..].to_vec();
            assert_eq!(but_its_version(&asked.request), but_its_version(alone));
        }
    }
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
        for (way, expected) in [
            (Way::Plan, "Bearer the-plan"),
            (Way::Key("picked"), "picked"),
        ] {
            for asked in run(way, repository.clone()).await {
                assert_eq!(asked.paid_with, expected, "{repository}");
            }
        }
    }
}
