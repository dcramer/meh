use super::{
    PLAN_TOKEN,
    background::Watching,
    provider,
    translator::{CAPABILITIES, Translator},
};
use meh_harness::{
    Asks, Capabilities, GivenBack, Host, ItsSkills, Known, LiveAgent, NotSent, NotStarted, Output,
    Reply, SignInSpec, StartSession,
    background::POLL_INTERVAL,
    new_uuid,
    notes::noted,
    now_ms,
    rpc::{self, Incoming, NOT_FOUND, Peer, RpcError},
    skills::as_it_reads_them,
};
use meh_proto::{
    content::{Block, Data},
    event::ModelChoice,
    id::{QuestionId, ThreadId},
    profile::{Account, AuthMethods, Harness, Model},
    skills::Skill,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::MissedTickBehavior,
};

const NOT_RUNNING: i64 = -32001;
const GOES_ON_WITHIN: Duration = Duration::from_secs(3);

type Routes = Arc<Mutex<HashMap<u64, Route>>>;

#[derive(Clone)]
struct Route {
    thread: ThreadId,
    notes: mpsc::UnboundedSender<Note>,
}

enum Note {
    Message(Value),
    Title(String),
    WakeUps(Value),
    OnDisk(Value),
    Reached(oneshot::Sender<()>),
    Closed(Option<String>),
}

pub struct Sidecar {
    peer: Peer,
    routes: Routes,
    runs: AtomicU64,
    routing: JoinHandle<()>,
    process: Mutex<Option<Child>>,
}

impl Sidecar {
    pub fn launch(
        node: &Path,
        script: &Path,
        host: Option<Arc<dyn Host>>,
        path: Option<&str>,
    ) -> std::io::Result<Self> {
        let mut process = Command::new(node)
            .arg(script)
            .envs(path.map(|path| ("PATH", path)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        rpc::log_errors("Claude Code", &mut process);
        let (stdout, stdin) = (process.stdout.take(), process.stdin.take());
        let (Some(stdout), Some(stdin)) = (stdout, stdin) else {
            return Err(std::io::Error::other("the sidecar has no pipes"));
        };
        Ok(Self {
            process: Mutex::new(Some(process)),
            ..Self::connect(stdout, stdin, host)
        })
    }

    pub fn connect(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        host: Option<Arc<dyn Host>>,
    ) -> Self {
        let (peer, incoming) = rpc::connect(reader, writer, None);
        let routes = Routes::default();
        let routing = route(incoming, peer.clone(), routes.clone(), host);
        Self {
            peer,
            routes,
            runs: AtomicU64::default(),
            routing: tokio::spawn(routing),
            process: Mutex::new(None),
        }
    }

    pub async fn stop(&self) {
        let child = self
            .process
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut child) = child {
            let _ = child.kill().await;
        }
    }

    pub fn is_closed(&self) -> bool {
        self.peer.is_closed() || self.routing.is_finished()
    }

    pub async fn inspect(
        &self,
        claude: &Path,
        sign_in: &SignInSpec,
        path: Option<&str>,
    ) -> Result<(Option<Account>, Vec<Model>), RpcError> {
        let params = who_asks(claude, sign_in, path);
        let reply = self.peer.request("inspect", params).await?;
        let models = reply["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(read_model);
        let account = &reply["account"];
        let account = if sign_in.as_it_is {
            read_way(account)
        } else {
            read_account(account)
        };
        Ok((account, models.collect()))
    }

    pub async fn ask(
        &self,
        claude: &Path,
        sign_in: &SignInSpec,
        model: &str,
        prompt: &str,
        session: &str,
        path: Option<&str>,
    ) -> Result<String, String> {
        let ask_id = self.runs.fetch_add(1, Ordering::Relaxed);
        let mut cancel_on_drop = CancelAskOnDrop(Some((self.peer.clone(), ask_id)));
        let ask_env = path
            .map(|path| json!({"PATH": path}))
            .unwrap_or_else(|| json!({}));
        let params = json!({
            "ask_id": ask_id,
            "claude_code": claude,
            "config_dir": sign_in.home,
            "settings_from": sign_in.settings_from,
            "as_it_is": sign_in.as_it_is,
            "on_plan": sign_in.on_plan,
            "api_key": sign_in.api_key,
            "provider": provider::variables(sign_in, Some(model)),
            "model": meh_harness::models::chosen(model),
            "session": session,
            "prompt": prompt,
            "expected_pay": expected_pay(sign_in),
            "env": ask_env,
        });
        let reply = self
            .peer
            .request("ask", params)
            .await
            .map_err(|error| error.to_string())?;
        cancel_on_drop.0 = None;
        if let Some(way) = reply["paid_by"].as_str() {
            return Err(paid_by_another(way));
        }
        let text = reply["text"].as_str().unwrap_or_default().trim();
        if text.is_empty() {
            return Err("Claude Code didn't answer".to_owned());
        }
        Ok(text.to_owned())
    }

    pub async fn what_it_heard(
        &self,
        sign_in: &SignInSpec,
        asks: &Asks,
    ) -> Result<Known, RpcError> {
        let params = json!({"session": asks.session, "config_dir": sign_in.home,
            "handovers": asks.handovers, "last_known": asks.last_known});
        let reply = self.peer.request("what_it_heard", params).await?;
        let Some(has) = reply["has"].as_array() else {
            return Ok(Known::NoSession);
        };
        let has = has.iter().filter_map(|name| name.as_str());
        Ok(Known::Has {
            handovers: has.map(str::to_owned).collect(),
            would_show_the_rest: reply["would_show_the_rest"] == true,
        })
    }

    pub async fn start(
        &self,
        spec: StartSession,
        environment: &BTreeMap<String, String>,
        program: &Path,
    ) -> Result<(Claude, mpsc::UnboundedReceiver<Output>), NotStarted> {
        let (notes, inbox) = mpsc::unbounded_channel();
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let thread = spec.thread;
        let route = Route { thread, notes };
        self.routes.lock().unwrap().insert(run, route);
        let mut given_up = StopsIfGivenUp(Some((self, run)));
        let session = spec.resume.clone().unwrap_or_else(new_uuid);
        let fresh = spec.resume.is_none().then_some(&session);
        let sign_in = &spec.sign_in;
        let params = json!({
            "claude_code": spec.program.path,
            "run": run,
            "thread": thread,
            "title": spec.title,
            "folder": spec.folder,
            "session": fresh,
            "resume": spec.resume,
            "model": spec.choice.model,
            "effort": spec.choice.effort,
            "config_dir": sign_in.home,
            "settings_from": sign_in.settings_from,
            "as_it_is": sign_in.as_it_is,
            "on_plan": sign_in.on_plan,
            "api_key": sign_in.api_key,
            "provider": provider::variables(sign_in, Some(&spec.choice.model)),
            "env": environment,
            "instructions": spec.instructions,
            "tools": spec.tools,
            "program": program,
            "servers": spec.servers,
            "skills": spec.skills,
        });
        let started = self.peer.request("start", params).await;
        given_up.0 = None;
        let started = match started {
            Ok(started) => started,
            Err(error) => {
                self.routes.lock().unwrap().remove(&run);
                return Err(match error {
                    RpcError::Refused(NOT_FOUND, ..) => NotStarted::SessionGone,
                    error => error.to_string().into(),
                });
            }
        };
        let (outputs, receiver) = mpsc::unbounded_channel();
        let mut translator = match spec.resume {
            Some(_) => Translator::going_on(spec.folder, spec.counted, spec.has_no_plans),
            None => Translator::new(spec.folder),
        };
        translator.session.clone_from(&session);
        translator.thinks_in_notes = is_anthropics_own(sign_in);
        let translator = Arc::new(Mutex::new(translator));
        let claude = Claude {
            peer: self.peer.clone(),
            run,
            session,
            translator: translator.clone(),
            outputs: outputs.downgrade(),
        };
        tokio::spawn(pump(inbox, translator, outputs));
        match pays_instead(&started["account"], sign_in) {
            Some(way) => Err(paid_by_another(&way).into()),
            None => Ok((claude, receiver)),
        }
    }
}

struct StopsIfGivenUp<'a>(Option<(&'a Sidecar, u64)>);

