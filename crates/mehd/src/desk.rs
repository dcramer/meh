//! Does what gateways ask of this computer, and tells them what happens here.
//!
//! A gateway in the same process and one across the network use exactly this, so
//! there's one way for things to work, not two (GW1).

use crate::{
    adapter::{Launcher, SignIn},
    connectors::{self, Connectors, Serving, Source},
    doctor,
    found_servers::{Found, Places},
    github, install, moving, now_ms,
    panels::{self, preview},
    processes::Environment,
    proxy::{self, Proxy},
    reporting,
    secrets::{
        chatgpt_name, connector_secret, connector_sign_in, is_chatgpt, key_name, key_of,
        secret_name, server_secrets,
    },
    tags,
    terminal::{Start, Terminals},
    tools,
    update::Updates,
    worker::{NewThread, Update, Worker, WorkerError},
    worktree,
};
use meh_link::{
    api::{
        BlobReply, Commits, FoundAccount, FoundRepository, Lent, Order, Report, StartThread,
        TerminalAction, TerminalChunk, ThreadCommand, UsageReport, UsedTurn, What, Why,
        WorkerCommand, WorkerInfo,
    },
    pairing::Bytes,
    place,
    shared::{self, Profile, State},
};
use meh_proto::{
    event::{Archived, EventKind, TurnEnd},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness, Model},
    quota::Reading,
    thread::Summary,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    pin::{Pin, pin},
    sync::{Arc, Mutex, Weak},
    task::Poll,
};
use tokio::sync::{Notify, broadcast, mpsc, oneshot};
use tracing::{Instrument, Span, field::Empty};

/// Everything mehd keeps, under `~/.meh`.
#[derive(Clone, Debug)]
pub struct Home(pub PathBuf);

impl Home {
    pub fn worktrees(&self) -> PathBuf {
        self.0.join("worktrees")
    }
    pub fn repositories(&self) -> PathBuf {
        self.0.join("repositories")
    }
    pub fn accounts(&self) -> PathBuf {
        self.0.join("accounts")
    }
}

/// A settings folder an agent can be signed in from, and who was last found there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    harness: Harness,
    /// `None` for the agent's usual one.
    folder: Option<PathBuf>,
    account: Option<Account>,
    models: Vec<Model>,
}

#[derive(Clone)]
pub struct Desk(Arc<Inner>);

struct Inner {
    own: DeviceId,
    home: Home,
    proxy: Proxy,
    connectors: Connectors,
    worker: Worker,
    launcher: Arc<dyn Launcher>,
    updates: Updates,
    /// Keys and secrets from the gateway, which keeps them.
    lent: Mutex<Lent>,
    held: Mutex<Held>,
    reports: broadcast::Sender<Report>,
    terminals: Terminals,
    /// What each gateway's apps have on screen.
    watched: Mutex<Vec<Weak<Mutex<HashSet<ThreadId>>>>>,
    /// Links to gateways, for asking them things.
    gateways: Mutex<Vec<mpsc::WeakSender<Report>>>,
    asked: Mutex<Asked>,
    untold: tokio::sync::Mutex<()>,
    /// Which agents are used here may have changed.
    agents: Notify,
}

/// Questions the gateway hasn't answered yet.
#[derive(Default)]
struct Asked {
    last: u64,
    waiting: HashMap<u64, oneshot::Sender<Answer>>,
}

struct Held {
    state: State,
    info: WorkerInfo,
    checkouts: BTreeMap<ProjectId, PathBuf>,
    places: Vec<Place>,
    /// Agents that were used here once, or turned off. Any other is used if there's a
    /// sign-in for it.
    chosen: BTreeMap<Harness, bool>,
    /// What's wrong here besides the agents.
    trouble: Vec<String>,
}

pub type Answer = Result<Value, String>;

type Secrets = (BTreeMap<String, String>, Option<String>);

fn secrets_for(serving: &Serving, lent: &Lent) -> Result<Secrets, String> {
    let (name, settings) = (&serving.name, serving.settings());
    let mut secrets = BTreeMap::new();
    for (to, secret) in server_secrets(&serving.server) {
        let kept = match serving.source {
            Source::Project(id) => secret_name(id, &secret),
            Source::Connector(id) => connector_secret(id, &secret),
        };
        let value = lent.0.get(&kept).cloned();
        let missing = || format!("{secret} isn't set. Set it in {settings}");
        secrets.insert(to, value.ok_or_else(missing)?);
    }
    let token = match serving.source {
        Source::Connector(id) if serving.signs_in() => {
            let token = lent.0.get(&connector_sign_in(id)).cloned();
            Some(token.ok_or_else(|| format!("sign in to {name} in Settings, under Connectors"))?)
        }
        _ => None,
    };
    Ok((secrets, token))
}

