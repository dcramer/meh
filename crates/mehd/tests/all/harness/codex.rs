use super::host::{IN_A_BIG_CONNECTOR, Meh, SKILL};
use axum::{
    Json, Router,
    extract::State,
    http::{
        HeaderMap, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, StepStatus, TurnEnd},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{
        Launcher, Looks, SignIn, Work,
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
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

const GETS_EVERY_TOOL_ON_A_PLAN: &str = "gpt-5.5";
const GO: &str = "Go $acme-skills:ship, then $look";

#[derive(Clone, Default)]
struct Model {
    script: Arc<Mutex<VecDeque<Value>>>,
    asked: Arc<Mutex<Vec<Value>>>,
    keys: Arc<Mutex<Vec<String>>>,
    key: Arc<Mutex<String>>,
    out: Arc<Mutex<bool>>,
    models: Arc<Mutex<Value>>,
}

async fn list(State(model): State<Model>) -> Json<Value> {
    Json(model.models.lock().unwrap().clone())
}

async fn respond(
    State(model): State<Model>,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    let key = headers.get(AUTHORIZATION).and_then(|key| key.to_str().ok());
    let key = key.unwrap_or_default().to_owned();
    let wanted = format!("Bearer {}", model.key.lock().unwrap());
    let known = key == wanted;
    model.keys.lock().unwrap().push(key);
    if !known {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if *model.out.lock().unwrap() {
        let error = json!({"error": {"code": "subscription_sharing_usage_limit_exceeded",
            "message": "Usage limit exceeded.", "param": null, "type": "invalid_request_error"}});
        return (StatusCode::TOO_MANY_REQUESTS, Json(error)).into_response();
    }
    model.asked.lock().unwrap().push(request);
    let say = json!({"type": "message", "role": "assistant", "id": "m",
        "content": [{"type": "output_text", "text": "Nothing more to do."}]});
    let item = model.script.lock().unwrap().pop_front().unwrap_or(say);
    let usage = json!({"input_tokens": 100, "input_tokens_details": {"cached_tokens": 40},
        "output_tokens": 7, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 107});
    let events = [
        json!({"type": "response.created", "response": {"id": "r"}}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": item}),
        json!({"type": "response.completed", "response": {"id": "r", "usage": usage}}),
    ];
    let body: String = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
}

fn call(namespace: Option<&str>, name: &str, arguments: &Value) -> Value {
    let id = format!("call-{:x}", rand::random::<u32>());
    json!({"type": "function_call", "id": id, "call_id": id, "name": name,
        "namespace": namespace, "arguments": arguments.to_string()})
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_uses_mehs_tools_and_runs_its_hook() {
    try_with(false).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_on_a_chatgpt_plan() {
    try_with(true).await;
}

async fn try_with(plan: bool) {
    let model = Model::default();
    let first = if plan { "access-1" } else { "sk-made-up" };
    *model.key.lock().unwrap() = first.to_owned();
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
    let programs = Programs {
        openai: String::new(),
        installer: Arc::new(Installer::given(folder, "node".into())),
    };
    *model.models.lock().unwrap() = json!({"models": [], "data": []});
    if plan {
        let mut codex = Command::new(programs.installer.ready(Harness::Codex).unwrap().path);
        let listed = codex
            .args(["debug", "models", "--bundled"])
            .output()
            .unwrap();
        *model.models.lock().unwrap() = serde_json::from_slice(&listed.stdout).unwrap();
    }
    let app = Router::new()
        .route("/v1/responses", post(respond))
        .route("/v1/models", get(list))
        .with_state(model.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });

    let dir = std::env::temp_dir().join(format!("meh-codex-{}", ThreadId::made_at(1)));
    let (repo, account) = (dir.join("repo"), dir.join("account"));
    for folder in [&repo, &account, &dir.join("trees")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let config = format!(
        "model_provider = \"fake\"\n[model_providers.fake]\nname = \"Fake\"\n\
         base_url = \"http://{address}/v1\"\nwire_api = \"responses\"\n\
         requires_openai_auth = true\n"
    );
    if !plan {
        std::fs::write(account.join("config.toml"), config).unwrap();
    }
    let look = repo.join(".agents/skills/look");
    std::fs::create_dir_all(&look).unwrap();
    std::fs::write(
        look.join("SKILL.md"),
        "---\nname: look\ndescription: Looks\n---\nLook.",
    )
    .unwrap();
    let git = "git init -q -b main && git add . && git -c user.name=T -c user.email=t@example.com \
               -c commit.gpgsign=false commit -q -m first";
    assert!(
        Command::new("sh")
            .args(["-c", git])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success()
    );

    let meh = Arc::new(Meh::with_a_skill(&dir.join("skills")));
    let door = Door::new(&dir.join("run"), env!("CARGO_BIN_EXE_mehd").into());
    let lent = model.key.clone();
    let owner = Arc::new(move |method: String, params: Value| {
        let known = method == "token" && params["name"] == "codex-chatgpt-one";
        let token = known.then(|| json!(*lent.lock().unwrap()));
        Box::pin(async move { token.ok_or_else(|| "no".to_owned()) }) as Work<_>
    });
    door.clone().open(meh.clone(), owner).await.unwrap();
    let agents = Arc::new(Agents::new(
        Programs {
            openai: format!("http://{address}/v1"),
            ..programs
        },
        meh.clone(),
        door,
    ));
    let profile = ProfileId::made_at(1);
    let sign_in = SignIn {
        home: Some(account.clone()),
        api_key: (!plan).then(|| "sk-made-up".into()),
        plan: plan.then(|| agents.plan("codex-chatgpt-one")),
        ..SignIn::default()
    };
    agents.set_profile(profile, Harness::Codex, sign_in);
    let worker = Worker::start(
        Store::open(&dir.join("threads.db")).unwrap(),
        agents.clone(),
    )
    .unwrap();

    let shell = |command: &str| call(None, "exec_command", &json!({"cmd": command}));
    *model.script.lock().unwrap() = VecDeque::from([
        shell("echo port $PORT"),
        shell("git status --short"),
        call(
            Some("mcp__meh"),
            "notify",
            &json!({"message": "from a tool"}),
        ),
    ]);
    let mut updates = worker.updates();
    let new = |model: &str| NewThread {
        is_chat: false,
        id: ThreadId::made_at(1),
        title: None,
        setup: Default::default(),
        project: ProjectId::made_at(1),
        profile,
        choice: ModelChoice {
            model: model.into(),
            effort: None,
        },
        repo: repo.clone(),
        root: dir.join("trees"),
        from: "main".into(),
        parent: None,
        sender: None,
        content: vec![Block::text("Go /ship, then $look")],
        device: None,
        notes: Default::default(),
    };
    let looks = Looks {
        profile,
        folder: repo.clone(),
        packs: vec![dir.join("skills")],
    };
    let skills = agents.skills(&looks).await.unwrap();
    for name in [SKILL, "look"] {
        assert!(skills.iter().any(|skill| skill.name == name), "{skills:?}");
    }
    let first = if plan { "gpt-5.5" } else { "fake-model" };
    let thread = worker.create(new(first)).await.unwrap();
    let mut renewed = false;
    let end = loop {
        if plan && !renewed && model.asked.lock().unwrap().len() == 2 {
            *model.key.lock().unwrap() = "access-2".to_owned();
            renewed = true;
        }
        let update = tokio::time::timeout(Duration::from_secs(90), updates.recv());
        if let Update::Event { event, .. } = update.await.expect("Codex took too long").unwrap()
            && let EventKind::TurnFinished { end, usage } = event.kind
        {
            assert!(usage.all.output > 0);
            break end;
        }
    };
    let asked = model.asked.lock().unwrap().clone();
    let sent = asked[0]["input"].to_string();
    for opened in [GO, "<name>acme-skills:ship</name>", "<name>look</name>"] {
        assert!(sent.contains(opened), "{opened}: {sent}");
    }
    let calls = meh.0.lock().unwrap().clone();
    if std::env::var_os("SHOW").is_some() {
        let tools = asked[0]["tools"].as_array().unwrap();
        for tool in tools {
            println!("tool: {} {}", tool["type"], tool["name"]);
            if tool.to_string().contains("Leave a note") {
                println!("{tool:#}");
            }
        }
        for item in asked.last().unwrap()["input"]
            .as_array()
            .unwrap()
            .iter()
            .skip(4)
        {
            println!("sent: {item}");
        }
        println!("calls: {calls:#?}");
        for event in worker.after(thread, 0, 100).unwrap() {
            println!("{}", serde_json::to_string(&event.kind).unwrap());
        }
    }
    assert_eq!(end, TurnEnd::Finished);
    let port = worker.local(thread).unwrap().port.unwrap();
    let last = asked.last().unwrap()["input"].to_string();
    assert!(
        last.contains(&format!("port {port}")),
        "the thread's port reached its commands"
    );
    let done = calls.iter().filter(|(_, name, _)| name == "tool_done");
    assert_eq!(done.count(), 3, "the hook says when a tool is done");
    assert!(
        last.contains("Noted for the person."),
        "the tool's answer came back"
    );
    let keys = model.keys.lock().unwrap().clone();
    if plan {
        assert_eq!(keys.first().unwrap(), "Bearer access-1");
        assert_eq!(keys.last().unwrap(), "Bearer access-2", "{keys:?}");
        assert_allowed(&asked);
    } else {
        assert_eq!(keys.len(), asked.len());
        assert!(
            keys.iter().all(|key| key == "Bearer sk-made-up"),
            "{keys:?}"
        );
    }
    assert!(!account.join("auth.json").exists(), "Codex kept the key");
    let notes = calls.iter().filter(|(_, name, _)| name == "notify");
    assert_eq!(notes.count(), 1, "{calls:?}");
    assert!(calls.iter().all(|(by, ..)| *by == thread));
    let log = worker.after(thread, 0, 100).unwrap();
    let steps = log.iter().filter_map(|event| match &event.kind {
        EventKind::Step(step) => Some((step.subject.clone(), step.status)),
        _ => None,
    });
    let ended: BTreeMap<_, _> = steps.collect();
    let ran = ["echo port $PORT", "git status --short"];
    assert_eq!(
        ended,
        ran.map(|command| (command.to_owned(), StepStatus::Done))
            .into(),
        "meh's own tools show themselves"
    );
    let catalogue = model.models.lock().unwrap().clone();
    let first_asked = asked[0].clone();
    for asked in &asked {
        assert_eq!(asked["tools"], first_asked["tools"], "the cache stays good");
        assert_left_alone(asked, &catalogue);
        assert!(asked["input"].to_string().contains(SKILL), "{asked}");
        assert!(tools(asked).to_string().contains(&told()));
    }
    model.asked.lock().unwrap().clear();
    agents.title(profile, "Go").await.unwrap();
    for asked in &*model.asked.lock().unwrap() {
        assert_left_alone(asked, &catalogue);
    }
    worker.delete(thread).await.unwrap();
    let mut kinds = BTreeMap::new();
    for about in model.models.lock().unwrap()["models"].as_array().unwrap() {
        if about["visibility"] == "list" {
            let kind = format!("{} {}", about["tool_mode"], about["multi_agent_version"]);
            kinds.insert(kind, about["slug"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(kinds.len() > 1, plan);
    for name in kinds.values() {
        model.asked.lock().unwrap().clear();
        let thread = worker.create(new(name)).await.unwrap();
        loop {
            let update = tokio::time::timeout(Duration::from_secs(90), updates.recv());
            if let Update::Event { event, .. } = update.await.expect("Codex took too long").unwrap()
                && let EventKind::TurnFinished { end, .. } = event.kind
            {
                assert_eq!(end, TurnEnd::Finished, "{name}");
                break;
            }
        }
        let asked = model.asked.lock().unwrap().clone();
        assert_eq!(asked[0]["model"], *name);
        assert!(
            asked[0].to_string().contains("Leave a note"),
            "{name} has meh's tools"
        );
        assert!(
            asked[0].to_string().contains(&told()),
            "{name} knows all of what meh says"
        );
        let has_every_tool = asked[0].to_string().contains(IN_A_BIG_CONNECTOR);
        assert_eq!(
            has_every_tool,
            name == GETS_EVERY_TOOL_ON_A_PLAN,
            "{name} looks up a connector's tools"
        );
        assert_allowed(&asked);
        worker.delete(thread).await.unwrap();
    }
    if plan {
        *model.out.lock().unwrap() = true;
        let thread = worker.create(new("gpt-5.5")).await.unwrap();
        let mut seen = vec![];
        while !matches!(seen.last(), Some(EventKind::TurnFinished { .. })) {
            let update = tokio::time::timeout(Duration::from_secs(90), updates.recv());
            if let Update::Event { event, .. } = update.await.expect("Codex took too long").unwrap()
            {
                seen.push(event.kind);
            }
        }
        let is_pause = |kind: &EventKind| {
            matches!(
                kind,
                EventKind::Paused {
                    tries_again: true,
                    ..
                }
            )
        };
        assert!(seen.iter().any(is_pause), "{seen:?}");

        *model.out.lock().unwrap() = false;
        model.asked.lock().unwrap().clear();
        let person = Some(DeviceId::made_at(1));
        let content = vec![Block::text("There's room again.")];
        worker.send(thread, content, person).await.unwrap();
        while !matches!(
            seen.last(),
            Some(EventKind::TurnFinished {
                end: TurnEnd::Finished,
                ..
            })
        ) {
            let update = tokio::time::timeout(Duration::from_secs(90), updates.recv());
            if let Update::Event { event, .. } = update.await.expect("Codex took too long").unwrap()
            {
                seen.push(event.kind);
            }
        }
        let asked = model.asked.lock().unwrap()[0]["input"].to_string();
        for said in [GO, "There's room again."] {
            let said = format!("\"text\":{}", json!(said));
            assert!(
                asked.contains(&said),
                "Codex remembers what it was asked: {asked}"
            );
        }
        worker.delete(thread).await.unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn told() -> String {
    let told = json!(INSTRUCTIONS).to_string();
    told.trim_matches('"').to_owned()
}

fn tools(asked: &Value) -> Value {
    let input = asked["input"].as_array().unwrap().iter();
    let later = input.filter(|item| item["type"] == "additional_tools");
    later
        .chain([asked])
        .map(|from| from["tools"].clone())
        .collect()
}

fn assert_left_alone(asked: &Value, catalogue: &Value) {
    let input = asked["input"].as_array().unwrap().iter();
    let said: Vec<_> = input
        .filter(|item| item["type"] != "additional_tools")
        .collect();
    assert!(!json!(said).to_string().contains(&told()), "{said:#?}");
    let mut listed = catalogue["models"].as_array().unwrap().iter();
    if let Some(about) = listed.find(|about| about["slug"] == asked["model"]) {
        let first = &said[0]["content"][0]["text"];
        assert_eq!(*first, about["base_instructions"], "{}", asked["model"]);
    }
}

fn assert_allowed(asked: &[Value]) {
    for asked in asked {
        let input = asked["input"].as_array().unwrap().iter();
        let later = input.filter(|item| item["type"] == "additional_tools");
        for tools in later.chain([asked]) {
            for tool in tools["tools"].as_array().into_iter().flatten() {
                let kind = tool["type"].as_str().unwrap();
                let fine = ["function", "custom", "namespace", "web_search"];
                assert!(fine.contains(&kind), "{}: {tool}", asked["model"]);
            }
        }
    }
}
