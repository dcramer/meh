mod codex;
mod signing_in;

use crate::{
    runner_updates::real_node,
    sandbox::{leads_to, needs_a_sandbox},
};
use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_daemon_common::{home::Home, internet::Internet};
use meh_harness::Program;
use meh_link::{
    listen::encrypt,
    release::Version,
    tls::{self, GatewayCertificate},
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd},
    extension::{Api, Provider},
    id::{KeyId, ProfileId, ThreadId},
    profile::{Account, Harness},
    quota::Reading,
};
use meh_testing::Scoped;
use mehd::{
    adapter::{Asks, Known, Reply, Work},
    habitat::{
        SandboxInstance,
        sandbox::{
            Grounds, Landlord, SandboxLauncher,
            egress_proxy::{BlockedRequest, EgressProxyConfig, ProxyHost},
            isolation::platform_backend,
            layout::SandboxLayout,
        },
    },
    harness::{
        Described,
        adapted::{Probing, protocol::Choice},
    },
    runner::{
        AdapterSpec, CallContext, CloseOutcome, CloseWhen, DurableOutput, EphemeralOutput,
        GivenBack, HostCall, InterruptOutcome, ProviderSpec, Runtime, Session, SessionOutput,
        SignInSpec, StartResult, StartSession, client::Runners, multi_runtime::SandboxHandle,
    },
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::Permissions,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, watch},
};

const REAL: &str = "sk-the-real-one";
const AT: &str = "https://gateway.meh/v1";
const MODEL: &str = "acme/one";
const NOT_ITS_OWN: &str = "ABOVE THE REPOSITORY";

struct Agent {
    adapter: PathBuf,
    program: PathBuf,
    api: Api,
    always_has_tools: bool,
}

struct Gate(watch::Sender<bool>);

impl Default for Gate {
    fn default() -> Self {
        Self(watch::Sender::new(true))
    }
}

impl Gate {
    fn shuts(&self) {
        self.0.send_replace(false);
    }

    fn opens(&self) {
        self.0.send_replace(true);
    }

    async fn passes(&self) {
        let _ = self.0.subscribe().wait_for(|is_open| *is_open).await;
    }
}

#[derive(Default)]
struct Meh {
    called: Mutex<Vec<(String, Value)>>,
    gate: Arc<Gate>,
}

impl HostCall for Meh {
    fn call(&self, _: ThreadId, _: CallContext, name: String, asked: Value) -> Work<Value> {
        self.called.lock().unwrap().push((name, asked));
        let gate = self.gate.clone();
        Box::pin(async move {
            gate.passes().await;
            json!({"content": [{"type": "text", "text": "noted"}]})
        })
    }
}

#[derive(Default)]
struct Service {
    heard: Mutex<Vec<(String, Value)>>,
    gate: Gate,
    refuses: Mutex<Option<&'static str>>,
}

impl Service {
    async fn answers(&self, api: Api, headers: HeaderMap, asked: Value) -> Response {
        let key = headers["authorization"].to_str().unwrap().to_owned();
        let asked = match api {
            Api::Responses => as_a_chat(&asked),
            _ => asked,
        };
        let said = match api {
            Api::Responses => responds(&answer(&asked)),
            _ => chats(&asked, &answer(&asked)),
        };
        self.heard.lock().unwrap().push((key, asked));
        let refuses = *self.refuses.lock().unwrap();
        if let Some(why) = refuses {
            let error = Json(json!({"error": {"message": why}}));
            return (StatusCode::UNAUTHORIZED, error).into_response();
        }
        self.gate.passes().await;
        ([("content-type", "text/event-stream")], said).into_response()
    }

    fn last_from_people(&self) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        let (_, asked) = heard.last().expect("the model was asked");
        let all = asked["messages"].as_array().unwrap().iter();
        all.filter(|it| it["role"] == "user").map(words).collect()
    }

    fn was_asked(&self, text: &str) -> bool {
        let heard = self.heard.lock().unwrap();
        heard
            .iter()
            .any(|(_, asked)| asked.to_string().contains(text))
    }
}

