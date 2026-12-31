use meh_acp::default_mcp_tool_parser;
use meh_acp_bridge::{Bridge, Host, Options, Quirks, Steering, start};
use meh_acp_client::AcpAgent;
use meh_harness::{LiveAgent, NotSent, Output, Work, rpc};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, StepMcpSource, StepStatus, TurnEnd},
};
use meh_testing::soon;
use serde_json::{Value, json};
use tokio::{
    io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, WriteHalf, duplex, split,
    },
    sync::mpsc,
};

const SESSION: &str = "b5c0";

struct Copilot {
    to_client: WriteHalf<DuplexStream>,
    heard: Lines<BufReader<tokio::io::ReadHalf<DuplexStream>>>,
}

struct NoProcess;

impl Host for NoProcess {
    fn end(&self) -> Work<()> {
        Box::pin(async {})
    }
}

impl Copilot {
    async fn says(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.to_client.write_all(line.as_bytes()).await.unwrap();
    }

    async fn hears(&mut self, method: &str) -> Value {
        let line = soon(self.heard.next_line()).await.unwrap().unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(message["method"], method, "{message}");
        message
    }

    async fn hears_reply(&mut self) -> Value {
        let line = soon(self.heard.next_line()).await.unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn replies(&mut self, asked: &Value, result: Value) {
        let reply = json!({"jsonrpc": "2.0", "id": asked["id"], "result": result});
        self.says(reply).await;
    }

    async fn updates(&mut self, update: Value) {
        let params = json!({"sessionId": SESSION, "update": update});
        self.says(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
    }

    async fn writes(&mut self, text: &str) {
        let content = json!({"type": "text", "text": text});
        self.updates(json!({"sessionUpdate": "agent_message_chunk", "content": content}))
            .await;
    }

    async fn initializes(&mut self) {
        let asked = self.hears("initialize").await;
        assert_eq!(
            asked["params"]["clientCapabilities"]["elicitation"]["form"],
            json!({})
        );
        assert!(!asked.to_string().contains("tools.meh"), "{asked}");
        self.replies(
            &asked,
            json!({
                "protocolVersion": 1,
                "_meta": {"steering": {"supported": true}},
                "agentCapabilities": {
                    "loadSession": true,
                    "promptCapabilities": {"image": true, "embeddedContext": true},
                    "sessionCapabilities": {"close": {}, "list": {}}
                }
            }),
        )
        .await;
    }
}

fn config(model: &str, effort: &str) -> Value {
    json!({"sessionId": SESSION, "configOptions": [
        {"id": "model", "category": "model", "currentValue": model,
            "options": [{"value": "gpt-a"}, {"value": "gpt-b"}]},
        {"id": "reasoning_effort", "category": "thought_level", "currentValue": effort,
            "options": [{"value": "medium"}, {"value": "high"}]}
    ]})
}

fn choice(model: &str) -> ModelChoice {
    ModelChoice {
        model: model.to_owned(),
        effort: Some("high".to_owned()),
    }
}

struct Session {
    agent: AcpAgent<Bridge>,
    outputs: mpsc::UnboundedReceiver<Output>,
}

impl Session {
    async fn until(&mut self, is_it: impl Fn(&Output) -> bool) -> Vec<Output> {
        let mut all = vec![];
        while !all.last().is_some_and(&is_it) {
            all.push(soon(self.outputs.recv()).await.unwrap());
        }
        all
    }
}

fn ends(output: &Output) -> bool {
    matches!(
        output,
        Output::Event(EventKind::TurnFinished { .. }) | Output::TurnFinished { .. }
    )
}

async fn opened(resume: Option<&str>, opens: impl AsyncFnOnce(&mut Copilot)) -> (Session, Copilot) {
    let (ours, its) = duplex(64 * 1024);
    let (reader, writer) = split(ours);
    let (heard, to_client) = split(its);
    let mut copilot = Copilot {
        to_client,
        heard: BufReader::new(heard).lines(),
    };
    let (peer, incoming) = rpc::connect(reader, writer, None);
    let mut quirks = Quirks::new(
        "Copilot",
        default_mcp_tool_parser(vec!["my__linear".into()]),
    );
    quirks.steering = Steering::Extension;
    quirks.capabilities.steer = true;
    quirks.has_forms = true;
    let options = Options {
        folder: "/work".into(),
        resume: resume.map(str::to_owned),
        choice: choice("gpt-a"),
        servers: vec![],
        additional_directories: vec![],
        auth_method: None,
        client_version: "1".to_owned(),
    };
    let serves = async {
        copilot.initializes().await;
        opens(&mut copilot).await;
    };
    let (started, ()) = tokio::join!(start(peer, incoming, options, quirks, NoProcess), serves);
    let started = started.map_err(|error| error.to_string()).unwrap();
    let session = Session {
        agent: started.agent,
        outputs: started.outputs,
    };
    (session, copilot)
}

async fn created() -> (Session, Copilot) {
    opened(None, async |copilot| {
        let asked = copilot.hears("session/new").await;
        copilot.replies(&asked, config("gpt-a", "high")).await;
    })
    .await
}

fn heard<'a>(outputs: &'a [Output]) -> Vec<&'a str> {
    let heard = |it: &'a Output| match it {
        Output::Heard { handover, .. } => Some(handover.as_str()),
        _ => None,
    };
    outputs.iter().filter_map(heard).collect()
}

