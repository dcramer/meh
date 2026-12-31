use agent_client_protocol_schema::{
    MaybeUndefined,
    v2::{AgentNotification, AgentResponse, SessionUpdate},
};
use meh_acp_bridge::Host;
use meh_acp_client::{FromAgent, Message};
use meh_antigravity::session::{Antigravity, Options, Session};
use meh_harness::{LiveAgent, Output, Reply, SignInSpec, Work, test_clock};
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
    task::{AbortHandle, JoinHandle},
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
    pub is_odd: bool,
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
                is_odd: false,
                name: file.file_stem().unwrap().to_string_lossy().into_owned(),
                steps: lines.collect(),
            }
        })
        .collect();
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(cases.len() > 30);
    cases
}

type Agent = Arc<dyn LiveAgent>;
type Outputs = mpsc::UnboundedReceiver<Output>;
type Stream = mpsc::UnboundedReceiver<FromAgent>;

fn choice(model: &str) -> ModelChoice {
    ModelChoice {
        model: model.to_owned(),
        effort: None,
    }
}

struct NoProcess;

impl Host for NoProcess {
    fn end(&self) -> Work<()> {
        Box::pin(async {})
    }
}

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
    if let Message::Response { result, .. } = message
        && let Ok(AgentResponse::PromptResponse(response)) = &mut **result
        && let Some(meta) = &mut response.meta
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
        && let Some(mut meta) = call.meta.clone().take()
    {
        meta.remove(name);
        call.meta = MaybeUndefined::Value(meta);
    }
    !matches!(&news.update, SessionUpdate::Other(other) if other.session_update == name)
}

struct Agy {
    to_agent: Option<WriteHalf<DuplexStream>>,
    from_agent: mpsc::UnboundedReceiver<Value>,
    reads: AbortHandle,
    waiting: Vec<(String, Value)>,
}

impl Agy {
    fn new() -> (Self, DuplexStream) {
        let (theirs, ours) = duplex(1 << 20);
        let (reader, writer) = split(theirs);
        let (heard, from_agent) = mpsc::unbounded_channel();
        let reads = tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = heard.send(serde_json::from_str(&line).unwrap());
            }
        });
        let agy = Self {
            to_agent: Some(writer),
            from_agent,
            reads: reads.abort_handle(),
            waiting: vec![],
        };
        (agy, ours)
    }

    fn ends(&mut self) {
        self.to_agent = None;
        self.reads.abort();
    }

    async fn write(&mut self, message: &Value) {
        if let Some(writer) = &mut self.to_agent {
            let line = format!("{message}\n");
            let _ = writer.write_all(line.as_bytes()).await;
        }
    }

    async fn hears(&mut self) -> Vec<Value> {
        let mut sent = vec![];
        let mut is_quiet = false;
        while !std::mem::replace(&mut is_quiet, true) {
            comes_to_rest_while_paused().await;
            while let Ok(mut message) = self.from_agent.try_recv() {
                is_quiet = false;
                let method = message["method"].as_str().unwrap_or_default().to_owned();
                if matches!(&*method, "initialize" | "authenticate") {
                    let reply = json!({"id": message["id"], "result": {}});
                    self.write(&reply).await;
                    continue;
                }
                let fields = message.as_object_mut().unwrap();
                fields.remove("jsonrpc");
                if !method.is_empty() {
                    let id = fields.remove("id").unwrap_or_default();
                    self.waiting.push((method, id));
                }
                sent.push(message);
            }
        }
        sent
    }
}

#[derive(Default)]
pub struct Played {
    pub outputs: Vec<Output>,
    pub sent: Vec<Value>,
    pub rests: Vec<bool>,
    pub results: Vec<String>,
    pub read: Vec<(u64, String)>,
}

struct Player<'a> {
    case: &'a Case,
    by: By,
    agy: Option<Agy>,
    agent: Option<Agent>,
    starting: Option<JoinHandle<Result<(Agent, Outputs), String>>>,
    from: Option<Outputs>,
    asked: HashMap<u64, String>,
    calls: Vec<(String, JoinHandle<String>)>,
    at_ms: u64,
    played: Played,
}