fn words(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        parts => {
            let parts = parts.as_array().into_iter().flatten();
            parts.filter_map(|part| part["text"].as_str()).collect()
        }
    }
}

enum Answer {
    Calls {
        id: String,
        tool: String,
        given: String,
    },
    Says(String),
}

fn as_a_chat(asked: &Value) -> Value {
    let is_from_people = |text: &str| !text.starts_with('<') && !text.starts_with("# AGENTS.md");
    let input = asked["input"].as_array().unwrap().iter();
    let messages = input.filter_map(|item| match item["type"].as_str() {
        Some("function_call_output") => Some(json!({"role": "tool", "content": item["output"]})),
        Some("message") => {
            let text = words(item);
            let is_meant = item["role"] != "user" || is_from_people(&text);
            is_meant.then(|| json!({"role": item["role"], "content": text}))
        }
        _ => None,
    });
    let tools = asked["tools"].as_array().into_iter().flatten();
    let tools = tools.flat_map(|tool| {
        let name = |its: &Value| its["name"].as_str().unwrap_or_default().to_owned();
        let within = tool["tools"].as_array().into_iter().flatten();
        let within: Vec<_> = within
            .map(|its| format!("{}__{}", name(tool), name(its)))
            .collect();
        match within.is_empty() {
            true => vec![name(tool)],
            false => within,
        }
    });
    let tools = tools.map(|name| json!({"function": {"name": name}}));
    json!({"model": asked["model"], "messages": messages.collect::<Vec<_>>(),
        "tools": tools.collect::<Vec<_>>(), "as_sent": asked})
}

fn answer(asked: &Value) -> Answer {
    let messages = asked["messages"].as_array().unwrap();
    let people = messages.iter().filter(|it| it["role"] == "user");
    let last = people.clone().next_back().map(words).unwrap_or_default();
    let is_answered = messages.last().is_some_and(|it| it["role"] == "tool");
    let tools = asked["tools"].as_array().into_iter().flatten();
    let mut tools = tools.filter_map(|tool| tool["function"]["name"].as_str());
    let tells = tools.find(|name| name.ends_with("user_notify"));
    match tells {
        Some(tool) if last.starts_with("tell them") && !is_answered => Answer::Calls {
            id: format!("call_{}", people.count()),
            tool: tool.to_owned(),
            given: json!({"message": last}).to_string(),
        },
        _ => Answer::Says(format!("heard {}", people.count())),
    }
}

