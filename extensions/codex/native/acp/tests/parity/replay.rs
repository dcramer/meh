use agent_client_protocol_schema::{
    MaybeUndefined,
    v2::{AgentNotification, AgentRequest, SessionUpdate, StateUpdate},
};
use meh_acp_client::{AcpAgent, Connection, FromAgent, Message};
use meh_codex::session::{Options, Session};
use meh_harness::{LiveAgent, NotSent, Output, Reply, test_clock};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice},
    id::QuestionId,
};
use meh_testing::comes_to_rest_while_paused;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, WriteHalf, duplex, split},
    sync::mpsc,
    task::JoinHandle,
    time::advance,
};

pub const BEGAN_MS: u64 = 1_798_677_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    Today,
    Acp { without: &'static str },
}

pub struct Case {
    pub name: String,
    pub on_plan: bool,
    pub steps: Vec<Value>,
}

pub fn recordings() -> Vec<Case> {
    let folder = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests");
    let files = fs::read_dir(folder.join("recordings")).unwrap();
    let mut cases: Vec<_> = files
        .map(|file| {
            let file = file.unwrap().path();
            let text = fs::read_to_string(&file).unwrap();
            let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
            Case {
                name: file.file_stem().unwrap().to_string_lossy().into_owned(),
                on_plan: false,
                steps: lines.collect(),
            }
        })
        .collect();
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(cases.len() > 35);
    cases
}

type Agent = Arc<dyn Drives>;
type Outputs = mpsc::UnboundedReceiver<Output>;

pub trait Drives: Send + Sync {
    fn send<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent>;
    fn interrupt(&self) -> Reply<'_, ()>;
    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()>;
    fn answer<'a>(&'a self, question: QuestionId, text: &'a str) -> Reply<'a, (), NotSent>;
    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent>;
    fn can_rest(&self) -> bool;
}

fn choice() -> ModelChoice {
    ModelChoice {
        model: "fake-model".to_owned(),
        effort: None,
    }
}

impl Drives for Session {
    fn send<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(Session::send(self, handover, content, &choice()).await?) })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { Ok(Session::steer(self, handover, content).await?) })
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        Box::pin(async { Session::interrupt(self).await.map_err(|e| e.to_string()) })
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        Box::pin(async {
            Session::stop_task(self, task)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn answer<'a>(&'a self, question: QuestionId, text: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(Session::answer(self, question, text)?) })
    }

    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async move { Ok(Session::dismiss(self, question, note)?) })
    }

    fn can_rest(&self) -> bool {
        Session::can_rest(self)
    }
}

impl<C: Connection + 'static> Drives for AcpAgent<C> {
    fn send<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async { LiveAgent::send(self, handover, content, &choice()).await })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        LiveAgent::steer(self, handover, content)
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        LiveAgent::interrupt(self)
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        LiveAgent::stop_task(self, task)
    }

    fn answer<'a>(&'a self, question: QuestionId, text: &'a str) -> Reply<'a, (), NotSent> {
        LiveAgent::answer(self, question, text)
    }

    fn dismiss<'a>(&'a self, question: QuestionId, note: &'a str) -> Reply<'a, (), NotSent> {
        LiveAgent::dismiss(self, question, note)
    }

    fn can_rest(&self) -> bool {
        LiveAgent::can_rest(self)
    }
}

type Stream = mpsc::UnboundedReceiver<FromAgent>;

fn leaves_out(mut stream: Stream, name: &'static str) -> Stream {
    let (tell, told) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(mut news) = stream.recv().await {
            if let FromAgent::Message(message) = &mut news
                && !name.is_empty()
                && !keeps(message, name)
            {
                continue;
            }
            let _ = tell.send(news);
        }
    });
    told
}

fn keeps(message: &mut Message, name: &str) -> bool {
    if let Message::Request { request, .. } = message
        && let AgentRequest::CreateElicitationRequest(asked) = &mut **request
        && let Some(meta) = &mut asked.meta
    {
        meta.remove(name);
    }
    let Message::Notification(notification) = message else {
        return true;
    };
    let AgentNotification::UpdateSessionNotification(news) = &mut **notification else {
        return true;
    };
    if let SessionUpdate::ToolCallUpdate(call) = &mut news.update
        && let MaybeUndefined::Value(meta) = &mut call.meta
    {
        meta.remove(name);
    }
    if let SessionUpdate::StateUpdate(state) = &mut news.update {
        let mut json = serde_json::to_value(&*state).unwrap();
        if let Some(listed) = json["background"].as_array_mut() {
            listed.retain(|item| item["type"] != name);
            for item in listed {
                if let Some(meta) = item["_meta"].as_object_mut() {
                    meta.remove(name);
                }
            }
        }
        *state = serde_json::from_value::<StateUpdate>(json).unwrap();
    }
    !matches!(&news.update, SessionUpdate::Other(other) if other.session_update == name)
}