#[tokio::test]
async fn it_works_asks_is_steered_and_counts_what_it_used() {
    let (session, mut copilot) = created().await;
    assert!(session.agent.capabilities().steer);
    let text = [Block::text("Find it")];
    let sent = tokio::spawn(async move {
        let sent = session.agent.send("h-1", &text, &choice("gpt-b")).await;
        (sent, session)
    });
    let asked = copilot.hears("session/set_config_option").await;
    assert_eq!(asked["params"]["configId"], "model");
    copilot.replies(&asked, config("gpt-b", "high")).await;
    let prompt = copilot.hears("session/prompt").await;
    assert_eq!(prompt["params"]["prompt"][0]["text"], "Find it");
    assert!(prompt["params"]["_meta"].is_null());
    let (sent, mut session) = sent.await.unwrap();
    assert_eq!(sent, Ok(()));

    let tool = json!({"sessionUpdate": "tool_call", "toolCallId": "t1",
        "title": "my__linear-find", "kind": "other", "status": "in_progress",
        "rawInput": {"query": "login"}});
    copilot.updates(tool).await;
    let options = json!([{"optionId": "once", "kind": "allow_once", "name": "Allow"}]);
    let permission = json!({"sessionId": SESSION, "options": options, "toolCall": {}});
    copilot
        .says(
            json!({"jsonrpc": "2.0", "id": 7, "method": "session/request_permission",
            "params": permission}),
        )
        .await;
    let allowed = copilot.hears_reply().await;
    assert_eq!(allowed["result"]["outcome"]["optionId"], "once");
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1",
        "status": "completed"});
    copilot.updates(done).await;
    let schema = json!({"type": "object", "properties": {
        "port": {"type": "string", "title": "Port?", "enum": ["7433", "8080"]}}});
    copilot
        .says(
            json!({"jsonrpc": "2.0", "id": 8, "method": "elicitation/create", "params":
            {"sessionId": SESSION, "mode": "form", "message": "Port?", "requestedSchema": schema}}),
        )
        .await;
    let is_question = |it: &Output| matches!(it, Output::FormQuestion(_));
    let before = session.until(is_question).await;
    assert_eq!(heard(&before), ["h-1"]);
    let mut steps = before.iter().filter_map(|it| match it {
        Output::Event(EventKind::Step(step)) => Some(step),
        _ => None,
    });
    let step = steps.next_back().unwrap();
    assert_eq!(step.status, StepStatus::Done);
    let source = &step.mcp.as_ref().unwrap().source;
    assert!(matches!(source, StepMcpSource::Server { name } if name == "my__linear"));
    let Some(Output::FormQuestion(EventKind::Asked { id, choices, .. })) = before.last() else {
        panic!("it asked nothing");
    };
    assert_eq!(choices, &["7433", "8080"]);
    session.agent.answer(*id, "8080").await.unwrap();
    let answer = copilot.hears_reply().await;
    assert_eq!(answer["result"]["content"]["port"], "8080");

    let more = [Block::text("Also the logs")];
    let (steered, ()) = tokio::join!(session.agent.steer("h-2", &more), async {
        let steer = copilot.hears("_session/steering").await;
        copilot
            .replies(&steer, json!({"outcome": "injected"}))
            .await;
    });
    assert_eq!(steered, Ok(()));
    let (steered, ()) = tokio::join!(session.agent.steer("h-3", &more), async {
        let steer = copilot.hears("_session/steering").await;
        copilot
            .replies(&steer, json!({"outcome": "promptRequired"}))
            .await;
    });
    assert_eq!(steered, Err(NotSent::Stopped));
    copilot.writes("Done.").await;
    let usage = json!({"inputTokens": 30, "outputTokens": 5, "cachedReadTokens": 10,
        "totalTokens": 35});
    copilot
        .replies(&prompt, json!({"stopReason": "end_turn", "usage": usage}))
        .await;
    let after = session.until(ends).await;
    assert!(after.iter().any(|it| {
        matches!(it, Output::Heard { handover, is_saved: false } if handover == "h-2")
    }));
    assert!(!heard(&after).contains(&"h-3"));
    let Some(Output::TurnFinished { end, usage, .. }) = after.last() else {
        panic!("{after:?}");
    };
    assert_eq!(*end, TurnEnd::Finished);
    let all = &usage.all;
    assert_eq!((all.input, all.cache_read, all.output), (20, 10, 5));
    assert!(session.agent.can_rest());
}