fn responds(answer: &Answer) -> String {
    let said = match answer {
        Answer::Calls { id, tool, given } => {
            let (server, name) = tool.rsplit_once("__").unwrap();
            json!({"type": "function_call", "id": "f", "call_id": id, "namespace": server,
                "name": name, "arguments": given})
        }
        Answer::Says(text) => json!({"type": "message", "role": "assistant", "id": "m",
            "content": [{"type": "output_text", "text": text}]}),
    };
    let usage = json!({"input_tokens": 9, "input_tokens_details": {"cached_tokens": 0},
        "output_tokens": 2, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 11});
    let events = [
        json!({"type": "response.created", "response": {"id": "r"}}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": said}),
        json!({"type": "response.completed", "response": {"id": "r", "usage": usage}}),
    ];
    let line = |event: &Value| {
        let kind = event["type"].as_str().unwrap();
        format!("event: {kind}\ndata: {event}\n\n")
    };
    events.iter().map(line).collect()
}

fn chats(asked: &Value, answer: &Answer) -> String {
    let (delta, end) = match answer {
        Answer::Calls { id, tool, given } => {
            let call = json!({"name": tool, "arguments": given});
            let call = json!({"index": 0, "id": id, "type": "function", "function": call});
            let delta = json!({"role": "assistant", "tool_calls": [call]});
            (delta, "tool_calls")
        }
        Answer::Says(text) => (json!({"role": "assistant", "content": text}), "stop"),
    };
    let usage = json!({"prompt_tokens": 9, "completion_tokens": 2, "total_tokens": 11});
    let chunk = |delta: Value, end: Value| {
        let choice = json!({"index": 0, "delta": delta, "finish_reason": end});
        let said = json!({"id": "c", "object": "chat.completion.chunk", "model": asked["model"],
            "choices": [choice], "usage": usage});
        format!("data: {said}\n\n")
    };
    let end = chunk(json!({}), json!(end));
    format!("{}{end}data: [DONE]\n\n", chunk(delta, Value::Null))
}

async fn serves(folder: &meh_testing::TestDir, service: Arc<Service>) -> (PathBuf, SocketAddr) {
    let answers = |api: Api| {
        let service = service.clone();
        post(
            move |headers: HeaderMap, Json(asked): Json<Value>| async move {
                service.answers(api, headers, asked).await
            },
        )
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let its = folder.join("provider");
    std::fs::create_dir_all(&its).unwrap();
    let config = GatewayCertificate::load_or_create(&its).unwrap();
    let config = Arc::new(config.server_config().unwrap());
    let listener = encrypt(listener, config.into(), None).unwrap();
    let at = listener.address;
    let pem = STANDARD.encode(std::fs::read(its.join("gateway.crt")).unwrap());
    let pem = format!("-----BEGIN CERTIFICATE-----\n{pem}\n-----END CERTIFICATE-----\n");
    let roots = folder.write("roots.pem", &pem);
    let mehd = [
        "#!/bin/sh".to_owned(),
        format!("export SSL_CERT_FILE='{}'", roots.display()),
        format!("export MEH_PRETEND_INTERNET={at}"),
        "export MEH_PRETEND_ALWAYS_SAYS_GO_ON=1".to_owned(),
        format!("exec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_mehd")),
    ];
    let mehd = folder.write("mehd", mehd.join("\n"));
    std::fs::set_permissions(&mehd, Permissions::from_mode(0o700)).unwrap();
    let router = Router::new()
        .route("/v1/chat/completions", answers(Api::ChatCompletions))
        .route("/v1/responses", answers(Api::Responses));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (mehd, at)
}

struct Owner {
    api: Api,
}

impl ProxyHost for Owner {
    fn branch(&self, _: ThreadId) -> Option<String> {
        None
    }

    fn model_key(&self, _: ProfileId) -> Reply<'_, String> {
        Box::pin(async { Ok(REAL.to_owned()) })
    }

    fn on_blocked(&self, _: ThreadId, _: BlockedRequest) {}

    fn on_git_push(&self, _: ThreadId) {}
}

impl Landlord for Owner {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        let its = json!({
            "apis": {(named(self.api)): {"url": AT}},
            "models": {"url": format!("{AT}/models")},
            "check": {"url": format!("{AT}/key")},
        });
        let provider: Provider = serde_json::from_value(its).unwrap();
        let account = Account::at_provider("acme", KeyId::made_at(1), REAL);
        let models =
            Described::default().gets_to_its_models(small_agent(), &account, Some(&provider));
        Ok(EgressProxyConfig {
            dev_server_port: None,
            thread,
            profile: ProfileId::made_at(1),
            repository: "acme/api".to_owned(),
            models: models.unwrap(),
        })
    }
}

fn named(api: Api) -> String {
    let its = serde_json::to_value(api).unwrap();
    its.as_str().unwrap().to_owned()
}

fn small_agent() -> Harness {
    Harness::added("small-agent").unwrap()
}

fn in_a_sandbox(folder: &Path, agent: &Agent, internet: SocketAddr) -> Arc<SandboxLauncher> {
    let person = PathBuf::from(std::env::var("HOME").unwrap());
    let node = real_node().canonicalize().unwrap();
    let grounds = Grounds {
        home: Home(folder.join("meh")),
        program: PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        agents: [&agent.adapter, &agent.program, &node]
            .map(|file| file.canonicalize().unwrap().parent().unwrap().to_owned())
            .into(),
        isolation: platform_backend(person.clone()),
        person,
        landlord: Arc::new(Owner { api: agent.api }),
        internet: leads_to(internet),
    };
    let thread = ThreadId::made_at(1);
    let instance = SandboxInstance {
        room: SandboxLayout::for_thread(&folder.join("rooms"), thread),
        store: folder.join("stores/acme/api.git"),
        repository: "acme/api".to_owned(),
    };
    instance.room.create_dirs().unwrap();
    let work = folder.join("work");
    Arc::new(SandboxLauncher::new(
        Arc::new(grounds),
        thread,
        instance,
        work,
    ))
}