struct Codex {
    to_agent: Option<WriteHalf<DuplexStream>>,
    from_agent: mpsc::UnboundedReceiver<Value>,
    waiting: Vec<(String, Value)>,
    holds_skills: bool,
    held: Vec<Value>,
    thread: String,
}

impl Codex {
    fn new(thread: &str) -> (Self, DuplexStream) {
        let (theirs, ours) = duplex(1 << 20);
        let (reader, writer) = split(theirs);
        let (heard, from_agent) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = heard.send(serde_json::from_str(&line).unwrap());
            }
        });
        let codex = Self {
            to_agent: Some(writer),
            from_agent,
            waiting: vec![],
            holds_skills: false,
            held: vec![],
            thread: thread.to_owned(),
        };
        (codex, ours)
    }

    async fn write(&mut self, message: &Value) {
        if let Some(writer) = &mut self.to_agent {
            let line = format!("{message}\n");
            let _ = writer.write_all(line.as_bytes()).await;
        }
    }

    fn setup_reply(&self, method: &str) -> Option<Value> {
        Some(match method {
            "thread/start" | "thread/resume" => json!({"thread": {"id": self.thread}}),
            "config/read" => json!({"config": {}}),
            "skills/list" | "hooks/list" => json!({"data": []}),
            "initialize" => json!({}),
            _ => return None,
        })
    }

    async fn hears(&mut self) -> Vec<Value> {
        let mut sent = vec![];
        let mut is_quiet = false;
        while !std::mem::replace(&mut is_quiet, true) {
            comes_to_rest_while_paused().await;
            while let Ok(mut message) = self.from_agent.try_recv() {
                is_quiet = false;
                let method = message["method"].as_str().unwrap_or_default().to_owned();
                if let Some(result) = self.setup_reply(&method) {
                    let reply = json!({"id": message["id"], "result": result});
                    match self.holds_skills && method == "skills/list" {
                        true => self.held.push(reply),
                        false => self.write(&reply).await,
                    }
                } else if method != "initialized" {
                    let fields = message.as_object_mut().unwrap();
                    fields.remove("jsonrpc");
                    if !method.is_empty() {
                        let id = fields.remove("id").unwrap_or_default();
                        self.waiting.push((method, id));
                    }
                    sent.push(message);
                }
            }
        }
        sent
    }
}

pub struct Played {
    pub outputs: Vec<Output>,
    pub sent: Vec<Value>,
    pub rests: Vec<bool>,
    pub results: Vec<String>,
}

struct Player<'a> {
    case: &'a Case,
    by: By,
    codex: Option<Codex>,
    agent: Option<Agent>,
    from: Option<Outputs>,
    asked: HashMap<u64, String>,
    calls: Vec<(String, JoinHandle<String>)>,
    is_stopping_a_task: bool,
    at_ms: u64,
    played: Played,
}