pub fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Desk {
    pub fn new(
        own: DeviceId,
        home: Home,
        worker: Worker,
        launcher: Arc<dyn Launcher>,
    ) -> Result<Self, WorkerError> {
        for folder in [home.worktrees(), home.repositories(), home.accounts()] {
            std::fs::create_dir_all(folder)?;
        }
        let usual = |harness| Place {
            harness,
            folder: None,
            account: None,
            models: vec![],
        };
        let mut places: Vec<Place> = worker.setting("places")?;
        if places.is_empty() {
            places = vec![usual(Harness::ClaudeCode), usual(Harness::Codex)];
        }
        let info = WorkerInfo {
            release: env!("CARGO_PKG_VERSION").to_owned(),
            system: std::env::consts::OS.to_owned(),
            tags: tags::automatic(),
            reports_to: meh_telemetry::own_place(),
            ..WorkerInfo::default()
        };
        let (state, checkouts) = (State::default(), worker.setting("checkouts")?);
        let held = Mutex::new(Held {
            state,
            info,
            checkouts,
            places,
            chosen: worker.setting("agents")?,
            trouble: vec![],
        });
        let (reports, _) = broadcast::channel(1024);
        let watched = Mutex::default();
        let tell = reports.clone();
        let terminals = Terminals::new(move |terminal, at, bytes| {
            let (terminal, bytes) = (terminal.to_owned(), Bytes(bytes.to_vec()));
            let _ = tell.send(Report::Terminal {
                terminal,
                chunk: TerminalChunk { at, bytes },
            });
        });
        let inner = Inner {
            own,
            home,
            proxy: Proxy::default(),
            connectors: Connectors::new(worker.clone()),
            worker,
            launcher,
            updates: Updates::default(),
            lent: Mutex::default(),
            held,
            reports,
            terminals,
            watched,
            gateways: Mutex::default(),
            asked: Mutex::default(),
            untold: tokio::sync::Mutex::default(),
            agents: Notify::new(),
        };
        let desk = Self(Arc::new(inner));
        desk.show_branches();
        Ok(desk)
    }

    pub fn own(&self) -> DeviceId {
        self.0.own
    }

    pub fn home(&self) -> &Home {
        &self.0.home
    }

    pub fn worker(&self) -> &Worker {
        &self.0.worker
    }

    pub fn updates(&self) -> &Updates {
        &self.0.updates
    }

    pub fn launcher(&self) -> &dyn Launcher {
        &*self.0.launcher
    }

    pub fn state(&self) -> State {
        self.0.held.lock().unwrap().state.clone()
    }

    pub fn report(&self, report: Report) {
        // Nobody listening means no gateway is connected. They catch up later.
        let _ = self.0.reports.send(report);
    }

    /// Whether any app has this thread open (R5).
    pub fn is_open(&self, thread: ThreadId) -> bool {
        let all = self.0.watched.lock().unwrap();
        all.iter()
            .filter_map(Weak::upgrade)
            .any(|set| set.lock().unwrap().contains(&thread))
    }

    /// Whether a gateway is connected right now.
    pub fn is_linked(&self) -> bool {
        self.0
            .watched
            .lock()
            .unwrap()
            .iter()
            .any(|session| session.strong_count() > 0)
    }

    /// A gateway this computer is linked to right now.
    pub fn gateway(&self) -> Option<mpsc::Sender<Report>> {
        let gateways = self.0.gateways.lock().unwrap();
        gateways
            .iter()
            .filter_map(mpsc::WeakSender::upgrade)
            .find(|gateway| !gateway.is_closed())
    }

    /// Number a question, and say where its answer goes.
    pub fn expect(&self, reply: oneshot::Sender<Answer>) -> u64 {
        let mut asked = self.0.asked.lock().unwrap();
        asked.last += 1;
        let ask = asked.last;
        asked.waiting.insert(ask, reply);
        ask
    }

    /// Pass on an answer, or give up on it.
    pub fn answered(&self, ask: u64, result: Option<Answer>) {
        let reply = self.0.asked.lock().unwrap().waiting.remove(&ask);
        if let (Some(reply), Some(result)) = (reply, result) {
            let _ = reply.send(result);
        }
    }

    pub async fn untold(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.untold.lock().await
    }

    fn hello(&self) -> Result<Report, String> {
        let info = self.0.held.lock().unwrap().info.clone();
        Ok(Report::Hello {
            info,
            threads: self.0.worker.all().map_err(say)?,
        })
    }

    /// Serve one gateway's link. Reports come out of the receiver, starting with
    /// everything as it is now.
    pub fn open(&self) -> (Session, mpsc::Receiver<Report>) {
        let (out, received) = mpsc::channel(256);
        let watched = Arc::<Mutex<HashSet<ThreadId>>>::default();
        {
            let mut all = self.0.watched.lock().unwrap();
            all.retain(|watched| watched.strong_count() > 0);
            all.push(Arc::downgrade(&watched));
            let mut gateways = self.0.gateways.lock().unwrap();
            gateways.retain(|gateway| gateway.upgrade().is_some());
            gateways.push(out.downgrade());
        }
        let session = Session {
            desk: self.clone(),
            out: out.clone(),
            watched: watched.clone(),
        };
        let (desk, updates, extra) = (
            self.clone(),
            self.0.worker.updates(),
            self.0.reports.subscribe(),
        );
        tokio::spawn(async move {
            if let Err(error) = desk.forward(&out, &watched, updates, extra).await {
                tracing::error!("exception.message" = %error, "stopped reporting to a gateway");
            }
        });
        (session, received)
    }

    async fn forward(
        &self,
        out: &mpsc::Sender<Report>,
        watched: &Mutex<HashSet<ThreadId>>,
        mut updates: broadcast::Receiver<Update>,
        mut extra: broadcast::Receiver<Report>,
    ) -> Result<(), String> {
        let mut say_hello = true;
        loop {
            if std::mem::take(&mut say_hello) && out.send(self.hello()?).await.is_err() {
                return Ok(());
            }
            let reports = tokio::select! {
                update = updates.recv() => match update {
                    Ok(update) => self.describe(update, watched),
                    // Some were missed. Saying hello again makes the gateway catch
                    // up on everything.
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                report = extra.recv() => match report {
                    Ok(report) => vec![report],
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                () = out.closed() => return Ok(()),
            };
            for report in reports {
                if out.send(report).await.is_err() {
                    return Ok(());
                }
            }
        }
    }

    fn describe(&self, update: Update, watched: &Mutex<HashSet<ThreadId>>) -> Vec<Report> {
        let watching = |thread| watched.lock().unwrap().contains(&thread);
        match update {
            Update::Event {
                thread,
                project,
                event,
                summary,
            } => {
                let alert = alert(&event.kind, &summary);
                let mut reports = vec![Report::Thread {
                    thread,
                    project,
                    summary,
                }];
                reports.extend(alert.map(|(why, text)| Report::Alert { thread, why, text }));
                if watching(thread) {
                    reports.push(Report::Event { thread, event });
                }
                reports
            }
            Update::Live { thread, live } if watching(thread) => {
                vec![Report::Live { thread, live }]
            }
            Update::Live { .. } => vec![],
            Update::Quota { profile, readings } => {
                log_error(
                    "couldn't save a usage reading",
                    self.remember(profile, &readings),
                );
                vec![Report::Quota { profile, readings }]
            }
            Update::Gone { thread } => vec![Report::ThreadGone { thread }],
        }
    }

    // Projects.

    /// Where a project is on this computer, cloning it if it isn't (NT7).
    async fn checkout(&self, project: ProjectId) -> Result<PathBuf, String> {
        let (known, name, remote) = {
            let held = self.0.held.lock().unwrap();
            let project_ = held.state.projects.get(&project).ok_or("no such project")?;
            let known = held.checkouts.get(&project).cloned();
            (known, project_.name.clone(), project_.remote.clone())
        };
        if let Some(path) = known {
            if path.is_dir() {
                return Ok(path);
            }
            return Err(format!("{name} isn't at {} anymore", path.display()));
        }
        let remote = remote.ok_or_else(|| format!("{name} isn't on this computer"))?;
        let path = self.0.home.repositories().join(worktree::slug(&name));
        let to = path.clone();
        blocking(move || worktree::clone(&remote, &to))
            .await?
            .map_err(|e| {
                format!("couldn't clone {name} here: {e}. Does this computer have access to it?")
            })?;
        self.set_checkout(project, path.clone())?;
        Ok(path)
    }

    fn set_checkout(&self, project: ProjectId, path: PathBuf) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        held.checkouts.insert(project, path);
        self.0
            .worker
            .set_setting("checkouts", &held.checkouts)
            .map_err(say)?;
        self.match_up(&mut held);
        Ok(())
    }

    /// WR9 and WR10. The gateway checks too, but it's this computer that's reserved.
    fn may_run(&self, profile: ProfileId) -> Result<(), String> {
        let held = self.0.held.lock().unwrap();
        let profile = held.state.profiles.get(&profile).ok_or("no such profile")?;
        let own = held
            .state
            .devices
            .get(&self.0.own)
            .ok_or("this computer was removed")?;
        place::may_run(own, &held.info.tags, profile)
    }

    /// `from` is where to branch from if the parent is on another computer.
    pub async fn start(
        &self,
        start: StartThread,
        from: Option<Commits>,
        device: Option<DeviceId>,
    ) -> Answer {
        let state = self.state();
        let project = state
            .projects
            .get(&start.project)
            .ok_or("no such project")?;
        if !project.allowed.is_empty() && !project.allowed.contains(&start.profile) {
            return Err(format!("that profile isn't allowed in {}", project.name));
        }
        self.may_run(start.profile)?;
        if let Some(harness) = self.0.launcher.harness(start.profile)
            && self.0.launcher.agents().is_some()
        {
            // Its first turn waits for it, if it was turned off here.
            self.use_agent(harness, true);
        }
        let repo = self.checkout(start.project).await?;
        let at = repo.clone();
        // From what the parent has committed so far (H2).
        let from = match (start.parent.map(|parent| self.0.worker.local(parent)), from) {
            (Some(Ok(parent)), _) => parent.worktree.branch,
            (Some(Err(_)), Some(commits)) => {
                let commit = commits.commit.clone();
                blocking(move || worktree::receive(&at, &commits, None))
                    .await?
                    .map_err(say)?;
                commit
            }
            (Some(Err(error)), None) => return Err(say(error)),
            (None, _) => blocking(move || worktree::start_point(&at))
                .await?
                .map_err(say)?,
        };
        let root = self.0.home.worktrees().join(worktree::slug(&project.name));
        std::fs::create_dir_all(&root).map_err(say)?;
        let new = NewThread {
            id: start.id,
            title: start.title,
            project: start.project,
            profile: start.profile,
            choice: start.choice,
            repo,
            root,
            from,
            parent: start.parent,
            content: start.content,
            device,
            setup: project.setup.clone(),
        };
        let thread = self.0.worker.create(new).await.map_err(say)?;
        self.show_branches();
        Ok(json!(thread))
    }

    pub fn show_branches(&self) {
        let worker = &self.0.worker;
        let Some(all) = log_error("couldn't list threads", worker.all()) else {
            return;
        };
        let branch = |thread: ThreadId| {
            let branch = worker.local(thread).ok()?.worktree.branch;
            (!branch.is_empty()).then_some((thread, branch))
        };
        let branches = all.into_keys().filter_map(branch).collect();
        self.set_info(|info| info.branches = branches);
    }

    // Accounts.

    /// Ask every agent who's signed in. Slow, because it starts them.
    pub async fn look_for_accounts(&self) -> Vec<FoundAccount> {
        let mut places = {
            let held = self.0.held.lock().unwrap();
            let here = self.0.launcher.agents().map(|agents| agents.installed);
            let asks = |place: &&Place| {
                here.as_ref()
                    .is_none_or(|here| here.contains(&place.harness))
                    && held.chosen.get(&place.harness) != Some(&false)
            };
            held.places.iter().filter(asks).cloned().collect::<Vec<_>>()
        };
        for place in &mut places {
            let sign_in = SignIn {
                home: place.folder.clone(),
                ..Default::default()
            };
            match self.0.launcher.inspect(place.harness, &sign_in).await {
                Ok((account, models)) => (place.account, place.models) = (account, models),
                // Keep what was known: failing to ask isn't being signed out.
                Err(error) => tracing::warn!(
                    "exception.message" = %error,
                    "gen_ai.agent.name" = place.harness.name(),
                    "couldn't ask an agent who's signed in"
                ),
            }
        }
        let mut held = self.0.held.lock().unwrap();
        for place in &places {
            // Asking took a while, and a sign-in may have added a folder meanwhile.
            let same =
                |held: &&mut Place| held.harness == place.harness && held.folder == place.folder;
            if let Some(held) = held.places.iter_mut().find(same) {
                held.clone_from(place);
            }
        }
        log_error(
            "couldn't save accounts",
            self.0.worker.set_setting("places", &held.places),
        );
        self.match_up(&mut held);
        let found = places.into_iter().filter_map(|place| {
            // An API key already in the agent's own settings has no name to match a
            // profile by. Adding it as a profile means typing it once.
            let account = place.account?;
            if matches!(account, Account::ApiKey { .. }) {
                return None;
            }
            Some(FoundAccount {
                harness: place.harness,
                account,
                models: place.models,
            })
        });
        found.collect()
    }

    /// The agents to have here: what you said, or else whichever has a sign-in.
    pub fn used_agents(&self) -> BTreeSet<Harness> {
        self.used(&self.0.held.lock().unwrap())
    }

    fn used(&self, held: &Held) -> BTreeSet<Harness> {
        let signed_in = |of: Harness| {
            let place = |place: &Place| place.harness == of && place.account.is_some();
            // What the gateway lends works here without anybody signing in.
            let lent = |profile: &Profile| {
                profile.harness == of
                    && key_of(profile).is_some()
                    && self.sign_in(&held.places, profile).is_some()
            };
            held.places.iter().any(place)
                || held.state.profiles.values().any(lent)
                || install::seems_signed_in(of)
        };
        let used = |of: &Harness| {
            held.chosen
                .get(of)
                .copied()
                .unwrap_or_else(|| signed_in(*of))
        };
        Harness::ALL.into_iter().filter(used).collect()
    }

    /// From now on, have this agent here or don't.
    pub fn use_agent(&self, harness: Harness, on: bool) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.insert(harness, on) != Some(on) {
            let saved = self.0.worker.set_setting("agents", &held.chosen);
            log_error("couldn't save which agents are used", saved);
        }
        self.match_up(&mut held);
        self.0.agents.notify_one();
    }

    /// Being signed out for a while is no reason to remove it, so using it once counts.
    pub fn used_agent(&self, harness: Harness) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.contains_key(&harness) {
            return;
        }
        held.chosen.insert(harness, true);
        let saved = self.0.worker.set_setting("agents", &held.chosen);
        log_error("couldn't save which agents are used", saved);
    }

    /// Returns once it's installed, which can take a minute the first time.
    async fn need_agent(&self, harness: Harness) -> Result<(), String> {
        self.use_agent(harness, true);
        self.0.launcher.install(harness).await
    }

    pub async fn agents_changed(&self) {
        self.0.agents.notified().await;
    }

    /// Whether a thread's agent is in the middle of something here.
    pub fn is_working(&self, harness: Harness) -> bool {
        let all = self.0.worker.all().unwrap_or_default();
        all.values().any(|(_, summary)| {
            summary.running && self.0.launcher.harness(summary.profile) == Some(harness)
        })
    }

    /// Say again which agents are here, and what's wrong.
    pub fn show_agents(&self) {
        self.match_up(&mut self.0.held.lock().unwrap());
    }

    pub fn info(&self) -> WorkerInfo {
        self.0.held.lock().unwrap().info.clone()
    }

    pub fn set_trouble(&self, trouble: Vec<String>) {
        let mut held = self.0.held.lock().unwrap();
        held.trouble = trouble;
        self.match_up(&mut held);
    }

    /// How a profile signs in here, or `None` if it isn't signed in (PF2, PF3).
    fn sign_in(&self, places: &[Place], profile: &Profile) -> Option<SignIn> {
        if let Some(name) = key_of(profile) {
            let lent = self.0.lent.lock().unwrap().0.get(&name)?.clone();
            let (api_key, plan) = if is_chatgpt(&name) {
                (None, Some(self.0.launcher.plan(&name)))
            } else {
                (Some(lent), None)
            };
            // Its own folder, or the agent would prefer a subscription it finds.
            return Some(SignIn {
                home: Some(self.0.home.accounts().join(name)),
                api_key,
                plan,
            });
        }
        let place = places.iter().find(|place| {
            place.harness == profile.harness
                && place
                    .account
                    .as_ref()
                    .is_some_and(|found| found.is(&profile.account))
        })?;
        Some(SignIn {
            home: place.folder.clone(),
            ..Default::default()
        })
    }

    /// Work out which shared projects and profiles this computer has, and say so.
    fn match_up(&self, held: &mut Held) {
        let mut profiles = BTreeSet::new();
        for (id, profile) in &held.state.profiles {
            if let Some(sign_in) = self.sign_in(&held.places, profile) {
                if let Some(folder) = &sign_in.home
                    && let Err(error) = std::fs::create_dir_all(folder)
                {
                    tracing::error!("exception.message" = %error, "couldn't make a profile's folder");
                    continue;
                }
                self.0.launcher.set_profile(*id, profile.harness, sign_in);
                profiles.insert(*id);
            }
        }
        let here = |id: &&ProjectId| held.checkouts.get(id).is_some_and(|path| path.is_dir());
        let projects: BTreeSet<_> = held.state.projects.keys().filter(here).copied().collect();
        let unknown = projects
            .iter()
            .filter(|id| held.state.projects[id].remote.is_none());
        let remotes = unknown
            .filter_map(|id| Some((*id, worktree::remote(&held.checkouts[id])?)))
            .collect();
        let mut info = WorkerInfo {
            projects,
            remotes,
            profiles,
            ..held.info.clone()
        };
        if let Some(agents) = self.0.launcher.agents() {
            let used = self.used(held);
            let names = |some: &BTreeSet<Harness>| {
                some.intersection(&used)
                    .map(|of| of.name().to_owned())
                    .collect()
            };
            info.agents = names(&agents.installed);
            // One that failed is still on its way.
            let coming = used.difference(&agents.installed).copied().collect();
            info.installing = Some(names(&coming));
            let failed = agents.failed.iter().filter(|(of, _)| used.contains(of));
            info.problems = failed
                .map(|(of, error)| {
                    format!(
                        "{} isn't installed yet: {error}. It keeps trying",
                        of.name()
                    )
                })
                .chain(held.trouble.iter().cloned())
                .collect();
        }
        if info != held.info {
            held.info = info.clone();
            self.report(Report::Info { info });
        }
    }

    fn set_lent(&self, lent: Lent) {
        *self.0.lent.lock().unwrap() = lent;
        self.match_up(&mut self.0.held.lock().unwrap());
        self.0.agents.notify_one();
    }

    /// Change what this computer says about itself.
    pub fn set_info(&self, change: impl FnOnce(&mut WorkerInfo)) {
        let mut held = self.0.held.lock().unwrap();
        let mut info = held.info.clone();
        change(&mut info);
        if info != held.info {
            held.info = info.clone();
            self.report(Report::Info { info });
        }
    }

    fn set_state(&self, state: State) {
        let mut held = self.0.held.lock().unwrap();
        if let Some(own) = state.devices.get(&self.0.own) {
            self.0.worker.set_name(own.name.clone());
        }
        state.apply_to_reports();
        if state.diagnostics != held.state.diagnostics {
            let saved = reporting::save(&self.0.home, &state.diagnostics);
            log_error("couldn't save the diagnostics setting", saved);
        }
        held.state = state;
        self.match_up(&mut held);
        self.0.agents.notify_one();
        // A project added on another computer may already be checked out here.
        let missing: Vec<_> = held
            .state
            .projects
            .iter()
            .filter(|(id, _)| !held.checkouts.contains_key(id))
            .filter_map(|(id, project)| Some((*id, project.remote.clone()?)))
            .collect();
        drop(held);
        self.0.connectors.keep_only(&self.all_servers());
        self.tell_connectors();
        if missing.is_empty() {
            return;
        }
        let desk = self.clone();
        tokio::task::spawn_blocking(move || {
            for found in find_repositories(&home_folder()) {
                let its = |remote: &str| {
                    found
                        .remote
                        .as_ref()
                        .is_some_and(|r| shared::same_remote(r, remote))
                };
                for (project, _) in missing.iter().filter(|(_, remote)| its(remote)) {
                    if let Err(error) = desk.set_checkout(*project, PathBuf::from(&found.path)) {
                        tracing::error!("exception.message" = %error, "couldn't save where a project is");
                    }
                }
            }
        });
    }

    // Orders.

    async fn thread(
        &self,
        thread: ThreadId,
        command: ThreadCommand,
        device: Option<DeviceId>,
    ) -> Answer {
        let worker = &self.0.worker;
        let done = match command {
            ThreadCommand::Send { content } => worker.send(thread, content, device).await,
            ThreadCommand::Edit { message, content } => worker.edit(thread, message, content).await,
            ThreadCommand::Remove { message } => worker.remove(thread, message).await,
            ThreadCommand::CancelWait { wait } => worker.cancel_wait(thread, wait).await,
            ThreadCommand::Interrupt => worker.interrupt(thread).await,
            ThreadCommand::Answer { question, answer } => {
                worker
                    .answer(thread, question, answer, device.unwrap_or(self.0.own))
                    .await
            }
            ThreadCommand::Choose { choice } => worker.choose(thread, choice).await,
            ThreadCommand::Rename { title } => worker.rename(thread, title).await,
            ThreadCommand::DontResume => worker.dont_resume(thread).await,
            ThreadCommand::Pin { pinned } => worker.pin(thread, pinned).await,
            ThreadCommand::Archive => self.archive(thread, Archived::ByHand).await,
            ThreadCommand::Restore => worker.restore(thread).await,
            ThreadCommand::Keep => self.keep(thread),
            ThreadCommand::Delete => match worker.delete(thread).await {
                // Already gone is what was asked for.
                Err(_) if worker.summary(thread).is_err() => {
                    self.report(Report::ThreadGone { thread });
                    Ok(())
                }
                result => result,
            },
            ThreadCommand::Panels => return Ok(json!(panels::tabs(self, thread).await)),
            ThreadCommand::Panel { panel, action } => {
                return panels::act(self, thread, device, &panel, action)
                    .await
                    .map(|shown| json!(shown));
            }
            ThreadCommand::App {
                seq,
                index,
                method,
                params,
            } => {
                return self
                    .0
                    .proxy
                    .app(self, thread, (seq, index), &method, params, device)
                    .await;
            }
            ThreadCommand::Fetch { fetch } => {
                return preview::fetch(fetch).await.map(|fetched| json!(fetched));
            }
        };
        done.map(|()| Value::Null).map_err(say)
    }

    /// Subthreads go along with their parent (R4).
    pub async fn archive(&self, thread: ThreadId, why: Archived) -> Result<(), WorkerError> {
        self.0.worker.archive(thread, why).await?;
        self.0.proxy.forget(thread);
        for child in self.family(thread)? {
            if self.0.worker.summary(child)?.archived.is_none() {
                self.0.worker.archive(child, Archived::WithParent).await?;
                self.0.proxy.forget(child);
            }
        }
        Ok(())
    }

    /// Everything under a thread, however deep.
    pub fn family(&self, thread: ThreadId) -> Result<Vec<ThreadId>, WorkerError> {
        let all = self.0.worker.all()?;
        let mut found = vec![thread];
        let mut next = 0;
        while let Some(&parent) = found.get(next) {
            next += 1;
            let its = all
                .iter()
                .filter(|(_, (_, summary))| summary.parent == Some(parent));
            found.extend(its.map(|(id, _)| *id));
        }
        found.remove(0);
        Ok(found)
    }

    async fn own_command(&self, command: WorkerCommand) -> Answer {
        match command {
            WorkerCommand::FindRepositories => {
                let found = blocking(|| find_repositories(&home_folder())).await?;
                Ok(json!(found))
            }
            WorkerCommand::Checkout { project, path } => {
                let path = match path.strip_prefix("~/") {
                    Some(rest) => home_folder().join(rest),
                    None => PathBuf::from(path),
                };
                let at = path.clone();
                let top = blocking(move || worktree::top(&at)).await?;
                self.set_checkout(
                    project,
                    top.map_err(|_| format!("{} isn't a git repository", path.display()))?,
                )?;
                Ok(Value::Null)
            }
            WorkerCommand::FindAccounts => Ok(json!(self.look_for_accounts().await)),
            WorkerCommand::FindServers => {
                let found = self
                    .found_servers()
                    .await?
                    .into_iter()
                    .map(|found| found.is);
                Ok(found.map(|is| json!(is)).collect())
            }
            WorkerCommand::UseAgent { harness, on } => {
                self.use_agent(harness, on);
                if on {
                    // Now, and not after whatever else is being installed.
                    let desk = self.clone();
                    tokio::spawn(async move { desk.0.launcher.install(harness).await });
                }
                Ok(Value::Null)
            }
            WorkerCommand::Models { profile } => self.models(profile).await,
            WorkerCommand::SetKey { harness, key } => self.try_key(harness, key.trim()).await,
            WorkerCommand::SignIn { harness } => Ok(json!(self.begin_sign_in(harness).await?)),
            WorkerCommand::SignInToGitHub => {
                let id = "sign-in-github".to_owned();
                let command = "gh auth login --hostname github.com --git-protocol https --web";
                let command: Vec<_> = command.split(' ').map(str::to_owned).collect();
                let folder = home_folder();
                // It would ask things in the terminal, which nobody may be looking at. The
                // browser is on another computer.
                let quietly = ["GH_PROMPT_DISABLED", "GH_NO_UPDATE_NOTIFIER"];
                let quietly = quietly.map(|name| (name.to_owned(), "1".to_owned()));
                let start = Start {
                    command: &command,
                    folder: &folder,
                    environment: &quietly.into_iter().collect(),
                };
                self.terminals().start(&id, &start)?;
                Ok(json!(id))
            }
            WorkerCommand::WhoOnGitHub => Ok(json!(github::who().await.map_err(say)?)),
            WorkerCommand::Usage { since_ms } => {
                let report = self.usage(since_ms).map_err(say)?;
                Ok(json!(report))
            }
            WorkerCommand::CouldHost => Ok(json!(moving::could_host(self.home(), self.0.own)?)),
            WorkerCommand::Update => {
                self.0.updates.now()?;
                Ok(Value::Null)
            }
            WorkerCommand::DebugReport => Ok(json!(doctor::report(self.home()).await)),
            WorkerCommand::Terminal { terminal, action } => self.terminal(&terminal, action),
        }
    }

    async fn try_key(&self, harness: Harness, key: &str) -> Answer {
        let Account::ApiKey { ends, .. } = Account::key(key) else {
            unreachable!()
        };
        if ends.len() < 4 {
            return Err("that isn't an API key".to_owned());
        }
        self.0.launcher.check_key(harness, key).await?;
        self.need_agent(harness).await?;
        let home = self.0.home.accounts().join(key_name(harness, &ends));
        std::fs::create_dir_all(&home).map_err(say)?;
        let sign_in = SignIn {
            home: Some(home),
            api_key: Some(key.to_owned()),
            plan: None,
        };
        let (_, models) = self.0.launcher.inspect(harness, &sign_in).await?;
        Ok(json!(FoundAccount {
            harness,
            account: Account::key(key),
            models
        }))
    }

    /// Codex's own list, which is all it can tell about a plan without using it.
    async fn try_chatgpt(&self, account: Account, lent: Lent) -> Answer {
        let Account::ChatGpt { id, .. } = &account else {
            return Err("that isn't a ChatGPT plan".to_owned());
        };
        let name = chatgpt_name(id);
        // The next time the gateway lends, this goes unless a profile uses it by then.
        self.0.lent.lock().unwrap().0.extend(lent.0);
        let home = self.0.home.accounts().join(&name);
        std::fs::create_dir_all(&home).map_err(say)?;
        let sign_in = SignIn {
            home: Some(home),
            plan: Some(self.0.launcher.plan(&name)),
            api_key: None,
        };
        let harness = Harness::Codex;
        self.need_agent(harness).await?;
        let (_, models) = self.0.launcher.inspect(harness, &sign_in).await?;
        Ok(json!(FoundAccount {
            harness,
            account,
            models
        }))
    }

    pub fn chatgpt_token(&self, name: &str) -> Option<String> {
        // Only these. An API key or a server's secret has no reason to be asked for.
        let lent = self.0.lent.lock().unwrap();
        is_chatgpt(name).then(|| lent.0.get(name).cloned())?
    }

    /// Run the agent's own sign-in, which is the only thing that ever sees it (M4).
    async fn begin_sign_in(&self, harness: Harness) -> Result<String, String> {
        let agents = self.0.launcher.agents();
        let is_new = agents.is_some_and(|agents| !agents.installed.contains(&harness));
        self.need_agent(harness).await?;
        if is_new {
            // It may be signed in already, which nobody could ask it until now.
            self.look_for_accounts().await;
        }
        let id = format!("sign-in-{}", now_ms());
        self.run_sign_in(harness, &id)?;
        Ok(id)
    }

    fn run_sign_in(&self, harness: Harness, id: &str) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        let usual = |place: &&Place| place.harness == harness && place.folder.is_none();
        let signed_out = held
            .places
            .iter()
            .find(usual)
            .is_some_and(|place| place.account.is_none());
        let folder = if signed_out {
            None
        } else {
            // Its own folder, so the account already here stays signed in (PF4).
            let name = format!(
                "{}-{}",
                key_name(harness, "").trim_end_matches("-key-"),
                now_ms()
            );
            let folder = self.0.home.accounts().join(name);
            std::fs::create_dir_all(&folder).map_err(say)?;
            let (account, models) = (None, vec![]);
            held.places.push(Place {
                harness,
                folder: Some(folder.clone()),
                account,
                models,
            });
            self.0
                .worker
                .set_setting("places", &held.places)
                .map_err(say)?;
            Some(folder)
        };
        drop(held);
        let (command, environment) = self.0.launcher.sign_in(harness, folder.as_deref())?;
        let at = home_folder();
        let start = Start {
            command: &command,
            folder: &at,
            environment: &environment,
        };
        self.terminals().start(id, &start)
    }

    pub fn proxy(&self) -> &Proxy {
        &self.0.proxy
    }

    pub fn connectors(&self) -> &Connectors {
        &self.0.connectors
    }

    fn servers(&self, thread: ThreadId) -> Vec<Serving> {
        let Ok(project) = self.0.worker.project(thread) else {
            return vec![];
        };
        connectors::serving(&self.state(), project)
    }

    fn all_servers(&self) -> Vec<Serving> {
        let held = self.0.held.lock().unwrap();
        let connectors = held.state.connectors.iter();
        let connectors = connectors.map(|(id, connector)| Serving::connector(*id, connector));
        let here = held.info.projects.iter();
        let servers = here.flat_map(|project| connectors::serving(&held.state, *project));
        let own = servers.filter(|serving| matches!(serving.source, Source::Project(_)));
        connectors.chain(own).collect()
    }

    pub fn tell_connectors(&self) {
        let used = self.0.connectors.used(&self.all_servers());
        self.set_info(|info| info.connectors = used);
    }

    async fn found_servers(&self) -> Result<Vec<Found>, String> {
        let places = {
            let held = self.0.held.lock().unwrap();
            let folders = held.places.iter().filter_map(|place| place.folder.clone());
            Places::of_the_agents(&home_folder(), folders.collect(), &held.checkouts)
        };
        blocking(move || places.look()).await
    }

    async fn secrets_of_found(&self, id: &str) -> Answer {
        let mut all = self.found_servers().await?.into_iter();
        let found = all.find(|found| found.is.id == id);
        Ok(json!(
            found.ok_or("it isn't set up there any more")?.secrets
        ))
    }

    async fn look_at_connector(&self, id: ConnectorId, lent: Lent) -> Answer {
        let found = self.state().connectors.get(&id).cloned();
        let connector = found.ok_or("that connector was removed")?;
        let serving = Serving::connector(id, &connector);
        let (secrets, token) = secrets_for(&serving, &lent)?;
        let setup = proxy::Setup {
            serving,
            secrets,
            token,
            folder: home_folder(),
            port: None,
        };
        let used = self.0.proxy.look(self, &setup).await?;
        self.tell_connectors();
        Ok(json!(used))
    }

    pub fn mcp_servers(&self, thread: ThreadId) -> Vec<String> {
        self.servers(thread)
            .into_iter()
            .map(|serving| serving.name)
            .collect()
    }

    pub fn mcp_server(&self, thread: ThreadId, name: &str) -> Result<proxy::Setup, String> {
        let mut servers = self.servers(thread).into_iter();
        let found = servers.find(|serving| serving.name == name);
        let serving = found.ok_or_else(|| format!("this project has no server called {name}"))?;
        let (secrets, token) = secrets_for(&serving, &self.0.lent.lock().unwrap())?;
        let local = self.0.worker.local(thread).map_err(say)?;
        Ok(proxy::Setup {
            serving,
            secrets,
            token,
            folder: local.worktree.path,
            port: local.port,
        })
    }

    pub fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        self.0.launcher.environment(thread, port)
    }

    pub fn terminals(&self) -> &Terminals {
        &self.0.terminals
    }

    fn terminal(&self, id: &str, action: TerminalAction) -> Answer {
        match action {
            TerminalAction::Read => {
                let (bytes, end) = self
                    .terminals()
                    .replay(id)
                    .ok_or("that terminal has closed")?;
                let at = end - bytes.len() as u64;
                return Ok(json!(TerminalChunk {
                    at,
                    bytes: Bytes(bytes)
                }));
            }
            TerminalAction::Type { bytes } => self.terminals().write(id, bytes.0)?,
            TerminalAction::Resize { rows, columns } => self.terminals().resize(id, rows, columns),
            TerminalAction::Close => self.terminals().close(id),
        }
        Ok(Value::Null)
    }

    fn usage(&self, since_ms: u64) -> Result<UsageReport, WorkerError> {
        let mut report = UsageReport::default();
        for (thread, (project, summary)) in self.0.worker.all()? {
            if summary.last_active_ms < since_ms {
                continue;
            }
            for (at_ms, usage) in self.0.worker.turns(thread)? {
                if at_ms >= since_ms {
                    let profile = summary.profile;
                    report.turns.push(UsedTurn {
                        at_ms,
                        thread,
                        project,
                        profile,
                        usage,
                    });
                }
            }
        }
        for profile in self.state().profiles.into_keys() {
            let mut readings: Vec<Reading> = self.0.worker.setting(&readings_name(profile))?;
            readings.retain(|reading| reading.as_of_ms >= since_ms);
            report.readings.insert(profile, readings);
        }
        Ok(report)
    }

    /// Keep a reading now and then, to draw how a limit was used up (US3).
    fn remember(&self, profile: ProfileId, new: &[Reading]) -> Result<(), WorkerError> {
        const APART_MS: u64 = 15 * 60 * 1000;
        const KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;
        let name = readings_name(profile);
        let mut held: Vec<Reading> = self.0.worker.setting(&name)?;
        let before = held.len();
        for reading in new {
            let same = |r: &&Reading| r.limit == reading.limit && r.window == reading.window;
            let last = held.iter().rev().find(same).map_or(0, |r| r.as_of_ms);
            if reading.as_of_ms >= last + APART_MS {
                held.push(reading.clone());
            }
        }
        if held.len() > before {
            held.retain(|reading| reading.as_of_ms + KEPT_MS > now_ms());
            self.0.worker.set_setting(&name, &held)?;
        }
        Ok(())
    }

    /// What an agent calls one of its models, or the ID until it has said.
    pub fn model_name(&self, harness: Harness, id: &str) -> String {
        let held = self.0.held.lock().unwrap();
        let mut its = held.places.iter().filter(|place| place.harness == harness);
        its.find_map(|place| place.models.iter().find(|model| model.id == id))
            .map_or_else(|| id.to_owned(), |model| model.name.clone())
    }

    async fn models(&self, id: ProfileId) -> Answer {
        let (profile, sign_in) = {
            let held = self.0.held.lock().unwrap();
            let profile = held
                .state
                .profiles
                .get(&id)
                .ok_or("no such profile")?
                .clone();
            let sign_in = self.sign_in(&held.places, &profile);
            (
                profile,
                sign_in.ok_or("this profile isn't signed in on this computer")?,
            )
        };
        let (_, models) = self.0.launcher.inspect(profile.harness, &sign_in).await?;
        Ok(json!(models))
    }
}