struct Place<'a> {
    agent: &'a Agent,
    folder: meh_testing::TestDir,
    thread: ThreadId,
    internet: SocketAddr,
    service: Arc<Service>,
    meh: Arc<Meh>,
    runners: Arc<Runners>,
    sandbox: Option<Arc<SandboxLauncher>>,
    account: Option<Account>,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.runners.kill_spawned_now();
    }
}

impl<'a> Place<'a> {
    async fn of(agent: &'a Agent) -> Self {
        Self::made(agent, false).await
    }

    async fn made(agent: &'a Agent, has_a_sandbox: bool) -> Self {
        let folder = meh_testing::TestDir::new();
        std::fs::create_dir_all(folder.join("work")).unwrap();
        for name in ["AGENTS.md", "CLAUDE.md"] {
            folder.write(name, NOT_ITS_OWN);
        }
        let service = Arc::<Service>::default();
        let (mehd, internet) = serves(&folder, service.clone()).await;
        let home = Home(folder.join("meh"));
        std::fs::create_dir_all(&home.0).unwrap();
        let meh = Arc::<Meh>::default();
        let sandbox = has_a_sandbox.then(|| in_a_sandbox(&folder, agent, internet));
        let runners = match &sandbox {
            Some(sandbox) => Runners::started_by(
                sandbox.clone(),
                sandbox.socket_dir(),
                meh.clone(),
                Version::own(),
            ),
            None => Runners::new(home, mehd, meh.clone()),
        };
        runners.attach_all(false).await.unwrap();
        runners.begin_all(BTreeMap::new(), BTreeMap::new()).await;
        Self {
            agent,
            folder,
            thread: ThreadId::made_at(1),
            internet,
            service,
            meh,
            runners,
            sandbox,
            account: None,
        }
    }

    fn provider(&self) -> ProviderSpec {
        let api = named(self.agent.api);
        let model = json!({"id": MODEL, "name": "One", "apis": [api]});
        let spec = json!({
            "id": "acme", "name": "Acme", "key": REAL, "offers": [model],
            "apis": {(api): AT},
        });
        serde_json::from_value(spec).unwrap()
    }

    fn sign_in(&self) -> SignInSpec {
        let kept_in = self.folder.join("signed-in");
        match &self.account {
            Some(who) => SignInSpec {
                who: Some(who.clone()),
                kept_in: Some(kept_in),
                ..SignInSpec::default()
            },
            None => SignInSpec {
                provider: Some(self.provider()),
                ..SignInSpec::default()
            },
        }
    }

    fn adapter(&self) -> AdapterSpec {
        let spec = json!({
            "protocol": if self.account.is_some() { 2 } else { 1 },
            "name": "The agent",
            "command": real_node(),
            "args": [self.agent.adapter],
            "keeps_in": self.folder.join("kept"),
        });
        serde_json::from_value(spec).unwrap()
    }

    async fn starts(&self, resume: Option<&str>) -> Talks {
        match self.tries_to_start(resume).await {
            StartResult::Started(its) => Talks {
                session: its.session,
                id: its.id,
                outputs: its.outputs,
                said: vec![],
                left: vec![],
                between_steps: None,
            },
            StartResult::Failed(why) => panic!("{why}"),
            _ => panic!("it should start"),
        }
    }