impl Player<'_> {
    async fn settles(&mut self) {
        if let Some(codex) = &mut self.codex {
            self.played.sent.extend(codex.hears().await);
        }
        if let Some(from) = &mut self.from {
            while let Ok(output) = from.try_recv() {
                self.played.outputs.push(output);
            }
        }
    }

    async fn passes(&mut self, until_ms: u64) {
        while self.at_ms < until_ms {
            let step = (until_ms - self.at_ms).min(500);
            self.at_ms += step;
            test_clock::set(BEGAN_MS + self.at_ms);
            advance(Duration::from_millis(step)).await;
            self.settles().await;
        }
    }

    async fn starts(&mut self, params: &Value) {
        let resume = params["threadId"].as_str().map(str::to_owned);
        let replies = self.case.steps.iter();
        let thread = replies
            .filter_map(|line| line["codex"]["result"]["thread"]["id"].as_str())
            .next();
        let (codex, stream) = Codex::new(thread.unwrap_or("main"));
        self.codex = Some(codex);
        let (reader, writer) = split(stream);
        let options = Options {
            folder: "/work".into(),
            resume,
            choice: choice(),
            config: json!({"mcp_servers": {}}),
            skills: vec![],
            api_key: None,
            on_plan: self.case.on_plan,
        };
        let by = self.by;
        let starting = tokio::spawn(async move {
            match by {
                By::Today => {
                    let (session, outputs) = Session::start(reader, writer, options).await.unwrap();
                    (Arc::new(session) as Agent, outputs)
                }
                By::Acp { without } => {
                    let relay = |stream| leaves_out(stream, without);
                    let starting =
                        meh_codex_acp::start_through(reader, writer, options, None, relay);
                    let (agent, outputs) = starting.await.unwrap();
                    (Arc::new(agent) as Agent, outputs)
                }
            }
        });
        while !starting.is_finished() {
            self.settles().await;
        }
        let (agent, outputs) = starting.await.unwrap();
        (self.agent, self.from) = (Some(agent), Some(outputs));
    }

    fn calls<E: std::fmt::Debug + 'static>(
        &mut self,
        name: String,
        call: impl for<'a> FnOnce(&'a dyn Drives) -> Reply<'a, (), E> + Send + 'static,
    ) {
        let agent = self.agent.clone().unwrap();
        let called = tokio::spawn(async move { format!("{:?}", call(&*agent).await) });
        self.calls.push((name, called));
    }

    fn question(&self) -> QuestionId {
        let mut outputs = self.played.outputs.iter().rev();
        let asked = outputs.find_map(|output| match output {
            Output::Event(EventKind::Asked { id, .. })
            | Output::FormQuestion(EventKind::Asked { id, .. }) => Some(*id),
            _ => None,
        });
        asked.unwrap_or_else(|| QuestionId::made_at(0))
    }

    async fn asks(&mut self, meh: &Value) {
        let method = meh["method"].as_str().unwrap();
        let params = &meh["params"];
        if let Some(id) = meh["id"].as_u64() {
            self.asked.insert(id, method.to_owned());
        }
        let text = params["input"][0]["text"].as_str().unwrap_or_default();
        let content = vec![Block::text(text)];
        let handover = params["clientUserMessageId"].as_str();
        let handover = handover.unwrap_or_default().to_owned();
        let name = format!("{method} {handover}");
        match method {
            "thread/start" | "thread/resume" => self.starts(params).await,
            "turn/start" => self.calls(name, move |agent| {
                Box::pin(async move { agent.send(&handover, &content).await })
            }),
            "turn/steer" => self.calls(name, move |agent| {
                Box::pin(async move { agent.steer(&handover, &content).await })
            }),
            _ if std::mem::take(&mut self.is_stopping_a_task) => {}
            "turn/interrupt" => self.calls(name, |agent| agent.interrupt()),
            _ => panic!("nobody asks {method}"),
        }
    }

    async fn says(&mut self, message: &Value) {
        let mut message = message.clone();
        let Some(codex) = &mut self.codex else {
            return;
        };
        if message["method"].is_null() {
            let method = message["id"].as_u64().and_then(|id| self.asked.get(&id));
            let is_it = |(its, _): &(String, Value)| Some(its) == method;
            let Some(at) = codex.waiting.iter().position(is_it) else {
                return;
            };
            message["id"] = codex.waiting.remove(at).1;
        }
        codex.write(&message).await;
    }

    async fn step(&mut self, line: &Value) {
        self.passes(line["at_ms"].as_u64().unwrap_or(self.at_ms))
            .await;
        if let Some(codex) = &mut self.codex {
            codex.holds_skills |= line["holds_skills"] == true;
            if line["answers_skills"] == true {
                for reply in std::mem::take(&mut codex.held) {
                    codex.write(&reply).await;
                }
            }
        }
        if let Some(meh) = line.get("meh") {
            self.asks(meh).await;
        } else if let Some(message) = line.get("codex") {
            self.says(message).await;
        } else if let Some(all) = line["codex_all"].as_array() {
            for message in all {
                self.says(message).await;
            }
        } else if let Some(text) = line["answers"].as_str() {
            let (question, text) = (self.question(), text.to_owned());
            self.calls(format!("answer {text}"), move |agent| {
                Box::pin(async move { agent.answer(question, &text).await })
            });
        } else if line["dismisses"] == true {
            let question = self.question();
            self.calls("dismiss".to_owned(), move |agent| {
                agent.dismiss(question, "dismissed")
            });
        } else if let Some(task) = line["stops"].as_str() {
            self.is_stopping_a_task = true;
            let task = task.to_owned();
            self.calls(format!("stop {task}"), move |agent| {
                Box::pin(async move { agent.stop_task(&task).await })
            });
        } else if line["codex_ended"] == true
            && let Some(codex) = &mut self.codex
        {
            codex.to_agent = None;
        }
        self.settles().await;
        let can_rest = self.agent.as_ref().is_some_and(|agent| agent.can_rest());
        self.played.rests.push(can_rest);
    }
}

pub async fn play(case: &Case, by: By) -> Played {
    test_clock::set(BEGAN_MS);
    let mut player = Player {
        case,
        by,
        codex: None,
        agent: None,
        from: None,
        asked: HashMap::new(),
        calls: vec![],
        is_stopping_a_task: false,
        at_ms: 0,
        played: Played {
            outputs: vec![],
            sent: vec![],
            rests: vec![],
            results: vec![],
        },
    };
    for line in &case.steps {
        player.step(line).await;
    }
    player.passes(player.at_ms + 1).await;
    for (name, called) in player.calls {
        let result = match called.is_finished() {
            true => called.await.unwrap(),
            false => "waits".to_owned(),
        };
        player.played.results.push(format!("{name}: {result}"));
    }
    player.played
}