impl Drop for StopsIfGivenUp<'_> {
    fn drop(&mut self) {
        if let Some((sidecar, run)) = self.0.take() {
            let routes = sidecar.routes.lock();
            let mut routes = routes.unwrap_or_else(PoisonError::into_inner);
            routes.remove(&run);
            let _ = sidecar.peer.notify("stop", json!({"run": run}));
        }
    }
}

struct CancelAskOnDrop(Option<(Peer, u64)>);

impl Drop for CancelAskOnDrop {
    fn drop(&mut self) {
        if let Some((peer, ask_id)) = self.0.take() {
            let _ = peer.notify("cancel_ask", json!({"ask_id": ask_id}));
        }
    }
}

struct EndsWithRouting(Routes);

impl Drop for EndsWithRouting {
    fn drop(&mut self) {
        let routes = self.0.lock();
        routes.unwrap_or_else(PoisonError::into_inner).clear();
    }
}

async fn route(
    mut incoming: mpsc::UnboundedReceiver<Incoming>,
    peer: Peer,
    routes: Routes,
    host: Option<Arc<dyn Host>>,
) {
    let _ends = EndsWithRouting(routes.clone());
    while let Some(message) = incoming.recv().await {
        match message {
            Incoming::Reply { .. } => {}
            Incoming::Notification { method, mut params } => {
                let Some(run) = params["run"].as_u64() else {
                    continue;
                };
                let mut routes = routes.lock().unwrap();
                let text = |key: &str| params[key].as_str().map(str::to_owned);
                let note = match method.as_str() {
                    "closed" => Note::Closed(text("error")),
                    "title" => Note::Title(text("title").unwrap_or_default()),
                    "wake_ups" => Note::WakeUps(params["wake_ups"].take()),
                    "on_disk" => Note::OnDisk(params["wake_ups"].take()),
                    _ => Note::Message(params["message"].take()),
                };
                let ends = matches!(note, Note::Closed(_));
                if let Some(route) = routes.get(&run) {
                    let _ = route.notes.send(note);
                }
                if ends {
                    routes.remove(&run);
                }
            }
            Incoming::Request {
                id,
                method,
                mut params,
            } => {
                let run = params["run"].as_u64();
                let route = run.and_then(|run| routes.lock().unwrap().get(&run).cloned());
                let Some(Route { thread, notes }) = route else {
                    let _ = peer.refuse(id, &method);
                    continue;
                };
                match method.as_str() {
                    "tool" => {
                        let Some(host) = host.as_ref() else {
                            let _ = peer.refuse(id, &method);
                            continue;
                        };
                        let (tell, told) = oneshot::channel();
                        let _ = notes.send(Note::Reached(tell));
                        let name = params["name"].as_str().unwrap_or_default().to_owned();
                        let work = host.call(thread, name, params["arguments"].take());
                        let peer = peer.clone();
                        tokio::spawn(async move {
                            let _ = told.await;
                            let _ = peer.respond(id, work.await);
                        });
                    }
                    "tool_done" => {
                        let (tell, told) = oneshot::channel();
                        let _ = notes.send(Note::Reached(tell));
                        let may_go_on = host.as_ref().map(|host| host.finished_a_step(thread));
                        let peer = peer.clone();
                        tokio::spawn(async move {
                            let _ = told.await;
                            if let Some(may_go_on) = may_go_on {
                                may_go_on.await;
                            }
                            let _ = peer.respond(id, Value::Null);
                        });
                    }
                    _ => {
                        let _ = peer.refuse(id, &method);
                    }
                }
            }
        }
    }
}