    async fn tries_to_start(&self, resume: Option<&str>) -> StartResult {
        let spec = json!({
            "thread": self.thread,
            "harness": small_agent(),
            "program": {"path": self.agent.program, "version": null},
            "adapter": self.adapter(),
            "sign_in": self.sign_in(),
            "folder": self.folder.join("work"),
            "resume": resume,
            "choice": {"model": MODEL},
            "path": std::env::var("PATH").ok(),
            "instructions": "",
            "tools": [{"name": "user_notify", "description": "Tell them", "inputSchema": {"type": "object"}}],
        });
        let mut spec: StartSession = serde_json::from_value(spec).unwrap();
        if let Some(sandbox) = &self.sandbox {
            spec = sandbox.clone().prepare_session(spec).await.unwrap();
            assert!(!format!("{:?}", spec.sign_in).contains(REAL));
        }
        self.runners.start_session(spec, None).await.unwrap()
    }

    async fn probes(&self) -> Probing {
        let program = Program {
            path: self.agent.program.clone(),
            ..Program::default()
        };
        self.probes_with(program).await
    }

    async fn probes_with(&self, program: Program) -> Probing {
        let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
        let internet = Internet::pretend(self.internet, trusting);
        let path = std::env::var("PATH").unwrap();
        let environment = BTreeMap::from([("PATH".to_owned(), path)]);
        let adapter = self.adapter();
        let sign_in = self.sign_in();
        let probing = Probing::begin(&adapter, Some(&sign_in), program, internet, &environment);
        probing.await.unwrap()
    }

    async fn what_was_heard(&self, session: &str) -> Vec<String> {
        let probing = self.probes().await;
        let asks = Asks {
            thread: self.thread,
            profile: ProfileId::made_at(1),
            session: session.to_owned(),
            handovers: vec!["m1".to_owned(), "m2".to_owned()],
            last_known: None,
        };
        let known = probing.probe.what_it_heard(&asks).await.unwrap();
        probing.end().await;
        match known {
            Known::Has {
                handovers,
                would_show_the_rest: true,
            } => handovers,
            known => panic!("it can't say what it heard: {known:?}"),
        }
    }

    async fn the_model_is_asked(&self, text: &str) {
        meh_testing::until(async || self.service.was_asked(text), |was| *was).await;
    }

    async fn its_tool_runs(&self, times: usize) {
        let called = async || self.meh.called.lock().unwrap().len();
        meh_testing::until(called, |called| *called == times).await;
    }
}

struct Talks {
    session: Box<dyn Session>,
    id: String,
    outputs: mpsc::UnboundedReceiver<SessionOutput>,
    said: Vec<DurableOutput>,
    left: Vec<Reading>,
    between_steps: Option<(&'static str, &'static str)>,
}

fn ends_a_turn(output: &DurableOutput) -> Option<&TurnEnd> {
    match output {
        DurableOutput::Event(EventKind::TurnFinished { end, .. }) => Some(end),
        _ => None,
    }
}

impl Talks {
    async fn sends(&self, message: &str, text: &str) {
        let choice = ModelChoice {
            model: MODEL.into(),
            effort: None,
        };
        let content = [Block::text(text)];
        let sent = self.session.send(message, &content, &choice);
        sent.await.unwrap();
    }

    async fn steers(&self, message: &str, text: &str) {
        let content = [Block::text(text)];
        let steered = self.session.steer(message, &content).await;
        steered.unwrap();
    }

    async fn hears_until(&mut self, is_it: impl Fn(&DurableOutput) -> bool) {
        loop {
            let output = meh_testing::soon(self.outputs.recv()).await;
            let output = output.unwrap_or_else(|| panic!("it ended after {:?}", self.said));
            if output.is_a_finished_step() {
                if let Some((message, text)) = self.between_steps.take() {
                    self.steers(message, text).await;
                }
                self.session.may_go_on();
            }
            match output {
                SessionOutput::Durable(numbered) => {
                    let was_it = is_it(&numbered.output);
                    self.said.push(numbered.output);
                    if was_it {
                        return;
                    }
                }
                SessionOutput::Ephemeral(EphemeralOutput::Quota(left)) => self.left = left,
                SessionOutput::Ephemeral(_) => {}
            }
        }
    }