impl Player<'_> {
    async fn settles(&mut self) {
        if let Some(agy) = &mut self.agy {
            self.played.sent.extend(agy.hears().await);
        }
        if self.starting.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.starting.take().unwrap().await.unwrap() {
                Ok((agent, outputs)) => {
                    (self.agent, self.from) = (Some(agent), Some(outputs));
                }
                Err(why) => self.played.results.push(format!("doesn't start: {why}")),
            }
            if let Some(agy) = &mut self.agy {
                self.played.sent.extend(agy.hears().await);
            }
        }
        if let Some(from) = &mut self.from {
            while let Ok(output) = from.try_recv() {
                if let Output::Heard { handover, .. } = &output {
                    self.played.read.push((self.at_ms, handover.clone()));
                }
                self.played.outputs.push(output);
            }
        }
    }

    async fn passes(&mut self, until_ms: u64) {
        let quiet_from_ms = self.at_ms + 10_000;
        while self.at_ms < until_ms {
            let may_settle = self.at_ms < quiet_from_ms;
            let step = if may_settle { 500 } else { 600_000 };
            let step = (until_ms - self.at_ms).min(step);
            self.at_ms += step;
            test_clock::set(BEGAN_MS + self.at_ms);
            advance(Duration::from_millis(step)).await;
            self.settles().await;
        }
    }

    fn starts(&mut self, params: &Value) {
        let (agy, stream) = Agy::new();
        self.agy = Some(agy);
        let (reader, writer) = split(stream);
        let options = Options {
            folder: "/work".into(),
            resume: params["sessionId"].as_str().map(str::to_owned),
            choice: choice(""),
            servers: vec![],
            skills: vec![],
            sign_in: SignInSpec::default(),
        };
        let by = self.by;
        self.starting = Some(tokio::spawn(async move {
            match by {
                By::Today => {
                    let started = Session::start(reader, writer, options).await;
                    let (session, outputs) = started.map_err(|error| format!("{error:?}"))?;
                    let agent = Antigravity {
                        session,
                        process: None,
                        helpers: "/usr/bin/mehd".into(),
                    };
                    Ok((Arc::new(agent) as Agent, outputs))
                }
                By::Acp { without } => {
                    let relay = |stream| leaves_out(stream, without);
                    let started = meh_antigravity_acp::start_through(
                        reader, writer, options, NoProcess, relay,
                    );
                    let (agent, outputs) = started.await.map_err(|error| format!("{error:?}"))?;
                    Ok((Arc::new(agent) as Agent, outputs))
                }
            }
        }));
    }

    fn calls<E: std::fmt::Debug + 'static>(
        &mut self,
        name: String,
        call: impl for<'a> FnOnce(&'a dyn LiveAgent) -> Reply<'a, (), E> + Send + 'static,
    ) {
        let Some(agent) = self.agent.clone() else {
            return;
        };
        let called = tokio::spawn(async move { format!("{:?}", call(&*agent).await) });
        self.calls.push((name, called));
    }

    fn question(&self) -> QuestionId {
        let mut outputs = self.played.outputs.iter().rev();
        let asked = outputs.find_map(|output| match output {
            Output::FormQuestion(EventKind::Asked { id, .. }) => Some(*id),
            _ => None,
        });
        asked.unwrap_or_else(|| QuestionId::made_at(0))
    }

    fn asks(&mut self, line: &Value) {
        let meh = &line["meh"];
        let method = meh["method"].as_str().unwrap();
        let params = &meh["params"];
        if let Some(id) = meh["id"].as_u64() {
            self.asked.insert(id, method.to_owned());
        }
        let text = params["prompt"][0]["text"].as_str().unwrap_or_default();
        let content = vec![Block::text(text)];
        let handover = line["handover"].as_str().unwrap_or_default().to_owned();
        let choice = choice(line["choice"].as_str().unwrap_or_default());
        let name = format!("{method} {handover}");
        match method {
            "session/new" | "session/resume" => self.starts(params),
            "session/load" => {}
            "session/prompt" if line["steers"] == true => self.calls(name, move |agent| {
                Box::pin(async move { agent.steer(&handover, &content).await })
            }),
            "session/prompt" => self.calls(name, move |agent| {
                Box::pin(async move { agent.send(&handover, &content, &choice).await })
            }),
            "session/cancel" => self.calls(name, |agent| agent.interrupt()),
            _ => panic!("nobody asks {method}"),
        }
    }

    async fn says(&mut self, line: &Value) {
        let mut message = line["agy"].clone();
        let Some(agy) = &mut self.agy else {
            return;
        };
        if message["method"].is_null() {
            let its_id = message["id"].as_u64();
            let method = its_id.and_then(|id| self.asked.get(&id));
            let method = line["replies_to"].as_str().or(method.map(String::as_str));
            let is_it = |(its, _): &(String, Value)| Some(its.as_str()) == method;
            let Some(at) = agy.waiting.iter().position(is_it) else {
                return;
            };
            message["id"] = agy.waiting.remove(at).1;
        }
        agy.write(&message).await;
    }

    async fn step(&mut self, line: &Value) {
        self.passes(line["at_ms"].as_u64().unwrap_or(self.at_ms))
            .await;
        if line.get("meh").is_some() {
            self.asks(line);
        } else if line.get("agy").is_some() {
            self.says(line).await;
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
        } else if let Some(handover) = line["gives_back"].as_str() {
            let handover = handover.to_owned();
            self.calls("give back".to_owned(), move |agent| {
                Box::pin(async move { agent.give_back(&handover).await.map(drop) })
            });
        } else if line["agy_ended"] == true
            && let Some(agy) = &mut self.agy
        {
            agy.ends();
        }
        self.settles().await;
        let has_ended = self.agy.as_ref().is_some_and(|agy| agy.to_agent.is_none());
        if !has_ended {
            let can_rest = self.agent.as_ref().is_some_and(|agent| agent.can_rest());
            self.played.rests.push(can_rest);
        }
    }
}

pub async fn play(case: &Case, by: By) -> Played {
    test_clock::set(BEGAN_MS);
    let mut player = Player {
        case,
        by,
        agy: None,
        agent: None,
        starting: None,
        from: None,
        asked: HashMap::new(),
        calls: vec![],
        at_ms: 0,
        played: Played::default(),
    };
    for line in &player.case.steps {
        player.step(line).await;
    }
    player.passes(player.at_ms + 5_000).await;
    for (name, called) in player.calls {
        let result = match called.is_finished() {
            true => called.await.unwrap(),
            false => "waits".to_owned(),
        };
        player.played.results.push(format!("{name}: {result}"));
    }
    player.played
}