async fn pump(
    mut inbox: mpsc::UnboundedReceiver<Note>,
    translator: Arc<Mutex<Translator>>,
    outputs: mpsc::UnboundedSender<Output>,
) {
    let mut error = None;
    let mut watching = Watching::default();
    let mut looks = tokio::time::interval(POLL_INTERVAL);
    looks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let (may_go_on, jobs, has_workflows) = {
            let translator = translator.lock().unwrap();
            (
                translator.may_go_on(),
                translator.jobs(),
                translator.has_workflows(),
            )
        };
        let is_late = translator.lock().unwrap().is_late_at_ms();
        let is_late_in = is_late.map(|at_ms| at_ms.saturating_sub(now_ms()));
        let note = tokio::select! {
            biased;
            note = inbox.recv() => note,
            _ = looks.tick(), if has_workflows || !jobs.is_empty() => {
                let workflows = translator.lock().unwrap().workflows();
                for live in watching.look(&jobs, workflows).await {
                    let _ = outputs.send(Output::Live(live));
                }
                continue;
            }
            () = tokio::time::sleep(Duration::from_millis(is_late_in.unwrap_or_default())), if is_late_in.is_some() => {
                for output in translator.lock().unwrap().forget_what_is_late(now_ms()) {
                    let _ = outputs.send(output);
                }
                continue;
            }
            () = tokio::time::sleep(GOES_ON_WITHIN), if may_go_on => {
                for output in translator.lock().unwrap().did_not_go_on() {
                    let _ = outputs.send(output);
                }
                continue;
            }
        };
        let Some(note) = note else { break };
        match note {
            Note::Message(message) => {
                for output in translator.lock().unwrap().message(&message, now_ms()) {
                    let _ = outputs.send(output);
                }
            }
            Note::WakeUps(planned) => {
                for output in translator.lock().unwrap().plans(&planned) {
                    let _ = outputs.send(output);
                }
            }
            Note::OnDisk(jobs) => translator.lock().unwrap().finds_on_disk(&jobs),
            Note::Title(said) => {
                let _ = outputs.send(Output::Title(said));
            }
            Note::Reached(tell) => {
                let _ = tell.send(());
            }
            Note::Closed(reason) => {
                error = reason;
                break;
            }
        }
    }
    let mut translator = translator.lock().unwrap();
    if translator.in_turn() {
        if let Some(response) = translator.cut_off_response(now_ms()) {
            let _ = outputs.send(response);
        }
        drop(translator);
        let error = error.unwrap_or_else(|| "Claude Code stopped unexpectedly".to_owned());
        let _ = outputs.send(Output::CutOff(error));
    }
}

fn read_account(account: &Value) -> Option<Account> {
    let text = |key: &str| account[key].as_str().map(str::to_owned);
    if let Some(plan) = text("subscriptionType") {
        return Some(Account::Subscription {
            email: text("email"),
            plan: Some(plan),
            organization: None,
        });
    }
    let has_key = account["apiKeySource"]
        .as_str()
        .is_some_and(|source| source != "none");
    has_key.then(Account::unknown_key)
}

const KEY: &str = "ANTHROPIC_API_KEY";

fn way_it_pays(account: &Value) -> Option<&str> {
    let text = |key: &str, usual: &str| {
        let text = account[key].as_str();
        text.filter(|text| *text != "none" && *text != usual)
    };
    let key = text("apiKeySource", "none");
    text("apiProvider", "firstParty")
        .or(key.filter(|key| *key == KEY))
        .or_else(|| text("tokenSource", "claude.ai"))
        .or(key)
}

fn read_way(account: &Value) -> Option<Account> {
    way_it_pays(account).map(Account::on_device)
}

fn is_anthropics_own(sign_in: &SignInSpec) -> bool {
    sign_in.provider.is_none() && (sign_in.on_plan || !sign_in.as_it_is)
}

fn expected_pay(sign_in: &SignInSpec) -> &'static str {
    match sign_in {
        SignInSpec {
            api_key: Some(_), ..
        } => KEY,
        SignInSpec {
            provider: Some(_), ..
        } => provider::KEY,
        SignInSpec { as_it_is: true, .. } => PLAN_TOKEN,
        _ => "",
    }
}

fn pays_instead(account: &Value, sign_in: &SignInSpec) -> Option<String> {
    let expected = expected_pay(sign_in);
    let is_plan = account["subscriptionType"].is_string();
    let way = way_it_pays(account).filter(|way| !is_plan && *way != expected);
    way.map(str::to_owned)
}

fn paid_by_another(way: &str) -> String {
    let way = AuthMethods::as_built(Harness::ClaudeCode)
        .unwrap_or_default()
        .name_of(way);
    format!(
        "This would be paid with {way}, not the account you picked, so it didn't start. \
        Start a new thread with {way}, or ask who manages Claude Code there"
    )
}

fn read_model(model: &Value) -> Option<Model> {
    let text = |key: &str| model[key].as_str().map(str::to_owned);
    let id = text("value")?;
    let efforts = model["supportedEffortLevels"]
        .as_array()
        .into_iter()
        .flatten();
    Some(Model {
        is_default: id == "default",
        id,
        name: text("displayName")?,
        description: text("description").unwrap_or_default(),
        efforts: efforts
            .filter_map(|e| e.as_str().map(str::to_owned))
            .collect(),
        default_effort: None,
        is_older: false,
    })
}

pub struct Claude {
    peer: Peer,
    run: u64,
    session: String,
    translator: Arc<Mutex<Translator>>,
    outputs: mpsc::WeakUnboundedSender<Output>,
}

impl Drop for Claude {
    fn drop(&mut self) {
        let _ = self.peer.notify("stop", json!({"run": self.run}));
    }
}

fn who_asks(claude: &Path, sign_in: &SignInSpec, path: Option<&str>) -> Value {
    json!({"claude_code": claude, "config_dir": sign_in.home, "settings_from": sign_in.settings_from,
        "as_it_is": sign_in.as_it_is, "api_key": sign_in.api_key,
        "provider": provider::variables(sign_in, None),
        "env": path.map(|path| ("PATH", path)).into_iter().collect::<BTreeMap<_, _>>()})
}

fn read_skill(name: &str, about: &str) -> Skill {
    let plugin = name.split_once(':').map(|(plugin, _)| plugin);
    let of_plugin = plugin.and_then(|plugin| about.strip_prefix(&format!("({plugin}) ")));
    let about = of_plugin.unwrap_or(about);
    let scopes = [(" (user)", true), (" (project)", false), (" (local)", true)];
    let mut scoped = scopes.iter().filter_map(|(scope, is_own)| {
        let about = about.strip_suffix(scope)?;
        Some((about, *is_own))
    });
    let (about, is_own) = scoped.next().unwrap_or((about, false));
    Skill {
        name: name.to_owned(),
        about: about.to_owned(),
        is_only_here: is_own || of_plugin.is_some(),
    }
}

fn read_skills(reply: &Value) -> Vec<Skill> {
    let listed = reply["skills"].as_array().into_iter().flatten();
    let read = |skill: &Value| {
        let name = skill["name"].as_str()?;
        let about = skill["about"].as_str().unwrap_or_default();
        Some(read_skill(name, about))
    };
    listed.filter_map(read).collect()
}