fn readings_name(profile: ProfileId) -> String {
    format!("readings/{profile}")
}

pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let span = Span::current();
    let work = tokio::task::spawn_blocking(move || span.in_scope(work));
    work.await.map_err(say)
}

pub fn home_folder() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// Git repositories in the home folder, a few levels down, skipping hidden folders
/// and what's inside each repository.
pub fn find_repositories(under: &Path) -> Vec<FoundRepository> {
    const DEPTH: usize = 4;
    const MOST: usize = 500;
    let mut found = vec![];
    let mut folders = vec![(under.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        if depth > 0 && folder.join(".git").is_dir() {
            let name = folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let (path, remote) = (folder.display().to_string(), worktree::remote(&folder));
            found.push(FoundRepository {
                path,
                name,
                remote,
                touched_ms: touched(&folder),
            });
            if found.len() == MOST {
                break;
            }
            continue;
        }
        if depth == DEPTH {
            continue;
        }
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let skip = name.as_encoded_bytes().starts_with(b".") || name == "node_modules";
            // Not through links, which could go in circles.
            if !skip && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort_by(|a, b| {
        b.touched_ms
            .cmp(&a.touched_ms)
            .then_with(|| a.path.cmp(&b.path))
    });
    found
}

/// Git writes these files when you commit, switch branches, fetch or stage.
fn touched(repo: &Path) -> u64 {
    let changed = |name: &str| {
        std::fs::metadata(repo.join(".git").join(name))
            .ok()?
            .modified()
            .ok()
    };
    let last = ["index", "HEAD", "logs/HEAD", "FETCH_HEAD"]
        .iter()
        .filter_map(|name| changed(name))
        .max();
    let since = last.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or(0, |since| since.as_millis() as u64)
}

/// Whether an event is worth a notification (NY1, NY3).
fn alert(kind: &EventKind, summary: &Summary) -> Option<(Why, String)> {
    let title = &summary.title;
    match kind {
        EventKind::Asked { question, .. } => Some((Why::NeedsYou, question.clone())),
        // Its parent hears about these, so you don't have to.
        _ if summary.parent.is_some() => None,
        EventKind::TurnFinished {
            end: TurnEnd::Failed { error },
            ..
        } => Some((Why::Failed, format!("{title} stopped: {error}"))),
        EventKind::TurnFinished {
            end: TurnEnd::Finished,
            ..
        } if summary.question.is_none() => Some((Why::Finished, format!("{title} is done"))),
        _ => None,
    }
}

/// One gateway's link.
#[derive(Clone)]
pub struct Session {
    desk: Desk,
    out: mpsc::Sender<Report>,
    watched: Arc<Mutex<HashSet<ThreadId>>>,
}

impl Session {
    /// Carry out an order and report the answer. Orders are begun in the order they
    /// arrive, and slow ones don't hold up the rest.
    pub async fn take(&self, order: Order) {
        let id = order.id;
        let session = self.clone();
        let span = asked(&order);
        let mut work: Pin<Box<dyn Future<Output = Answer> + Send>> = Box::pin(
            async move {
                let answer = session.carry_out(order).await;
                if answer.is_err() {
                    meh_telemetry::failed(&Span::current(), "refused");
                }
                answer
            }
            .instrument(span),
        );
        // A thread's commands join its queue the first time they're polled, so doing
        // that here, before taking the next order, is what keeps two messages in
        // the order they were sent.
        let first = std::future::poll_fn(|context| Poll::Ready(work.as_mut().poll(context))).await;
        match first {
            Poll::Ready(result) => self.answer(id, result).await,
            Poll::Pending => {
                let session = self.clone();
                tokio::spawn(async move { session.answer(id, work.await).await });
            }
        }
    }

    /// Answer an order this version can't read.
    pub async fn refuse(&self, order: &Value) {
        if let Some(id) = order["id"].as_u64() {
            self.answer(
                id,
                Err("that computer's meh needs an update first".to_owned()),
            )
            .await;
        }
    }

    async fn answer(&self, order: u64, result: Answer) {
        // Closed means the link is gone, and the gateway has already given up on it.
        let _ = self.out.send(Report::Answer { order, result }).await;
    }

    async fn carry_out(&self, order: Order) -> Answer {
        let desk = &self.desk;
        match order.what {
            What::State { state } => {
                desk.set_state(*state);
                Ok(Value::Null)
            }
            What::Lend { lent } => {
                desk.set_lent(lent);
                Ok(Value::Null)
            }
            What::TryChatGpt { account, lent } => desk.try_chatgpt(account, lent).await,
            What::SecretsOfFound { found } => desk.secrets_of_found(&found).await,
            What::LookAtConnector { connector, lent } => {
                desk.look_at_connector(connector, lent).await
            }
            What::TakeOver {
                to,
                database,
                secrets,
            } => {
                moving::take_over(desk, &to, &database, &secrets)?;
                Ok(Value::Null)
            }
            // Heard before it gets here, by whatever keeps the link.
            What::Moved { .. } => Ok(Value::Null),
            What::Start { start, from } => pin!(desk.start(*start, from, order.device)).await,
            What::Thread { thread, command } => desk.thread(thread, command, order.device).await,
            What::Worker { command } => desk.own_command(command).await,
            What::Read {
                thread,
                after,
                limit,
            } => desk
                .worker()
                .after(thread, after, limit)
                .map(|events| json!(events))
                .map_err(say),
            What::Blob { thread, blob } => {
                let (mime, bytes) = desk
                    .worker()
                    .blob(thread, blob)
                    .map_err(say)?
                    .ok_or("that file is gone")?;
                Ok(json!(BlobReply {
                    mime,
                    bytes: Bytes(bytes)
                }))
            }
            What::Answered { ask, result } => {
                desk.answered(ask, Some(result));
                Ok(Value::Null)
            }
            What::Describe { thread, limit } => {
                tools::describe(desk, thread, limit).map(Value::from)
            }
            What::Commits { thread } => desk.commits(thread).await.map(|commits| json!(commits)),
            What::Finished { finished } => pin!(desk.child_finished(finished)).await,
            What::ArchiveWithParent { thread } => desk
                .archive(thread, Archived::WithParent)
                .await
                .map(|()| Value::Null)
                .map_err(say),
            What::Watch { thread, watch } => {
                let mut watched = self.watched.lock().unwrap();
                if watch {
                    watched.insert(thread)
                } else {
                    watched.remove(&thread)
                };
                Ok(Value::Null)
            }
        }
    }
}

/// The span of carrying out an order, if somebody is tracing what led to it.
fn asked(order: &Order) -> Span {
    if order.traceparent.is_none() {
        return Span::none();
    }
    let method = order.what.method();
    tracing::info_span!(
        "rpc",
        sentry.op = "rpc.server",
        sentry.name = method,
        sentry.trace = meh_telemetry::resume(order.traceparent.as_deref()),
        otel.kind = "server",
        otel.status_code = Empty,
        "error.type" = Empty,
        rpc.system.name = "meh",
        rpc.method = method,
    )
}

/// For things that happen on their own, with nobody to tell but the log.
pub fn log_error<T>(what: &str, result: Result<T, impl std::fmt::Display>) -> Option<T> {
    result
        .map_err(|error| tracing::error!("exception.message" = %error, "{what}"))
        .ok()
}

/// A new thread's ID, for threads started here.
pub fn new_thread() -> ThreadId {
    ThreadId::new(now_ms())
}