#[tokio::test]
async fn it_is_interrupted_and_closed() {
    let (mut session, mut copilot) = created().await;
    let text = [Block::text("Go")];
    let sent = session.agent.send("h-1", &text, &choice("gpt-a")).await;
    assert_eq!(sent, Ok(()));
    let prompt = copilot.hears("session/prompt").await;
    copilot.writes("On it").await;
    session.agent.interrupt().await.unwrap();
    copilot.hears("session/cancel").await;
    copilot
        .replies(&prompt, json!({"stopReason": "cancelled"}))
        .await;
    let outputs = session.until(ends).await;
    let Some(Output::Event(EventKind::TurnFinished { end, .. })) = outputs.last() else {
        panic!("{outputs:?}");
    };
    assert_eq!(*end, TurnEnd::Interrupted);
    let (closed, ()) = tokio::join!(session.agent.close(), async {
        let close = copilot.hears("session/close").await;
        copilot.replies(&close, json!({})).await;
    });
    closed.unwrap();
}

#[tokio::test]
async fn it_loads_a_session_without_telling_it_again() {
    let (mut session, mut copilot) = opened(Some(SESSION), async |copilot| {
        let asked = copilot.hears("session/load").await;
        copilot.writes("An old reply").await;
        copilot.replies(&asked, config("gpt-a", "high")).await;
    })
    .await;
    let text = [Block::text("Go on")];
    let sent = session.agent.send("h-1", &text, &choice("gpt-a")).await;
    assert_eq!(sent, Ok(()));
    let prompt = copilot.hears("session/prompt").await;
    copilot.writes("A new reply").await;
    copilot
        .replies(&prompt, json!({"stopReason": "end_turn"}))
        .await;
    let outputs = format!("{:?}", session.until(ends).await);
    assert!(outputs.contains("A new reply") && !outputs.contains("An old reply"));
}