impl Claude {
    fn its_skills(&self) -> ItsSkills {
        let (peer, run) = (self.peer.clone(), self.run);
        Box::pin(async move {
            let reply = peer.request("skills", json!({"run": run})).await;
            let reply = reply.map_err(|error| error.to_string())?;
            Ok(read_skills(&reply))
        })
    }

    async fn hand(&self, method: &str, handover: &str, params: Value) -> Result<(), NotSent> {
        let translator = || self.translator.lock().unwrap();
        translator().is_handed(handover);
        let handed = self.peer.request(method, params).await;
        if handed.is_err() {
            translator().didnt_get(handover);
        }
        handed.map(drop).map_err(not_sent)
    }

    async fn input(&self, content: &[Block]) -> Vec<Value> {
        let spell = |name: &str| format!("/{name}");
        let content = as_it_reads_them(content, self.its_skills(), spell).await;
        input(&with_a_skill_last(content.into_owned()))
    }
}

fn with_a_skill_last(mut content: Vec<Block>) -> Vec<Block> {
    let said = content.iter().rposition(|block| noted(block).is_none());
    if let Some(at) = said
        && matches!(&content[at], Block::Text { text } if text.starts_with('/'))
    {
        let said = content.remove(at);
        content.push(said);
    }
    content
}

fn input(content: &[Block]) -> Vec<Value> {
    let text = |text: &str| json!({"type": "text", "text": text});
    content
        .iter()
        .filter_map(|block| match block {
            Block::Text { text: t } => Some(text(t)),
            Block::Image {
                mime,
                data: Data::Base64(data),
                ..
            } => Some(json!({
                "type": "image",
                "source": {"type": "base64", "media_type": mime, "data": data},
            })),
            Block::ResourceLink { uri, .. } => Some(text(uri)),
            Block::Resource {
                uri,
                data: Data::Text(body),
                ..
            } => Some(text(&format!("{uri}:\n{body}"))),
            _ => None,
        })
        .collect()
}

fn not_sent(error: RpcError) -> NotSent {
    match error {
        RpcError::Refused(NOT_RUNNING, ..) => NotSent::Stopped,
        error => error.into(),
    }
}