    async fn turn_ends(&mut self) -> TurnEnd {
        self.hears_until(|it| ends_a_turn(it).is_some()).await;
        ends_a_turn(self.said.last().unwrap()).unwrap().clone()
    }

    async fn turn(&mut self, message: &str, text: &str) {
        self.sends(message, text).await;
        assert_eq!(self.turn_ends().await, TurnEnd::Finished, "{:?}", self.said);
        assert_eq!(self.times_heard(message), 1, "{:?}", self.said);
    }

    fn times_heard(&self, message: &str) -> usize {
        let is_it = |it: &&DurableOutput| matches!(it, DurableOutput::Heard { handover, .. } if handover == message);
        self.said.iter().filter(is_it).count()
    }

    async fn closes(&self) {
        let closing = async || self.session.close(CloseWhen::Idle).await.unwrap();
        meh_testing::until(closing, |it| *it == CloseOutcome::Closed).await;
    }
}

fn talks_about(folder: &Path, secret: &str) -> Vec<PathBuf> {
    let found = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let found = found.flat_map(|entry| {
        let (path, kind) = (entry.path(), entry.file_type().unwrap());
        let has_it = |path: &Path| {
            let bytes = std::fs::read(path).unwrap_or_default();
            let mut parts = bytes.windows(secret.len());
            parts.any(|its| its == secret.as_bytes())
        };
        match kind {
            kind if kind.is_dir() => talks_about(&path, secret),
            kind if kind.is_file() && has_it(&path) => vec![path],
            _ => vec![],
        }
    });
    found.collect()
}

impl Agent {
    async fn works_and_goes_on_where_it_was(&self, place: Place<'_>) {
        let mut talks = place.starts(None).await;
        talks.turn("m1", "tell them").await;
        let called = place.meh.called.lock().unwrap().clone();
        let expected = ("user_notify".to_owned(), json!({"message": "tell them"}));
        assert_eq!(called, [expected]);
        let events = talks.said.iter().filter_map(|it| match it {
            DurableOutput::Event(event) => Some(event),
            _ => None,
        });
        let mut steps = events.clone().filter(|it| matches!(it, EventKind::Step(_)));
        assert_eq!(steps.next(), None, "a note shows itself");
        let replies = events.clone().filter_map(|it| match it {
            EventKind::AgentMessage { content, .. } => Some(content.clone()),
            _ => None,
        });
        assert_eq!(replies.collect::<Vec<_>>(), [[Block::text("heard 1")]]);
        let mut used = events.filter_map(|it| match it {
            EventKind::TurnFinished { usage, .. } => Some(usage.all),
            _ => None,
        });
        let used = used.next().unwrap();
        assert_eq!((used.input, used.output), (18, 4), "two answers of 9 and 2");
        talks.closes().await;
        let left = place
            .runners
            .stop_leftover_processes(place.thread, None)
            .await;
        assert_eq!(left.unwrap(), Vec::<String>::new());

        let mut again = place.starts(Some(&talks.id)).await;
        assert_eq!(again.id, talks.id);
        again.turn("m2", "and now").await;
        assert_eq!(place.service.last_from_people(), ["tell them", "and now"]);
        let heard = place.service.heard.lock().unwrap().clone();
        let has_the_key = |(key, _): &(String, Value)| *key == format!("Bearer {REAL}");
        assert!(heard.iter().all(has_the_key));
        assert!(!place.service.was_asked(NOT_ITS_OWN));
        let given = talks_about(&place.folder, REAL);
        assert!(given.is_empty(), "{given:?}");
    }

    async fn works_in_a_sandbox(&self) {
        let place = Place::made(self, true).await;
        self.works_and_goes_on_where_it_was(place).await;
    }

