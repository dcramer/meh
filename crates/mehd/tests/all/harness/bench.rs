use super::{
    host::Meh,
    mind::Mind,
    network::{Certificate, PretendAnthropic, is_for_a_name},
    openai::PretendOpenai,
    site::Site,
};
use meh_daemon_common::home::Home;
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use mehd::{
    adapter::{
        Catalog, Work,
        agents::{Agents, Programs},
    },
    agent_socket::AgentSocket,
    commands::shell,
    install::Installer,
    runner::{ProviderSpec, Runtime, SignInSpec, client::Runners},
    store::Store,
    worker::{Limits, NewThread, Update, Worker},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast::Receiver;

const ANTIGRAVITY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/antigravity.mjs");
pub const A_CHATGPT_PLAN: &str = "codex-chatgpt-one";
pub const A_SHARED_KEY: &str = "provider/one";

pub async fn ends(updates: &mut Receiver<Update>) -> TurnEnd {
    ends_with(updates).await.0
}

pub async fn ends_with(updates: &mut Receiver<Update>) -> (TurnEnd, Usage) {
    loop {
        let update = meh_testing::soon(updates.recv()).await;
        if let Update::Event { event, .. } = update.unwrap()
            && let EventKind::TurnFinished { end, usage, .. } = event.kind
        {
            return (end, usage.all);
        }
    }
}

pub struct RunnerGuard {
    pub known: Arc<Mutex<Vec<Arc<Runners>>>>,
    home: PathBuf,
}

impl RunnerGuard {
    fn still_there(&self) -> Vec<u32> {
        let files = std::fs::read_dir(self.home.join("run"));
        let files = files.into_iter().flatten().flatten().map(|it| it.path());
        let files = files.filter(|file| file.extension().is_some_and(|its| its == "pid"));
        let pids = files.filter_map(|file| std::fs::read_to_string(file).ok()?.trim().parse().ok());
        pids.filter(|pid| self.is_from_here(*pid)).collect()
    }

    fn is_from_here(&self, pid: u32) -> bool {
        let mut ps = std::process::Command::new("ps");
        let said = ps.args(["-wwo", "args=", "-p", &pid.to_string()]).output();
        let home = self.home.to_string_lossy();
        String::from_utf8_lossy(&said.unwrap().stdout).contains(&*home)
    }
}

impl Drop for RunnerGuard {
    fn drop(&mut self) {
        for runners in self.known.lock().unwrap().iter() {
            runners.kill_spawned_now();
        }
        for pid in self.still_there() {
            let mut kill = std::process::Command::new("kill");
            let _ = kill.args(["-TERM", &pid.to_string()]).output();
        }
    }
}

pub struct Bench {
    pub runners: RunnerGuard,
    pub site: Site,
    pub account: PathBuf,
    pub profile: ProfileId,
    pub harness: Harness,
    pub choice: ModelChoice,
    pub sign_in: SignInSpec,
    pub on_a_chatgpt_plan: bool,
    pub node: PathBuf,
    pub meh: Arc<Meh>,
    pub anthropic: PretendAnthropic,
    pub openai: PretendOpenai,
    pub agent_socket: Arc<AgentSocket>,
}

impl Bench {
    pub async fn pretend(harness: Harness, as_it_is: bool) -> Self {
        let certificate = Certificate::for_anthropic();
        let anthropic = PretendAnthropic::as_an_address_and_a_proxy(&certificate).await;
        let site = Site::new();
        let trusted = site.write("network.pem", &certificate.pem);
        let mut settings = json!({"env": {"HTTPS_PROXY": anthropic.url, "NO_PROXY": "127.0.0.1",
            "NODE_EXTRA_CA_CERTS": trusted}});
        if as_it_is {
            settings["env"]["ANTHROPIC_API_KEY"] = json!("made-up");
        }
        site.write("account/settings.json", settings);
        site.is_a_repository();
        site.write("agents/antigravity/version", "1.6.0");
        let program = site.path("agents/antigravity/antigravity");
        std::os::unix::fs::symlink(ANTIGRAVITY, program).unwrap();
        let mut bench = Self::at(site, harness, Meh::default(), anthropic).await;
        bench.sign_in.as_it_is = as_it_is;
        bench.sign_in.api_key = (!as_it_is).then(|| "made-up".to_owned());
        bench.uses_a_pretend_provider();
        bench
    }

    pub async fn at(site: Site, harness: Harness, meh: Meh, anthropic: PretendAnthropic) -> Self {
        let openai = PretendOpenai::with(anthropic.mind.clone()).await;
        let agent_socket = AgentSocket::new(&site.path("run"), env!("CARGO_BIN_EXE_mehd").into());
        *meh.3.lock().unwrap() = Some((site.path("shell"), shell::a_persons_own()));
        let meh = Arc::new(meh);
        let plan = openai.account.clone();
        let owner = Arc::new(move |method: String, params: Value| {
            let is_lent = [A_CHATGPT_PLAN, A_SHARED_KEY].map(|name| params["name"] == name);
            let is_known = method == "token" && is_lent.contains(&true);
            let token = is_known.then(|| json!(plan.lock().unwrap().key));
            Box::pin(async move { token.ok_or_else(|| "no".to_owned()) }) as Work<_>
        });
        agent_socket.clone().open(None, owner).await.unwrap();
        let account = site.path("account");
        Self {
            runners: RunnerGuard {
                known: Arc::default(),
                home: site.path(""),
            },
            sign_in: SignInSpec {
                home: Some(account.clone()),
                settings_from: Some(account.clone()),
                ..SignInSpec::default()
            },
            choice: ModelChoice {
                model: match harness {
                    Harness::ClaudeCode => "sonnet",
                    Harness::Codex => "fake-model",
                    Harness::Antigravity => "",
                    Harness::Added(_) => panic!("the kit in adapted.rs tests it"),
                }
                .into(),
                effort: None,
            },
            profile: ProfileId::made_at(1),
            on_a_chatgpt_plan: false,
            node: "node".into(),
            site,
            account,
            harness,
            meh,
            anthropic,
            openai,
            agent_socket,
        }
    }

    pub fn uses_a_pretend_provider(&self) {
        let config = format!(
            "model_provider = \"fake\"\n[model_providers.fake]\nname = \"Fake\"\n\
             base_url = \"{}\"\nwire_api = \"responses\"\nrequires_openai_auth = true\n",
            self.openai.url
        );
        self.site.write("account/config.toml", config);
    }

    pub async fn on_your_account(harness: Harness) -> Self {
        let mut bench = Self::pretend(harness, false).await;
        bench.sign_in = SignInSpec::default();
        bench
    }

    pub fn pays_with_a_shared_key(&mut self, key: &str, models: &[&str]) {
        let api = match self.harness {
            Harness::Codex => &self.openai.url,
            _ => &self.anthropic.url,
        };
        self.sign_in.api_key = None;
        self.sign_in.provider = Some(ProviderSpec {
            name: "Acme".to_owned(),
            api: api.clone(),
            key: key.to_owned(),
            lent_as: A_SHARED_KEY.to_owned(),
            models: models.iter().map(|id| (*id).to_owned()).collect(),
            ..ProviderSpec::default()
        });
        models[0].clone_into(&mut self.choice.model);
        key.clone_into(&mut self.openai.account.lock().unwrap().key);
    }

    pub fn mind(&self) -> &Mind {
        &self.anthropic.mind
    }

    pub fn installer(&self) -> Installer {
        let folder = match self.harness {
            Harness::ClaudeCode | Harness::Codex => {
                let agents = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../agents");
                agents.canonicalize().unwrap()
            }
            Harness::Antigravity => self.site.path("agents"),
            Harness::Added(_) => panic!("the kit in adapted.rs tests it"),
        };
        Installer::given(folder, self.node.clone())
    }

    pub fn program(&self) -> PathBuf {
        self.installer().ready(self.harness).unwrap().path
    }

    pub async fn stops(&self, thread: ThreadId) {
        let runners = self.runners.known.lock().unwrap().last().cloned();
        let runtime = runners.unwrap().runtime();
        runtime.stop_processes(&[thread], None).await.unwrap();
    }

    pub fn start(&self) -> (Arc<Agents>, Worker) {
        self.start_with(Limits::default())
    }

    pub fn set_plan_token(runners: &Mutex<Vec<Arc<Runners>>>, token: String) {
        let tokens = BTreeMap::from([(A_CHATGPT_PLAN.to_owned(), token)]);
        for runner in runners.lock().unwrap().iter() {
            runner.set_tokens(tokens.clone());
        }
    }

    fn parts(&self) -> (Arc<Runners>, Arc<Agents>, Store) {
        let openai = self.on_a_chatgpt_plan.then(|| self.openai.url.clone());
        let programs = Programs {
            openai: openai.unwrap_or_default(),
            installer: Arc::new(self.installer()),
        };
        let runners = Runners::new(
            Home(self.site.path("")),
            super::served::program(&self.site),
            self.meh.clone(),
        );
        if self.on_a_chatgpt_plan {
            let token = self.openai.account.lock().unwrap().key.clone();
            runners.set_tokens(BTreeMap::from([(A_CHATGPT_PLAN.to_owned(), token)]));
        }
        if let Some(its) = &self.sign_in.provider {
            let lent = (its.lent_as.clone(), its.key.clone());
            runners.set_tokens(BTreeMap::from([lent]));
        }
        self.runners.known.lock().unwrap().push(runners.clone());
        let runtime = runners.runtime();
        let agents = Arc::new(Agents::new(
            programs,
            self.meh.clone(),
            self.agent_socket.clone(),
            runtime,
        ));
        let mut sign_in = self.sign_in.clone();
        sign_in.plan = self.on_a_chatgpt_plan.then(|| agents.plan(A_CHATGPT_PLAN));
        agents.set_profile(self.profile, self.harness, sign_in);
        let store = Store::open(&self.site.path("threads.db")).unwrap();
        (runners, agents, store)
    }

    pub fn start_with(&self, limits: Limits) -> (Arc<Agents>, Worker) {
        let (runners, agents, store) = self.parts();
        let worker = Worker::start_with(store, agents.clone(), runners.runtime(), limits).unwrap();
        (agents, worker)
    }

    pub async fn start_attached(&self, limits: Limits) -> (Arc<Agents>, Worker, Arc<Runners>) {
        let (runners, agents, store) = self.parts();
        let attached = runners.attach_all(false).await.unwrap();
        let mut store_acked = BTreeMap::new();
        for thread in store.reads().all().unwrap().into_keys() {
            if let Ok(local) = store.local(thread)
                && let Some(run) = local.run
            {
                store_acked.insert(run.id, run.acked);
            }
        }
        let worker =
            Worker::start_with_attached(store, agents.clone(), runners.runtime(), limits, attached)
                .unwrap();
        runners.begin_all(store_acked, BTreeMap::new()).await;
        (agents, worker, runners)
    }

    pub async fn thread(&self, worker: &Worker, text: &str) -> ThreadId {
        worker.create(self.new_thread(text)).await.unwrap()
    }

    pub fn new_thread(&self, text: &str) -> NewThread {
        NewThread {
            sandbox: None,
            message: None,
            is_chat: false,
            is_folder: false,
            id: ThreadId::made_at(1),
            title: None,
            setup: Default::default(),
            project: ProjectId::made_at(1),
            profile: self.profile,
            choice: self.choice.clone(),
            repo: self.site.path("repo"),
            root: self.site.path("trees"),
            from: "main".into(),
            parent: None,
            sender: None,
            content: vec![Block::text(text)],
            device: None,
            notes: Default::default(),
            not_fetched: None,
        }
    }

    pub async fn say(&self, worker: &Worker, thread: ThreadId, text: &str) {
        let person = Some(DeviceId::made_at(1));
        let content = vec![Block::text(text)];
        worker.send(thread, content, person).await.unwrap();
    }

    pub fn conversations(&self) -> Vec<String> {
        let mut all = self.anthropic.conversations();
        all.extend(self.openai.conversations());
        all
    }

    pub fn last_conversation_with(&self, said: &str) -> Option<String> {
        self.conversations()
            .into_iter()
            .rfind(|heard| heard.contains(said))
    }

    pub fn last_heard(&self, said: &str) -> String {
        let by_claude = self.anthropic.heard().into_iter();
        let by_claude = by_claude
            .filter(|asked| asked.path == "/v1/messages" && !is_for_a_name(&asked.request))
            .map(|asked| asked.request["messages"].to_string());
        let by_codex = self.openai.heard().into_iter();
        let by_codex = by_codex.map(|asked| asked.request["input"].to_string());
        let by_antigravity = std::fs::read_to_string(self.account.join("heard.jsonl"));
        let by_antigravity = by_antigravity.unwrap_or_default();
        let by_antigravity = by_antigravity.lines().map(str::to_owned);
        let all = by_claude.chain(by_codex).chain(by_antigravity);
        let mut all: Vec<_> = all.collect();
        all.retain(|heard| heard.contains(said));
        all.pop().unwrap()
    }
}

pub fn processes_of(thread: ThreadId) -> Vec<String> {
    let mark = format!("MEH_THREAD={thread}");
    let mut all = environments();
    all.retain(|(_, variables)| variables.contains(&mark));
    all.into_iter().map(|(pid, _)| pid).collect()
}

#[cfg(target_os = "linux")]
fn environments() -> Vec<(String, Vec<String>)> {
    let all = std::fs::read_dir("/proc").unwrap();
    let all = all.filter_map(|entry| {
        let pid = entry.ok()?.file_name().into_string().ok()?;
        let environment = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        let variables = String::from_utf8_lossy(&environment);
        let variables = variables.split('\0').map(str::to_owned).collect();
        Some((pid, variables))
    });
    all.collect()
}

#[cfg(not(target_os = "linux"))]
fn environments() -> Vec<(String, Vec<String>)> {
    let listed = std::process::Command::new("ps")
        .args(["-AEwwo", "pid=,command="])
        .output();
    let listed = listed.unwrap().stdout;
    let listed = String::from_utf8_lossy(&listed);
    let all = listed.lines().filter_map(|process| {
        let mut words = process.split_whitespace().map(str::to_owned);
        Some((words.next()?, words.collect()))
    });
    all.collect()
}