impl LiveAgent for Claude {
    fn session(&self) -> String {
        self.session.clone()
    }

    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn send<'a>(
        &'a self,
        handover: &'a str,
        content: &'a [Block],
        choice: &'a ModelChoice,
    ) -> Reply<'a, (), NotSent> {
        Box::pin(async move {
            let content = self.input(content).await;
            let before = self.translator.lock().unwrap().turns();
            let params = json!({
                "run": self.run,
                "handover": handover,
                "content": content,
                "model": choice.model,
                "effort": choice.effort,
            });
            self.hand("send", handover, params).await?;
            if let Some(outputs) = self.outputs.upgrade() {
                for output in self.translator.lock().unwrap().begin_after(before) {
                    let _ = outputs.send(output);
                }
            }
            Ok(())
        })
    }

    fn steer<'a>(&'a self, handover: &'a str, content: &'a [Block]) -> Reply<'a, (), NotSent> {
        Box::pin(async move {
            let content = self.input(content).await;
            let params = json!({"run": self.run, "handover": handover, "content": content});
            self.hand("steer", handover, params).await
        })
    }

    fn move_to_background(&self) -> Reply<'_, bool> {
        Box::pin(async {
            let asked = self
                .peer
                .request("move_to_background", json!({"run": self.run}));
            Ok(asked.await.map_err(|e| e.to_string())?["has_moved"] == true)
        })
    }

    fn give_back<'a>(&'a self, handover: &'a str) -> Reply<'a, GivenBack> {
        Box::pin(async move {
            let params = json!({"run": self.run, "handover": handover});
            let given = self.peer.request("give_back", params).await;
            let is_back = given.map_err(|e| e.to_string())?["is_back"] == true;
            if is_back {
                self.translator.lock().unwrap().didnt_get(handover);
                return Ok(GivenBack::Back);
            }
            Ok(GivenBack::Read)
        })
    }

    fn may_begin_what_it_hasnt_read(&self) -> bool {
        let translator = self.translator.lock().unwrap();
        translator.may_begin_what_it_hasnt_read()
    }

    fn interrupt(&self) -> Reply<'_, ()> {
        self.translator.lock().unwrap().interrupting();
        Box::pin(async {
            let params = json!({"run": self.run});
            self.peer
                .request("interrupt", params)
                .await
                .map(drop)
                .map_err(|e| e.to_string())
        })
    }

    fn close(&self) -> Reply<'_, ()> {
        Box::pin(async {
            let params = json!({"run": self.run});
            let closed = self.peer.request("stop", params).await;
            closed.map(drop).map_err(|e| e.to_string())
        })
    }

    fn close_means_process_exited(&self) -> bool {
        false
    }

    fn stop_task<'a>(&'a self, task: &'a str) -> Reply<'a, ()> {
        Box::pin(async move {
            let params = json!({"run": self.run, "task": task});
            let stopped = self.peer.request("stop_task", params).await;
            stopped.map(drop).map_err(|e| e.to_string())
        })
    }

    fn answer<'a>(&'a self, _: QuestionId, _: &'a str) -> Reply<'a, (), NotSent> {
        Box::pin(async {
            Err(NotSent::Refused(
                "Claude isn't waiting for an answer".to_owned(),
            ))
        })
    }

    fn can_rest(&self) -> bool {
        self.translator.lock().unwrap().can_rest()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::EventKind;
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
    };

    #[test]
    fn a_skill_says_whether_only_this_device_has_it() {
        for (name, about, expected, is_only_here) in [
            ("look", "Looks (project)", "Looks", false),
            ("init", "Starts", "Starts", false),
            ("own", "Mine (user)", "Mine", true),
            ("here", "Mine (local)", "Mine", true),
            ("acme:ship", "(acme) Ships", "Ships", true),
            ("web:deploy", "Deploys (project)", "Deploys", false),
        ] {
            let read = read_skill(name, about);
            assert_eq!((&*read.about, read.is_only_here), (expected, is_only_here));
        }
    }

    #[test]
    fn whatever_claude_code_already_uses_has_a_name() {
        let way = |says: Value| read_way(&says);
        let on_device = |way: &str| Some(Account::on_device(way));
        let direct = "firstParty";
        assert_eq!(
            way(json!({"tokenSource": "none", "apiProvider": direct})),
            None
        );
        let key = json!({"tokenSource": "none", "apiKeySource": "ANTHROPIC_API_KEY",
            "apiProvider": direct});
        assert_eq!(way(key), on_device("ANTHROPIC_API_KEY"));
        let key_beside_a_plan = json!({"tokenSource": "claude.ai",
            "apiKeySource": "ANTHROPIC_API_KEY", "apiProvider": direct});
        assert_eq!(way(key_beside_a_plan), on_device("ANTHROPIC_API_KEY"));
        let plan = json!({"tokenSource": "claude.ai", "apiProvider": direct});
        assert_eq!(way(plan), None, "that's the usual sign-in");
        let token = json!({"tokenSource": "CLAUDE_CODE_OAUTH_TOKEN", "apiProvider": direct});
        assert_eq!(way(token), on_device(PLAN_TOKEN));
        let key_beside_a_token = json!({"tokenSource": "CLAUDE_CODE_OAUTH_TOKEN",
            "apiKeySource": "ANTHROPIC_API_KEY", "apiProvider": direct});
        assert_eq!(way(key_beside_a_token), on_device("ANTHROPIC_API_KEY"));
        let helper = json!({"tokenSource": "apiKeyHelper", "apiKeySource": "apiKeyHelper",
            "apiProvider": direct});
        assert_eq!(way(helper), on_device("apiKeyHelper"));
        assert_eq!(way(json!({"apiProvider": "bedrock"})), on_device("bedrock"));
        let plan = json!({"subscriptionType": "Claude Max", "apiProvider": direct});
        assert_eq!(way(plan.clone()), None, "that's the usual sign-in");
        assert!(read_account(&plan).is_some());
    }

    #[test]
    fn a_thread_only_starts_if_the_account_you_picked_pays() {
        let direct = "firstParty";
        let plan = json!({"subscriptionType": "Claude Max", "apiProvider": direct});
        let through_work = json!({"subscriptionType": "Claude Max", "apiProvider": "gateway"});
        let signed_out = json!({"tokenSource": "none", "apiProvider": direct});
        let key = json!({"tokenSource": "claude.ai", "apiKeySource": "ANTHROPIC_API_KEY",
            "apiProvider": direct});
        let helper = json!({"tokenSource": "apiKeyHelper", "apiKeySource": "apiKeyHelper",
            "apiProvider": direct});
        let token = json!({"tokenSource": "CLAUDE_CODE_OAUTH_TOKEN", "apiProvider": direct});
        let bedrock = json!({"apiProvider": "bedrock"});

        let instead = |sign_in: SignInSpec| {
            let all = [
                &plan,
                &through_work,
                &signed_out,
                &key,
                &helper,
                &token,
                &bedrock,
            ];
            all.map(|account| pays_instead(account, &sign_in))
        };
        let some = |way: &str| Some(way.to_owned());
        let (key, helper, token, bedrock) = (
            some("ANTHROPIC_API_KEY"),
            some("apiKeyHelper"),
            some("CLAUDE_CODE_OAUTH_TOKEN"),
            some("bedrock"),
        );
        let picked_plan = SignInSpec {
            on_plan: true,
            ..SignInSpec::default()
        };
        assert_eq!(
            instead(picked_plan.clone()),
            [
                None,
                None,
                None,
                key.clone(),
                helper.clone(),
                token,
                bedrock.clone()
            ]
        );
        let token_on_the_device = SignInSpec {
            as_it_is: true,
            ..picked_plan
        };
        assert_eq!(
            instead(token_on_the_device),
            [None, None, None, key, helper.clone(), None, bedrock.clone()]
        );
        let picked_key = SignInSpec {
            api_key: some("sk-ant"),
            ..SignInSpec::default()
        };
        assert_eq!(instead(picked_key)[3..5], [None, helper]);
        assert_eq!(pays_instead(&Value::Null, &SignInSpec::default()), None);

        let of = |as_it_is, on_plan, provider| {
            is_anthropics_own(&SignInSpec {
                as_it_is,
                on_plan,
                provider,
                ..SignInSpec::default()
            })
        };
        assert!(of(false, false, None) && of(true, true, None));
        assert!(!of(true, false, None), "it may be Bedrock");
        assert!(!of(
            false,
            false,
            Some(meh_harness::ProviderSpec::default())
        ));
        assert!(paid_by_another("bedrock").contains("paid with Amazon Bedrock, not"));
        const SHOWN_AS_WORDS: usize = 200;
        assert!(paid_by_another(KEY).len() < SHOWN_AS_WORDS);
    }

    mod state_machine;

    struct Told(mpsc::UnboundedSender<String>);

    impl Host for Told {
        fn call(&self, _: ThreadId, name: String, _: Value) -> meh_harness::Work<Value> {
            let tell = self.0.clone();
            Box::pin(async move {
                let _ = tell.send(name);
                json!({})
            })
        }
    }

    struct Panics;

    impl Host for Panics {
        fn call(&self, _: ThreadId, _: String, _: Value) -> meh_harness::Work<Value> {
            panic!("on purpose")
        }
    }

    #[tokio::test]
    async fn a_panic_ends_every_claude_thread_instead_of_leaving_them_waiting() {
        let (ours, mut theirs) = tokio::io::duplex(4096);
        let (reader, writer) = tokio::io::split(ours);
        let sidecar = Sidecar::connect(reader, writer, Some(Arc::new(Panics)));
        let mut inboxes = [1, 2].map(|run| {
            let (notes, inbox) = mpsc::unbounded_channel();
            let thread = ThreadId::made_at(run);
            let route = Route { thread, notes };
            sidecar.routes.lock().unwrap().insert(run, route);
            inbox
        });
        assert!(!sidecar.is_closed());

        let asks = json!({"id": 1, "method": "tool", "params": {"run": 1, "name": "x"}});
        let line = format!("{asks}\n");
        tokio::io::AsyncWriteExt::write_all(&mut theirs, line.as_bytes())
            .await
            .unwrap();
        assert!(inboxes[1].recv().await.is_none());
        meh_testing::until(async || sidecar.is_closed(), |is_closed| *is_closed).await;
    }

    struct Node {
        heard: Lines<BufReader<ReadHalf<DuplexStream>>>,
        says: WriteHalf<DuplexStream>,
    }

    impl Node {
        async fn hears(&mut self, method: &str) -> Value {
            let line = self.heard.next_line().await.unwrap().unwrap();
            let message: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(message["method"], method, "{message}");
            message
        }

        async fn says(&mut self, message: Value) {
            let line = format!("{message}\n");
            self.says.write_all(line.as_bytes()).await.unwrap();
        }
    }

    fn sidecar() -> (Node, Sidecar) {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (reader, writer) = tokio::io::split(ours);
        let (heard, says) = tokio::io::split(theirs);
        let heard = BufReader::new(heard).lines();
        let sidecar = Sidecar::connect(
            reader,
            writer,
            Some(Arc::new(Told(mpsc::unbounded_channel().0))),
        );
        (Node { heard, says }, sidecar)
    }

    async fn starts(
        node: &mut Node,
        sidecar: &Sidecar,
    ) -> (Claude, mpsc::UnboundedReceiver<Output>) {
        let spec = StartSession {
            choice: ModelChoice {
                model: "sonnet".into(),
                effort: None,
            },
            tools: json!([]),
            ..StartSession::pretend(ThreadId::made_at(1), Harness::ClaudeCode, "/work".into())
        };
        let environment = BTreeMap::new();
        let start = sidecar.start(spec, &environment, Path::new("meh"));
        let answers = async {
            let start = node.hears("start").await;
            node.says(json!({"id": start["id"], "result": {}})).await;
        };
        let (started, ()) = tokio::join!(start, answers);
        started.unwrap()
    }

    #[tokio::test]
    async fn a_start_nobody_waits_for_anymore_is_stopped() {
        let (mut node, sidecar) = sidecar();
        let asked = {
            let mut start = Box::pin(starts(&mut node, &sidecar));
            tokio::select! {
                biased;
                _ = &mut start => panic!("it was answered"),
                () = std::future::ready(()) => {}
            }
            sidecar.runs.load(Ordering::Relaxed)
        };
        assert_eq!(asked, 1);
        let mut heard = node.heard.next_line().await.unwrap().unwrap();
        if heard.contains("\"start\"") {
            heard = node.heard.next_line().await.unwrap().unwrap();
        }
        let stopped: Value = serde_json::from_str(&heard).unwrap();
        assert_eq!(stopped["method"], "stop");
        assert_eq!(stopped["params"]["run"], 0);
        assert!(sidecar.routes.lock().unwrap().is_empty());
    }

    async fn started() -> (Claude, mpsc::UnboundedReceiver<Output>, Node, Sidecar) {
        let (mut node, sidecar) = sidecar();
        let (claude, outputs) = starts(&mut node, &sidecar).await;
        (claude, outputs, node, sidecar)
    }

    #[tokio::test]
    async fn what_the_claude_before_it_still_says_isnt_taken_for_what_the_next_one_says() {
        let (mut node, sidecar) = sidecar();
        let (before, _) = starts(&mut node, &sidecar).await;
        let stopped = before.run;
        drop(before);
        node.hears("stop").await;
        let (claude, mut outputs) = starts(&mut node, &sidecar).await;
        let begins = json!({"type": "stream_event", "event": {"type": "message_start",
            "message": {"id": "m"}}});
        for (method, params) in [
            ("message", json!({"run": stopped, "message": begins})),
            ("closed", json!({"run": stopped, "error": null})),
            (
                "title",
                json!({"run": claude.run, "title": "Paint the shed"}),
            ),
        ] {
            node.says(json!({"method": method, "params": params})).await;
        }
        let first = outputs.recv().await;
        assert_eq!(first, Some(Output::Title("Paint the shed".into())));
    }

    fn nobodys() -> Arc<Mutex<Translator>> {
        Arc::new(Mutex::new(Translator::new("/work")))
    }

    async fn takes(node: &mut Node, method: &str) -> Value {
        let mut asked = node.hears(method).await;
        node.says(json!({"id": asked["id"], "result": {}})).await;
        asked["params"].take()
    }

    fn heard(handover: &str, is_saved: bool) -> Option<Output> {
        let handover = handover.to_owned();
        Some(Output::Heard { handover, is_saved })
    }

    async fn is_named(
        outputs: &mut mpsc::UnboundedReceiver<Output>,
        handover: &str,
        is_saved: bool,
    ) {
        loop {
            match outputs.recv().await {
                said @ Some(Output::Heard { .. }) => {
                    break assert_eq!(said, heard(handover, is_saved));
                }
                said => assert!(said.is_some()),
            }
        }
    }

    #[tokio::test]
    async fn claude_says_what_it_read_before_it_answers() {
        let (mut claude, mut outputs, mut node, _sidecar) = started().await;
        let run = claude.run;
        let (sent, params) = tokio::join!(sends(&mut claude), takes(&mut node, "send"));
        sent.unwrap();
        assert_eq!(params["handover"], "h-1");
        assert!(claude.may_begin_what_it_hasnt_read());
        let says = async |node: &mut Node, message: Value| {
            let params = json!({"run": run, "message": message});
            node.says(json!({"method": "message", "params": params}))
                .await;
        };
        let reads = |handover: &str| json!({"type": "user", "uuid": handover, "isReplay": true});
        let started = Some(Output::Event(EventKind::TurnStarted));
        assert_eq!(outputs.recv().await, started);
        says(&mut node, reads("h-1")).await;
        is_named(&mut outputs, "h-1", false).await;

        let later = [Block::text("And test it.")];
        let (steered, params) =
            tokio::join!(claude.steer("h-2", &later), takes(&mut node, "steer"));
        steered.unwrap();
        assert_eq!(params["handover"], "h-2");
        let answers = json!({"type": "assistant", "message": {"id": "m1",
            "content": [{"type": "text", "text": "Both are done."}]}});
        for said in [reads("h-2"), answers] {
            says(&mut node, said).await;
        }
        assert_eq!(outputs.recv().await, heard("h-2", false));
        let answered = outputs.recv().await;
        assert!(
            matches!(
                answered,
                Some(Output::Event(EventKind::AgentMessage { .. }))
            ),
            "{answered:?}"
        );
        assert!(!claude.may_begin_what_it_hasnt_read());

        for (is_back, may_begin) in [(false, true), (true, false)] {
            let handover = format!("given-{is_back}");
            let (steered, _) =
                tokio::join!(claude.steer(&handover, &later), takes(&mut node, "steer"));
            steered.unwrap();
            let gives = async {
                let asked = node.hears("give_back").await;
                assert_eq!(asked["params"]["handover"], handover);
                let result = json!({"is_back": is_back});
                node.says(json!({"id": asked["id"], "result": result}))
                    .await;
            };
            let (given, ()) = tokio::join!(claude.give_back(&handover), gives);
            let expected = if is_back {
                GivenBack::Back
            } else {
                GivenBack::Read
            };
            assert_eq!(given, Ok(expected));
            assert_eq!(claude.may_begin_what_it_hasnt_read(), may_begin);
        }

        let (steered, _) = tokio::join!(claude.steer("h-3", &later), takes(&mut node, "steer"));
        steered.unwrap();
        let over = json!({"type": "result", "subtype": "success",
            "user_message_uuid": "h-3", "user_message_uuids": ["h-1", "h-3"]});
        says(&mut node, over).await;
        is_named(&mut outputs, "h-3", true).await;
    }

    async fn sends(claude: &mut Claude) -> Result<(), NotSent> {
        let choice = ModelChoice {
            model: "sonnet".into(),
            effort: None,
        };
        claude.send("h-1", &[Block::text("hello")], &choice).await
    }

    #[tokio::test]
    async fn claude_says_whether_it_took_a_message_it_failed_on() {
        let (mut claude, mut outputs, mut node, _sidecar) = started().await;
        for (code, expected) in [
            (Some(NOT_RUNNING), NotSent::Stopped),
            (None, NotSent::Refused("no".into())),
        ] {
            let refuses = async {
                let send = node.hears("send").await;
                let error = json!({"code": code, "message": "no"});
                node.says(json!({"id": send["id"], "error": error})).await;
            };
            let (sent, ()) = tokio::join!(sends(&mut claude), refuses);
            assert_eq!(sent, Err(expected));
            assert!(outputs.try_recv().is_err(), "that's no turn");
        }
        let takes = async {
            let send = node.hears("send").await;
            node.says(json!({"id": send["id"], "result": {}})).await;
        };
        assert_eq!(tokio::join!(sends(&mut claude), takes).0, Ok(()));
        let first = outputs.recv().await;
        assert_eq!(first, Some(Output::Event(EventKind::TurnStarted)));
        assert!(outputs.try_recv().is_err(), "only what it took is a turn");

        let stops = async {
            node.hears("send").await;
            drop(node);
        };
        let (sent, ()) = tokio::join!(sends(&mut claude), stops);
        assert_eq!(sent, Err(NotSent::Unsure));
    }

    #[tokio::test]
    async fn an_idle_claude_that_exits_ends_what_it_says() {
        for all_of_them in [true, false] {
            let (claude, mut outputs, mut node, _sidecar) = started().await;
            let closed = json!({"run": claude.run, "error": null});
            if !all_of_them {
                node.says(json!({"method": "closed", "params": closed}))
                    .await;
            }
            let still_there = (!all_of_them).then_some(node);
            assert_eq!(meh_testing::soon(outputs.recv()).await, None);
            drop(still_there);
        }
    }

    #[tokio::test]
    async fn a_wake_up_that_never_came_is_forgotten() {
        let (notes, inbox) = mpsc::unbounded_channel();
        let (say, mut outputs) = mpsc::unbounded_channel();
        tokio::spawn(pump(inbox, nobodys(), say));
        let missed = json!([{"id": "c1", "recurring": false, "prompt": "Look",
            "next_fire_at": now_ms() - 60 * 60 * 1000}]);
        let _ = notes.send(Note::WakeUps(missed));
        let mut left = vec![];
        while left.len() < 2 {
            let said = meh_testing::soon(outputs.recv()).await.unwrap();
            if let Output::Event(EventKind::WakeUps { wake_ups }) = said {
                left.push(wake_ups.len());
            }
        }
        assert_eq!(left, [1, 0]);
    }

    #[tokio::test]
    async fn a_job_on_disk_that_ran_in_a_turn_you_stopped_is_over() {
        let (claude, mut outputs, mut node, _sidecar) = started().await;
        let job = json!([{"id": "d1", "prompt": "Look", "on_disk": true}]);
        let over = json!({"type": "result", "subtype": "success"});
        for (method, key, value) in [
            ("wake_ups", "wake_ups", &job),
            ("message", "message", &over),
            ("on_disk", "wake_ups", &json!([])),
            ("message", "message", &over),
        ] {
            let params = json!({"run": claude.run, key: value});
            node.says(json!({"method": method, "params": params})).await;
        }
        let mut left = vec![];
        while left.len() < 2 {
            let said = meh_testing::soon(outputs.recv()).await.unwrap();
            if let Output::Event(EventKind::WakeUps { wake_ups }) = said {
                left.push(wake_ups.len());
            }
        }
        assert_eq!(left, [1, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn what_ran_in_the_background_is_over_once_claude_has_had_its_chance_to_go_on() {
        let changed = |tasks: Value| {
            let kind = "background_tasks_changed";
            Note::Message(json!({"type": "system", "subtype": kind, "tasks": tasks}))
        };
        let (notes, inbox) = mpsc::unbounded_channel();
        let (say, mut outputs) = mpsc::unbounded_channel();
        tokio::spawn(pump(inbox, nobodys(), say));
        let tests = json!([{"task_id": "b1", "description": "Run the tests"}]);
        let _ = notes.send(changed(tests));
        let _ = notes.send(changed(json!([])));
        let mut left = vec![];
        for _ in 0..2 {
            let Some(Output::Event(EventKind::Background { tasks })) = outputs.recv().await else {
                panic!("something else happened");
            };
            left.push(tasks.len());
        }
        assert_eq!(left, [1, 0]);
    }

    #[tokio::test]
    async fn a_tool_waits_for_what_was_said_before_it() {
        let thread = ThreadId::made_at(1);
        let (notes, inbox) = mpsc::unbounded_channel();
        let routes = Routes::default();
        let listens = Route { thread, notes };
        routes.lock().unwrap().insert(1, listens);
        let (ours, _theirs) = tokio::io::duplex(4096);
        let (reader, writer) = tokio::io::split(ours);
        let (peer, _) = rpc::connect(reader, writer, None);
        let (call, mut called) = mpsc::unbounded_channel();
        let (send, incoming) = mpsc::unbounded_channel();
        tokio::spawn(route(incoming, peer, routes, Some(Arc::new(Told(call)))));

        let said = json!({"type": "assistant", "message": {"id": "m",
            "content": [{"type": "text", "text": "Two ways to do it."}]}});
        let _ = send.send(Incoming::Notification {
            method: "message".into(),
            params: json!({"run": 1, "message": said}),
        });
        let _ = send.send(Incoming::Request {
            id: json!(1),
            method: "tool".into(),
            params: json!({"run": 1, "name": "user_ask"}),
        });
        meh_testing::comes_to_rest().await;
        assert!(called.try_recv().is_err(), "nothing it said is through yet");

        let (say, mut outputs) = mpsc::unbounded_channel();
        tokio::spawn(pump(inbox, nobodys(), say));
        assert_eq!(called.recv().await.as_deref(), Some("user_ask"));
        let mut before = std::iter::from_fn(|| outputs.try_recv().ok());
        assert!(
            before.any(|output| matches!(output, Output::Event(EventKind::AgentMessage { .. })))
        );
    }

    #[tokio::test]
    async fn sidecar_ask_returns_answer_and_refuses_wrong_payer() {
        let (mut node, sidecar) = sidecar();
        let sign_in = SignInSpec {
            on_plan: true,
            ..SignInSpec::default()
        };
        let asking = sidecar.ask(
            Path::new("/bin/claude"),
            &sign_in,
            "claude-sonnet-4-6",
            "Name this thread",
            "sess-1",
            None,
        );
        let server = async {
            let asked = node.hears("ask").await;
            assert_eq!(asked["params"]["model"], "claude-sonnet-4-6");
            assert_eq!(asked["params"]["session"], "sess-1");
            assert_eq!(asked["params"]["on_plan"], true);
            assert_eq!(asked["params"]["expected_pay"], "");
            node.says(json!({"id": asked["id"], "result": {"text": "  Fix token refresh  "}}))
                .await;
        };
        let (said, ()) = tokio::join!(asking, server);
        assert_eq!(said.unwrap(), "Fix token refresh");

        let asking_wrong_payer = sidecar.ask(
            Path::new("/bin/claude"),
            &sign_in,
            "default",
            "Name this thread",
            "sess-2",
            None,
        );
        let server_wrong = async {
            let asked = node.hears("ask").await;
            assert!(asked["params"]["model"].is_null());
            node.says(json!({"id": asked["id"], "result": {"paid_by": "ANTHROPIC_API_KEY"}}))
                .await;
        };
        let (refused, ()) = tokio::join!(asking_wrong_payer, server_wrong);
        let why = refused.unwrap_err();
        assert!(why.contains("not the account you picked"), "{why}");
    }

    #[tokio::test]
    async fn dropping_sidecar_ask_notifies_cancel_ask() {
        let (mut node, sidecar) = sidecar();
        let sign_in = SignInSpec::default();
        let ask_id = {
            let asking = sidecar.ask(
                Path::new("/bin/claude"),
                &sign_in,
                "default",
                "Name this thread",
                "sess-cancel",
                None,
            );
            let mut asking = std::pin::pin!(asking);
            let asked = tokio::select! {
                _ = &mut asking => panic!("ask should wait for reply"),
                asked = node.hears("ask") => asked,
            };
            asked["params"]["ask_id"].as_u64().unwrap()
        };
        let cancelled = node.hears("cancel_ask").await;
        assert_eq!(cancelled["params"]["ask_id"], ask_id);
    }
    #[tokio::test]
    async fn closing_mid_response_sends_the_cut_off_response_before_cutting_off() {
        let start = json!({"type": "stream_event", "event": {"type": "message_start",
            "message": {"id": "m", "model": "big",
                "usage": {"input_tokens": 3, "output_tokens": 1}}}});
        for reason in [Some("it crashed".to_owned()), None] {
            let (notes, inbox) = mpsc::unbounded_channel();
            let (say, mut outputs) = mpsc::unbounded_channel();
            tokio::spawn(pump(inbox, nobodys(), say));
            let _ = notes.send(Note::Message(start.clone()));
            match reason.clone() {
                Some(reason) => {
                    let _ = notes.send(Note::Closed(Some(reason)));
                }
                None => drop(notes),
            }
            let mut said = vec![];
            while let Some(output) = outputs.recv().await {
                said.push(output);
            }
            let responded = said
                .iter()
                .position(|output| {
                    matches!(output, Output::Event(EventKind::Responded(response))
                        if response.cut_off && response.usage.is_none())
                })
                .unwrap_or_else(|| panic!("{said:?}"));
            let cutoff = said
                .iter()
                .position(|output| matches!(output, Output::CutOff(_)))
                .unwrap_or_else(|| panic!("{said:?}"));
            assert!(responded < cutoff, "{said:?}");
            assert_eq!(
                said.iter()
                    .filter(|output| matches!(output, Output::Event(EventKind::Responded(_))))
                    .count(),
                1
            );
        }
    }

    #[tokio::test]
    async fn closing_after_a_completed_response_or_while_idle_adds_no_response() {
        let (notes, inbox) = mpsc::unbounded_channel();
        let (say, mut outputs) = mpsc::unbounded_channel();
        tokio::spawn(pump(inbox, nobodys(), say));
        let _ = notes.send(Note::Closed(None));
        drop(notes);
        let mut said = vec![];
        while let Some(output) = outputs.recv().await {
            said.push(output);
        }
        assert!(said.is_empty(), "{said:?}");

        let (notes, inbox) = mpsc::unbounded_channel();
        let (say, mut outputs) = mpsc::unbounded_channel();
        tokio::spawn(pump(inbox, nobodys(), say));
        let start = json!({"type": "stream_event", "event": {"type": "message_start",
            "message": {"id": "m", "model": "big",
                "usage": {"input_tokens": 3, "output_tokens": 1}}}});
        let end = json!({"type": "stream_event", "event": {"type": "message_delta",
            "usage": {"output_tokens": 5}}});
        let _ = notes.send(Note::Message(start));
        let _ = notes.send(Note::Message(end));
        let _ = notes.send(Note::Closed(None));
        drop(notes);
        let mut said = vec![];
        while let Some(output) = outputs.recv().await {
            said.push(output);
        }
        let responses: Vec<_> = said
            .iter()
            .filter_map(|output| match output {
                Output::Event(EventKind::Responded(response)) => Some(response),
                _ => None,
            })
            .collect();
        assert_eq!(responses.len(), 1, "{said:?}");
        assert!(!responses[0].cut_off);
        assert!(responses[0].usage.is_some());
        assert!(
            said.iter()
                .any(|output| matches!(output, Output::CutOff(_)))
        );
    }
}