    async fn takes_a_message_while_it_works(&self) {
        let place = Place::of(self).await;
        let mut talks = place.starts(None).await;
        place.meh.gate.shuts();
        talks.sends("m1", "tell them").await;
        place.its_tool_runs(1).await;
        talks.steers("m2", "also this").await;
        assert_eq!(talks.times_heard("m2"), 0);
        place.meh.gate.opens();
        assert_eq!(talks.turn_ends().await, TurnEnd::Finished);
        assert_eq!(talks.times_heard("m2"), 1, "{:?}", talks.said);
        assert_eq!(place.service.last_from_people(), ["tell them", "also this"]);

        place.meh.gate.shuts();
        talks.sends("m3", "tell them more").await;
        place.its_tool_runs(2).await;
        talks.steers("m4", "never mind").await;
        let given = talks.session.give_back("m4").await.unwrap();
        assert_eq!(given, GivenBack::Back);
        place.meh.gate.opens();
        talks.turn_ends().await;
        talks.turn("m5", "last").await;
        assert_eq!(talks.times_heard("m4"), 0);
        assert!(!place.service.was_asked("never mind"));
    }

    async fn hears_between_two_steps_what_waits(&self) {
        let place = Place::of(self).await;
        let mut talks = place.starts(None).await;
        talks.between_steps = Some(("m2", "and this"));
        talks.turn("m1", "tell them").await;
        assert_eq!(talks.times_heard("m2"), 1, "{:?}", talks.said);
        assert_eq!(place.service.last_from_people(), ["tell them", "and this"]);
        let questions = place.service.heard.lock().unwrap().len();
        assert_eq!(questions, 2, "it was in the very next one");
    }

    async fn stops_and_drops_what_it_hasnt_read(&self) {
        let place = Place::of(self).await;
        let mut talks = place.starts(None).await;
        place.meh.gate.shuts();
        talks.sends("m1", "tell them").await;
        place.its_tool_runs(1).await;
        talks.steers("m2", "unread").await;
        let stopped = talks.session.interrupt(true).await.unwrap();
        assert_eq!(stopped, InterruptOutcome::Interrupted);
        assert_eq!(talks.turn_ends().await, TurnEnd::Interrupted);
        let dropped = DurableOutput::Dropped("m2".to_owned());
        assert!(talks.said.contains(&dropped), "{:?}", talks.said);
        place.meh.gate.opens();
        talks.turn("m3", "go on").await;
        assert_eq!(place.service.last_from_people(), ["tell them", "go on"]);
    }

    async fn says_why_the_service_refused(&self) {
        let place = Place::of(self).await;
        let mut talks = place.starts(None).await;
        *place.service.refuses.lock().unwrap() = Some("no such key");
        talks.sends("m1", "hello").await;
        let TurnEnd::Failed { error } = talks.turn_ends().await else {
            panic!("it should fail: {:?}", talks.said);
        };
        assert!(error.contains("no such key"), "{error}");
        *place.service.refuses.lock().unwrap() = None;
        talks.turn("m2", "again").await;
    }

    async fn loses_nothing_when_it_is_killed(&self, stage: Stage) {
        let place = Place::of(self).await;
        let mut talks = place.starts(None).await;
        talks.turn("m1", "first").await;
        match stage {
            Stage::AtOnce => talks.sends("m2", "second").await,
            Stage::WhileTheModelThinks => {
                place.service.gate.shuts();
                talks.sends("m2", "second").await;
                place.the_model_is_asked("second").await;
            }
            Stage::WhileAToolRuns => {
                place.meh.gate.shuts();
                talks.sends("m2", "tell them, second").await;
                place.its_tool_runs(1).await;
            }
            Stage::OnceItAnswered => talks.turn("m2", "second").await,
        }
        let threads = [place.thread];
        let killed = place.runners.stop_processes(&threads, None);
        killed.await.unwrap();
        let has_ended = |it: &DurableOutput| matches!(it, DurableOutput::Ended { .. });
        talks.hears_until(has_ended).await;
        place.service.gate.opens();
        place.meh.gate.opens();

        let heard = place.what_was_heard(&talks.id).await;
        assert!(heard.contains(&"m1".to_owned()));
        let was_heard = heard.contains(&"m2".to_owned());
        assert!(was_heard || stage == Stage::AtOnce, "{stage:?}: {heard:?}");
        let mut again = place.starts(Some(&talks.id)).await;
        match was_heard {
            true => again.turn("m3", "go on").await,
            false => again.turn("m2", "second").await,
        }
        let people = place.service.last_from_people();
        let times = people.iter().filter(|text| text.contains("second")).count();
        assert_eq!(times, 1, "{stage:?}: {people:?}");
    }

    async fn answers_without_a_session(&self) {
        let place = Place::of(self).await;
        let program = Program {
            path: place.agent.program.clone(),
            ..Program::default()
        };
        let in_use = Arc::downgrade(&program.in_use);
        let probing = place.probes_with(program).await;
        let probe = &probing.probe;
        let models = probe.models().await.unwrap();
        let models: Vec<_> = models.iter().map(|it| it.id.as_str()).collect();
        assert_eq!(models, [MODEL]);
        let choice = Choice {
            model: MODEL.to_owned(),
            effort: None,
        };
        let said = probe.answer_once("name this", choice).await.unwrap();
        assert_eq!(said, "heard 1");
        let (_, asked) = place.service.heard.lock().unwrap().last().cloned().unwrap();
        let has_none = asked["tools"].as_array().is_none_or(Vec::is_empty);
        assert!(has_none || self.always_has_tools);

        let gone = "00000000-0000-4000-8000-000000000000";
        assert!(probe.files(gone).await.unwrap().records.is_empty());
        let asks = Asks {
            thread: place.thread,
            profile: ProfileId::made_at(1),
            session: gone.to_owned(),
            handovers: vec!["m1".to_owned()],
            last_known: None,
        };
        let known = probe.what_it_heard(&asks).await.unwrap();
        assert_eq!(known, Known::NoSession);

        let mut talks = place.starts(None).await;
        talks.turn("m1", "hello").await;
        talks.closes().await;
        let files = probe.files(&talks.id).await.unwrap();
        assert!(!files.records.is_empty());
        assert!(files.records.iter().all(|path| path.exists()));
        assert!(in_use.upgrade().is_some());
        probing.end().await;
        assert!(in_use.upgrade().is_none());
    }

    async fn passes(&self) {
        tokio::join!(
            async {
                let place = Place::of(self).await;
                self.works_and_goes_on_where_it_was(place).await;
            },
            self.takes_a_message_while_it_works(),
            self.hears_between_two_steps_what_waits(),
            self.stops_and_drops_what_it_hasnt_read(),
            self.says_why_the_service_refused(),
            self.answers_without_a_session(),
            self.loses_nothing_when_it_is_killed(Stage::AtOnce),
            self.loses_nothing_when_it_is_killed(Stage::WhileTheModelThinks),
            self.loses_nothing_when_it_is_killed(Stage::WhileAToolRuns),
            self.loses_nothing_when_it_is_killed(Stage::OnceItAnswered),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    AtOnce,
    WhileTheModelThinks,
    WhileAToolRuns,
    OnceItAnswered,
}

fn small() -> Agent {
    let adapter = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all/adapted/agent.mjs");
    let program = adapter.clone();
    Agent {
        adapter,
        program,
        api: Api::ChatCompletions,
        always_has_tools: false,
    }
}

fn pi() -> Scoped<Agent> {
    let shipped = meh_testing::TestDir::new();
    for (name, text) in meh_bundle::package("pi").files {
        std::fs::write(shipped.join(name), &*text).unwrap();
    }
    let fetched = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agents/commands/pi");
    let program = fetched.canonicalize().unwrap();
    shipped.holds(|shipped| Agent {
        adapter: shipped.join("adapter.mjs"),
        program,
        api: Api::ChatCompletions,
        always_has_tools: false,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_agent_does_all_that_meh_asks_of_one() {
    small().passes().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_agent_works_in_a_sandbox() {
    needs_a_sandbox().await;
    small().works_in_a_sandbox().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn pi_does_all_that_meh_asks_of_an_agent() {
    pi().passes().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn pi_works_in_a_sandbox() {
    needs_a_sandbox().await;
    pi().works_in_a_sandbox().await;
}
