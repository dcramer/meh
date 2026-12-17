use crate::{
    adapter::{Cloud, Launcher, SignIn},
    clones::{self, Spot},
    connectors::{self, Connectors, Serving, Source},
    doctor,
    found_servers::{Found, Places},
    github, install, machine, moving, now_ms,
    panels::{self, preview},
    pc,
    processes::Environment,
    proxy::{self, Proxy},
    reporting,
    secrets::{
        chatgpt_name, cloud_name, connector_secret, connector_sign_in, is_chatgpt, key_name,
        key_of, secret_name, server_secrets,
    },
    service,
    spare::Spare,
    tags,
    terminal::{Start, Terminals},
    tools,
    update::Updates,
    worker::{NewThread, Update, Worker, WorkerError},
    worktree,
};
use meh_link::{
    api::{
        BlobReply, CloneFolders, Commits, FoundAccount, FoundRepository, KnownProject, Lent, Order,
        Report, StartThread, TerminalAction, TerminalChunk, ThreadCommand, UsageReport, UsedTurn,
        What, Why, WorkerCommand, WorkerInfo,
    },
    pairing::Bytes,
    place,
    shared::{self, Profile, Project, State, shares},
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

const MEHS_COPIES: &str = "mehs-copies";
const CLONES_TO: &str = "clones-to";
const KNOWN_PROFILES: &str = "profiles";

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
    pub fn spare(&self) -> Spare {
        Spare::beside(&self.0.join("threads.db"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    harness: Harness,
    folder: Option<PathBuf>,
    account: Option<Account>,
    models: Vec<Model>,
    #[serde(default)]
    refused: bool,
    #[serde(default)]
    as_it_is: bool,
}

impl Place {
    fn new(harness: Harness, folder: Option<PathBuf>) -> Self {
        Self {
            harness,
            folder,
            account: None,
            models: vec![],
            refused: false,
            as_it_is: false,
        }
    }

    fn is_usual(&self, of: Harness) -> bool {
        self.harness == of && self.folder.is_none() && !self.as_it_is
    }

    fn is_same(&self, other: &Self) -> bool {
        self.harness == other.harness
            && self.folder == other.folder
            && self.as_it_is == other.as_it_is
    }

    fn is_for(&self, profile: &Profile) -> bool {
        let account = self.account.as_ref();
        self.harness == profile.harness && account.is_some_and(|found| found.is(&profile.account))
    }

    fn sign_in(&self) -> SignIn {
        SignIn {
            home: self.folder.clone(),
            cloud: self.account.as_ref().and_then(Cloud::of),
            as_it_is: self.as_it_is,
            ..SignIn::default()
        }
    }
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
    lent: Mutex<Lent>,
    held: Mutex<Held>,
    reports: broadcast::Sender<Report>,
    terminals: Terminals,
    watched: Mutex<Vec<Weak<Mutex<HashSet<ThreadId>>>>>,
    gateways: Mutex<Vec<mpsc::WeakSender<Report>>>,
    asked: Mutex<Asked>,
    untold: tokio::sync::Mutex<()>,
    agents: Notify,
    cloning: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Asked {
    last: u64,
    waiting: HashMap<u64, oneshot::Sender<Answer>>,
}

struct Held {
    state: State,
    info: WorkerInfo,
    checkouts: BTreeMap<ProjectId, PathBuf>,
    known: BTreeMap<ProjectId, KnownProject>,
    known_profiles: BTreeMap<ProfileId, Profile>,
    listed_profiles: BTreeSet<ProfileId>,
    places: Vec<Place>,
    chosen: BTreeMap<Harness, bool>,
    mehs_copies: BTreeSet<Harness>,
    trouble: Vec<String>,
    refused_keys: BTreeMap<String, String>,
    signing_in: Vec<(String, Harness, Option<PathBuf>)>,
}

impl Held {
    fn knows(&self, project: ProjectId) -> Option<KnownProject> {
        self.known.get(&project).cloned().or_else(|| {
            let path = self.checkouts.get(&project)?;
            Some(KnownProject {
                name: path.file_name()?.to_string_lossy().into_owned(),
                remote: worktree::remote(path),
            })
        })
    }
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
        let mut places: Vec<Place> = worker.setting("places")?;
        let as_it_is = [Harness::ClaudeCode, Harness::Codex].map(|of| Place {
            as_it_is: true,
            ..Place::new(of, None)
        });
        let usual = Harness::ALL.map(|of| Place::new(of, None));
        for place in usual.into_iter().chain(as_it_is) {
            if !places.iter().any(|known| known.is_same(&place)) {
                places.push(place);
            }
        }
        let clones_to = worker.setting::<Option<PathBuf>>(CLONES_TO)?;
        let clones_to = clones_to.unwrap_or_else(|| home.repositories());
        let info = WorkerInfo {
            clones_to: Some(clones::shown(&clones_to, &home_folder())),
            release: meh_link::release::VERSION.to_owned(),
            system: std::env::consts::OS.to_owned(),
            tags: tags::automatic(),
            machine: machine::id(&home),
            wsl: pc::here(),
            to_stay_on: service::to_stay_on(),
            ..WorkerInfo::default()
        };
        let (state, checkouts) = (State::default(), worker.setting("checkouts")?);
        let held = Mutex::new(Held {
            state,
            info,
            checkouts,
            known: worker.setting("projects")?,
            known_profiles: worker.setting(KNOWN_PROFILES)?,
            listed_profiles: BTreeSet::new(),
            places,
            chosen: worker.setting("agents")?,
            mehs_copies: worker.setting(MEHS_COPIES)?,
            trouble: vec![],
            refused_keys: BTreeMap::new(),
            signing_in: vec![],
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
        let updates = Updates::new(&home);
        let inner = Inner {
            own,
            home,
            proxy: Proxy::default(),
            connectors: Connectors::new(worker.clone()),
            worker,
            launcher,
            updates,
            lent: Mutex::default(),
            held,
            reports,
            terminals,
            watched,
            gateways: Mutex::default(),
            asked: Mutex::default(),
            untold: tokio::sync::Mutex::default(),
            agents: Notify::new(),
            cloning: tokio::sync::Mutex::default(),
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

    pub fn is_broken(&self) -> bool {
        let own = &self.0;
        own.worker.is_broken()
            || own.held.is_poisoned()
            || own.lent.is_poisoned()
            || own.asked.is_poisoned()
            || own.watched.is_poisoned()
            || own.gateways.is_poisoned()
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
        let _ = self.0.reports.send(report);
    }

    pub fn is_open(&self, thread: ThreadId) -> bool {
        let all = self.0.watched.lock().unwrap();
        all.iter()
            .filter_map(Weak::upgrade)
            .any(|set| set.lock().unwrap().contains(&thread))
    }

    pub fn is_linked(&self) -> bool {
        self.0
            .watched
            .lock()
            .unwrap()
            .iter()
            .any(|session| session.strong_count() > 0)
    }

    pub fn gateway(&self) -> Option<mpsc::Sender<Report>> {
        let gateways = self.0.gateways.lock().unwrap();
        gateways
            .iter()
            .filter_map(mpsc::WeakSender::upgrade)
            .find(|gateway| !gateway.is_closed())
    }

    pub fn expect(&self, reply: oneshot::Sender<Answer>) -> u64 {
        let mut asked = self.0.asked.lock().unwrap();
        asked.last += 1;
        let ask = asked.last;
        asked.waiting.insert(ask, reply);
        ask
    }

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
        let its_projects = self.0.worker.projects().map_err(say)?;
        let held = self.0.held.lock().unwrap();
        let info = held.info.clone();
        let projects = its_projects
            .into_iter()
            .filter_map(|id| Some((id, held.knows(id)?)))
            .collect();
        let is_signed_in_here = |profile: &Profile| {
            key_of(profile).is_none() && held.places.iter().any(|place| place.is_for(profile))
        };
        let profiles = held.known_profiles.iter();
        let profiles = profiles
            .filter(|(_, profile)| is_signed_in_here(profile))
            .map(|(id, profile)| (*id, profile.clone()))
            .collect();
        drop(held);
        Ok(Report::Hello {
            info,
            threads: self.0.worker.all().map_err(say)?,
            projects,
            profiles,
        })
    }

    fn follow_projects(&self, held: &mut Held) -> Result<Vec<ProjectId>, WorkerError> {
        let its_projects = self.0.worker.projects()?;
        let mut known = held.known.clone();
        let mut moved = vec![];
        for (id, project) in &held.state.projects {
            let (name, remote) = (project.name.clone(), project.remote.clone());
            known.insert(*id, KnownProject { name, remote });
        }
        for id in its_projects {
            if held.state.projects.contains_key(&id) {
                continue;
            }
            let Some(remote) = held.knows(id).and_then(|project| project.remote) else {
                continue;
            };
            let same = held.state.projects.iter().find(|(_, project)| {
                let its = project.remote.as_deref();
                its.is_some_and(|its| shared::same_remote(its, &remote))
            });
            let Some(to) = same.map(|(to, _)| *to) else {
                continue;
            };
            self.0.worker.move_threads(id, to)?;
            known.remove(&id);
            if let Some(path) = held.checkouts.remove(&id) {
                held.checkouts.entry(to).or_insert(path);
                self.0.worker.set_setting("checkouts", &held.checkouts)?;
            }
            moved.push(to);
        }
        if known != held.known {
            self.0.worker.set_setting("projects", &known)?;
            held.known = known;
        }
        Ok(moved)
    }

    fn show_moved(&self, projects: &[ProjectId]) -> Result<(), WorkerError> {
        if projects.is_empty() {
            return Ok(());
        }
        for (thread, (project, summary)) in self.0.worker.all()? {
            if projects.contains(&project) {
                let summary = Box::new(summary);
                self.report(Report::Thread {
                    thread,
                    project,
                    summary,
                });
            }
        }
        Ok(())
    }

    pub fn open(&self) -> (Session, mpsc::Receiver<Report>) {
        self.0.held.lock().unwrap().listed_profiles.clear();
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
                let is_for_you = |why| {
                    why != Why::Finished
                        || !self.worker().had_nothing_for_you(thread).unwrap_or(false)
                };
                let alert = alert(&event.kind, &summary).filter(|(why, _)| is_for_you(*why));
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
            Update::SignIn { .. } => vec![],
            Update::WaitsForYou { thread, text } => {
                let why = Why::Failed;
                vec![Report::Alert { thread, why, text }]
            }
            Update::Gone { thread } => vec![Report::ThreadGone { thread }],
        }
    }

    fn clones_to(&self) -> Result<Option<PathBuf>, String> {
        self.0.worker.setting(CLONES_TO).map_err(say)
    }

    async fn clone_to(&self, folder: Option<String>) -> Result<String, String> {
        let (user, own) = (home_folder(), self.0.home.repositories());
        let folder = folder
            .map(|typed| clones::read(&typed, &user))
            .transpose()?;
        let folder = folder.filter(|folder| *folder != own);
        if let Some(folder) = folder.clone() {
            let (user, meh) = (user.clone(), self.0.home.0.clone());
            blocking(move || clones::make_ready(&folder, &user, &meh)).await??;
        }
        self.0.worker.set_setting(CLONES_TO, &folder).map_err(say)?;
        let shown = clones::shown(folder.as_ref().unwrap_or(&own), &user);
        self.set_info(|info| info.clones_to = Some(shown.clone()));
        Ok(shown)
    }

    fn repositories_here(&self) -> Vec<FoundRepository> {
        let user = home_folder();
        let mut found = find_repositories(&user);
        if let Ok(Some(folder)) = self.clones_to()
            && !folder.starts_with(&user)
        {
            found.extend(find_repositories(&folder));
        }
        found
    }

    async fn clone_here(&self, name: &str, remote: String) -> Result<PathBuf, String> {
        let chosen = self.clones_to()?;
        if let Some(folder) = chosen.as_ref().filter(|folder| !folder.is_dir()) {
            return Err(format!(
                "couldn't clone {name}: {} isn't there anymore. Choose another folder for cloned repos in this \
                 device's settings",
                clones::shown(folder, &home_folder())
            ));
        }
        let folder = chosen.unwrap_or_else(|| self.0.home.repositories());
        let own_name = clones::repository_name(&remote, name);
        let cloned = blocking(move || {
            let spot = clones::spot(&folder, &own_name, &remote);
            match spot.ok_or("every name for it is taken")? {
                Spot::Here(path) => Ok(path),
                Spot::Free(path) => match worktree::clone(&remote, &path) {
                    Ok(()) => Ok(path),
                    Err(error) => Err(format!("{error}. Does this device have access to it?")),
                },
            }
        });
        let cloned: Result<_, String> = cloned.await?;
        cloned.map_err(|why| format!("couldn't clone {name} here: {why}"))
    }

    fn known_checkout(&self, project: ProjectId) -> Result<Option<PathBuf>, String> {
        let held = self.0.held.lock().unwrap();
        let name = &held
            .state
            .projects
            .get(&project)
            .ok_or("no such project")?
            .name;
        match held.checkouts.get(&project) {
            Some(path) if !path.is_dir() => {
                Err(format!("{name} isn't at {} anymore", path.display()))
            }
            known => Ok(known.cloned()),
        }
    }

    async fn checkout(&self, project: ProjectId) -> Result<PathBuf, String> {
        if let Some(path) = self.known_checkout(project)? {
            return Ok(path);
        }
        let _one_at_a_time = self.0.cloning.lock().await;
        if let Some(path) = self.known_checkout(project)? {
            return Ok(path);
        }
        let (name, remote) = {
            let held = self.0.held.lock().unwrap();
            let project = held.state.projects.get(&project).ok_or("no such project")?;
            (project.name.clone(), project.remote.clone())
        };
        let remote = remote.ok_or_else(|| format!("{name} isn't on this device"))?;
        let path = self.clone_here(&name, remote).await?;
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

    fn may_run(&self, project: &Project) -> Result<(), String> {
        let held = self.0.held.lock().unwrap();
        let own = held.state.devices.get(&self.0.own);
        place::may_run(own.ok_or("this device was removed")?, project)
    }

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
        let profile = state.profiles.get(&start.profile);
        let profile = profile.ok_or("no such profile")?;
        if let Some(group) = &profile.group
            && !shares(&project.group, &profile.group)
        {
            return Err(format!("{} is only for {group} projects", profile.name));
        }
        self.may_run(project)?;
        if let Some(harness) = self.0.launcher.harness(start.profile)
            && self.0.launcher.agents().is_some()
        {
            self.use_agent(harness, true);
        }
        let repo = self.checkout(start.project).await?;
        let at = repo.clone();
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
            match self
                .0
                .launcher
                .inspect(place.harness, &place.sign_in())
                .await
            {
                Ok((account, models)) => (place.account, place.models) = (account, models),
                Err(error) => tracing::warn!(
                    "exception.message" = %error,
                    "gen_ai.agent.name" = place.harness.name(),
                    "couldn't ask an agent who's signed in"
                ),
            }
        }
        let mut held = self.0.held.lock().unwrap();
        let signed_in = self.take_finished_sign_ins(&mut held);
        for place in &mut places {
            let same = |held: &&mut Place| held.is_same(place);
            if let Some(held) = held.places.iter_mut().find(same) {
                let is_new =
                    place.as_it_is || signed_in.contains(&(place.harness, place.folder.clone()));
                place.refused = held.refused && !is_new;
                held.clone_from(place);
            }
        }
        log_error(
            "couldn't save accounts",
            self.0.worker.set_setting("places", &held.places),
        );
        self.match_up(&mut held);
        let found = places.into_iter().filter_map(|place| {
            let account = place.account?;
            if place.refused || matches!(account, Account::ApiKey { .. }) {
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

    pub fn used_agents(&self) -> BTreeSet<Harness> {
        self.used(&self.0.held.lock().unwrap())
    }

    fn runs_threads(&self, state: &State) -> bool {
        let own = state.devices.get(&self.0.own);
        own.is_none_or(|device| !device.no_threads)
    }

    fn used(&self, held: &Held) -> BTreeSet<Harness> {
        if !self.runs_threads(&held.state) {
            return BTreeSet::new();
        }
        let signed_in = |of: Harness| {
            let place = |place: &Place| place.harness == of && place.account.is_some();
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

    pub fn mehs_copies(&self) -> BTreeSet<Harness> {
        self.0.held.lock().unwrap().mehs_copies.clone()
    }

    pub fn use_agent(&self, harness: Harness, on: bool) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.insert(harness, on) != Some(on) {
            let saved = self.0.worker.set_setting("agents", &held.chosen);
            log_error("couldn't save which agents are used", saved);
        }
        self.match_up(&mut held);
        self.0.agents.notify_one();
    }

    pub fn used_agent(&self, harness: Harness) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.contains_key(&harness) {
            return;
        }
        held.chosen.insert(harness, true);
        let saved = self.0.worker.set_setting("agents", &held.chosen);
        log_error("couldn't save which agents are used", saved);
    }

    async fn need_agent(&self, harness: Harness) -> Result<(), String> {
        self.use_agent(harness, true);
        self.0.launcher.install(harness).await
    }

    pub async fn agents_changed(&self) {
        self.0.agents.notified().await;
    }

    pub fn is_working(&self, harness: Harness) -> bool {
        let all = self.0.worker.all().unwrap_or_default();
        all.values().any(|(_, summary)| {
            summary.running && self.0.launcher.harness(summary.profile) == Some(harness)
        })
    }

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

    fn sign_in(&self, places: &[Place], profile: &Profile) -> Option<SignIn> {
        if let Some(name) = key_of(profile) {
            let lent = self.0.lent.lock().unwrap().0.get(&name)?.clone();
            let (api_key, plan) = if is_chatgpt(&name) {
                (None, Some(self.0.launcher.plan(&name)))
            } else {
                (Some(lent), None)
            };
            return Some(SignIn {
                home: Some(self.0.home.accounts().join(name)),
                api_key,
                plan,
                ..SignIn::default()
            });
        }
        let place = places.iter().find(|place| place.is_for(profile))?;
        Some(place.sign_in())
    }

    fn is_refused(&self, held: &Held, profile: &Profile) -> bool {
        match key_of(profile) {
            Some(name) => held.refused_keys.contains_key(&name),
            None => {
                let place = held.places.iter().find(|place| place.is_for(profile));
                place.is_some_and(|place| place.refused)
            }
        }
    }

    pub fn sign_in_changed(&self, id: ProfileId, works: bool) {
        let mut held = self.0.held.lock().unwrap();
        let Some(profile) = held.state.profiles.get(&id).cloned() else {
            return;
        };
        if let Some(name) = key_of(&profile) {
            let lent = self.0.lent.lock().unwrap().0.get(&name).cloned();
            match lent.filter(|_| !works) {
                Some(key) => held.refused_keys.insert(name, key),
                None => held.refused_keys.remove(&name),
            };
        } else if let Some(place) = held.places.iter_mut().find(|place| place.is_for(&profile)) {
            place.refused = !works;
            let saved = self.0.worker.set_setting("places", &held.places);
            log_error("couldn't save accounts", saved);
        }
        self.match_up(&mut held);
    }

    fn take_finished_sign_ins(&self, held: &mut Held) -> Vec<(Harness, Option<PathBuf>)> {
        let terminals = self.terminals();
        let mut done = vec![];
        held.signing_in.retain(|(id, harness, folder)| {
            if terminals.take_success(id) {
                done.push((*harness, folder.clone()));
                return false;
            }
            terminals.is_open(id)
        });
        done
    }

    fn match_up(&self, held: &mut Held) {
        let (mut profiles, mut sign_outs) = (BTreeSet::new(), BTreeMap::new());
        for (id, profile) in &held.state.profiles {
            if let Some(sign_in) = self.sign_in(&held.places, profile) {
                let is_its_own =
                    key_of(profile).is_none() && sign_in.cloud.is_none() && !sign_in.as_it_is;
                if is_its_own {
                    let folder = sign_in.home.as_deref();
                    let command = self.0.launcher.sign_out(profile.harness, folder);
                    sign_outs.extend(command.map(|command| (*id, command)));
                }
                if let Some(folder) = &sign_in.home
                    && let Err(error) = std::fs::create_dir_all(folder)
                {
                    tracing::error!("exception.message" = %error, "couldn't make a profile's folder");
                    continue;
                }
                self.0.launcher.set_profile(*id, profile.harness, sign_in);
                if !self.is_refused(held, profile) {
                    profiles.insert(*id);
                }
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
            sign_outs,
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
            let versions = agents.versions.iter().filter(|(of, _)| used.contains(of));
            info.versions = versions
                .map(|(of, version)| (of.name().to_owned(), version.clone()))
                .collect();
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
        let back = info.profiles.difference(&held.info.profiles);
        let back: BTreeSet<_> = back.copied().collect();
        if info != held.info {
            held.info = info.clone();
            self.report(Report::Info { info });
        }
        if !back.is_empty() {
            self.0.worker.signed_in(back);
        }
    }

    pub fn forget_lent(&self) {
        self.set_lent(Lent::default());
    }

    fn set_lent(&self, lent: Lent) {
        let mut held = self.0.held.lock().unwrap();
        held.refused_keys
            .retain(|name, key| lent.0.get(name) == Some(key));
        *self.0.lent.lock().unwrap() = lent;
        self.match_up(&mut held);
        drop(held);
        self.0.agents.notify_one();
    }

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
            if own.mehs_copies != held.mehs_copies {
                held.mehs_copies.clone_from(&own.mehs_copies);
                let saved = self.0.worker.set_setting(MEHS_COPIES, &held.mehs_copies);
                log_error("couldn't save whose agents are used", saved);
            }
        }
        state.apply_to_reports();
        if state.diagnostics != held.state.diagnostics {
            let saved = reporting::save(&self.0.home, &state.diagnostics);
            log_error("couldn't save the diagnostics setting", saved);
        }
        let mut known = held.known_profiles.clone();
        known.retain(|id, _| !held.listed_profiles.contains(id));
        held.listed_profiles = state.profiles.keys().copied().collect();
        known.extend(state.profiles.clone());
        if known != held.known_profiles {
            let saved = self.0.worker.set_setting(KNOWN_PROFILES, &known);
            log_error("couldn't save which profiles there are", saved);
            held.known_profiles = known;
        }
        held.state = state;
        let moved = log_error(
            "couldn't follow where projects went",
            self.follow_projects(&mut held),
        );
        self.match_up(&mut held);
        self.0.agents.notify_one();
        let missing: Vec<_> = held
            .state
            .projects
            .iter()
            .filter(|(id, _)| !held.checkouts.contains_key(id))
            .filter_map(|(id, project)| Some((*id, project.remote.clone()?)))
            .collect();
        drop(held);
        log_error(
            "couldn't say where threads went",
            self.show_moved(&moved.unwrap_or_default()),
        );
        self.0.connectors.keep_only(&self.all_servers());
        self.tell_connectors();
        if missing.is_empty() {
            return;
        }
        let desk = self.clone();
        tokio::task::spawn_blocking(move || {
            for found in desk.repositories_here() {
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

    async fn thread(
        &self,
        thread: ThreadId,
        command: ThreadCommand,
        device: Option<DeviceId>,
    ) -> Answer {
        let worker = &self.0.worker;
        let done = match command {
            ThreadCommand::Send { content } => {
                let state = self.state();
                if !self.runs_threads(&state) {
                    let name = state.devices.get(&self.0.own).map(|own| own.name.as_str());
                    let name = name.unwrap_or("this device");
                    return Err(format!(
                        "{name} doesn't run threads any more. You can change that in Settings, under Devices"
                    ));
                }
                worker.send(thread, content, device).await
            }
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
                let desk = self.clone();
                Ok(json!(blocking(move || desk.repositories_here()).await?))
            }
            WorkerCommand::FindCloneFolders => {
                let user = home_folder();
                let own = clones::shown(&self.0.home.repositories(), &user);
                let found = blocking(move || clones::folders(&find_repositories(&user), &user));
                let found = found.await?;
                Ok(json!(CloneFolders { own, found }))
            }
            WorkerCommand::CloneTo { folder } => Ok(json!(self.clone_to(folder).await?)),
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
                    let desk = self.clone();
                    tokio::spawn(async move { desk.0.launcher.install(harness).await });
                }
                Ok(Value::Null)
            }
            WorkerCommand::Models { profile } => self.models(profile).await,
            WorkerCommand::SetKey { harness, key } => self.try_key(harness, key.0.trim()).await,
            WorkerCommand::UseAgentPlatform { project, location } => {
                let cloud = Cloud { project, location };
                self.try_agent_platform(cloud).await
            }
            WorkerCommand::SignIn { harness, profile } => {
                Ok(json!(self.begin_sign_in(harness, profile).await?))
            }
            WorkerCommand::SignInToGitHub => {
                let id = "sign-in-github".to_owned();
                let command = "gh auth login --hostname github.com --git-protocol https --web";
                let command: Vec<_> = command.split(' ').map(str::to_owned).collect();
                let folder = home_folder();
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
            WorkerCommand::CanReach { addresses } => {
                Ok(json!(meh_link::client::can_reach(&addresses).await))
            }
            WorkerCommand::LookForUpdate => {
                let version = self.0.updates.look_now().await?;
                Ok(json!(version.map(|version| version.to_string())))
            }
            WorkerCommand::Update => {
                self.0.updates.now()?;
                Ok(Value::Null)
            }
            WorkerCommand::TakeBuild { build } => {
                self.0.updates.take_build(self.home(), build)?;
                Ok(Value::Null)
            }
            WorkerCommand::TakePart { at, bytes } => {
                Ok(json!(self.0.updates.take_part(at, &bytes.0).await?))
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
            ..SignIn::default()
        };
        let (_, models) = self.0.launcher.inspect(harness, &sign_in).await?;
        Ok(json!(FoundAccount {
            harness,
            account: Account::key(key),
            models
        }))
    }

    async fn try_agent_platform(&self, cloud: Cloud) -> Answer {
        let harness = Harness::Antigravity;
        self.need_agent(harness).await?;
        let folder = self.0.home.accounts().join(cloud_name(&cloud));
        std::fs::create_dir_all(&folder).map_err(say)?;
        let sign_in = SignIn {
            home: Some(folder.clone()),
            cloud: Some(cloud),
            ..SignIn::default()
        };
        let asked = self.0.launcher.inspect(harness, &sign_in).await;
        let refused = |error: String| {
            format!(
                "Google Cloud didn't let this device in: {error}. Run gcloud auth \
                 application-default login on it, then try again"
            )
        };
        let (account, models) = asked.map_err(refused)?;
        let account = account.ok_or_else(|| refused("it isn't signed in".to_owned()))?;
        let mut held = self.0.held.lock().unwrap();
        held.places
            .retain(|place| place.folder.as_ref() != Some(&folder));
        held.places.push(Place {
            harness,
            folder: Some(folder),
            account: Some(account.clone()),
            models: models.clone(),
            ..Place::new(harness, None)
        });
        let saved = self.0.worker.set_setting("places", &held.places);
        log_error("couldn't save accounts", saved);
        self.match_up(&mut held);
        Ok(json!(FoundAccount {
            harness,
            account,
            models
        }))
    }

    async fn try_chatgpt(&self, account: Account, lent: Lent) -> Answer {
        let Account::ChatGpt { id, .. } = &account else {
            return Err("that isn't a ChatGPT plan".to_owned());
        };
        let name = chatgpt_name(id);
        self.0.lent.lock().unwrap().0.extend(lent.0);
        let home = self.0.home.accounts().join(&name);
        std::fs::create_dir_all(&home).map_err(say)?;
        let sign_in = SignIn {
            home: Some(home),
            plan: Some(self.0.launcher.plan(&name)),
            ..SignIn::default()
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
        let lent = self.0.lent.lock().unwrap();
        is_chatgpt(name).then(|| lent.0.get(name).cloned())?
    }

    async fn begin_sign_in(
        &self,
        harness: Harness,
        profile: Option<ProfileId>,
    ) -> Result<String, String> {
        let agents = self.0.launcher.agents();
        let is_new = agents.is_some_and(|agents| !agents.installed.contains(&harness));
        self.need_agent(harness).await?;
        if is_new {
            self.look_for_accounts().await;
        }
        let id = format!("sign-in-{}", now_ms());
        self.run_sign_in(harness, profile, &id)?;
        Ok(id)
    }

    fn run_sign_in(
        &self,
        harness: Harness,
        profile: Option<ProfileId>,
        id: &str,
    ) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        let again = profile.and_then(|id| held.state.profiles.get(&id));
        let own = again.and_then(|profile| held.places.iter().find(|place| place.is_for(profile)));
        let is_free = |place: &&Place| place.is_usual(harness) && place.account.is_none();
        let known = own.or_else(|| held.places.iter().find(is_free));
        let has_one_account_a_device = harness == Harness::Antigravity;
        let usual = |place: &&Place| place.is_usual(harness);
        let known = known.or_else(|| {
            let mut places = held.places.iter();
            places.find(usual).filter(|_| has_one_account_a_device)
        });
        let folder = if let Some(place) = known {
            place.folder.clone()
        } else {
            let name = format!(
                "{}-{}",
                key_name(harness, "").trim_end_matches("-key-"),
                now_ms()
            );
            let folder = self.0.home.accounts().join(name);
            std::fs::create_dir_all(&folder).map_err(say)?;
            held.places.push(Place::new(harness, Some(folder.clone())));
            self.0
                .worker
                .set_setting("places", &held.places)
                .map_err(say)?;
            Some(folder)
        };
        held.signing_in
            .push((id.to_owned(), harness, folder.clone()));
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
            found.ok_or("it isn't set up there any more")?.secrets.0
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
        let used = self.0.proxy.look(self, &setup).await;
        self.tell_connectors();
        Ok(json!(used?))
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

    pub fn model_name(&self, harness: Harness, id: &str) -> String {
        let held = self.0.held.lock().unwrap();
        let mut its = held.places.iter().filter(|place| place.harness == harness);
        its.find_map(|place| place.models.iter().find(|model| model.id == id))
            .map_or_else(|| id.to_owned(), |model| model.name.clone())
    }

    pub async fn models_of(&self, id: ProfileId) -> Vec<Model> {
        let models = self.models(id).await.ok();
        let models = models.and_then(|models| serde_json::from_value(models).ok());
        models.unwrap_or_default()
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
                sign_in.ok_or("this profile isn't signed in on this device")?,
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

fn alert(kind: &EventKind, summary: &Summary) -> Option<(Why, String)> {
    let title = &summary.title;
    match kind {
        EventKind::Asked { question, .. } => Some((Why::NeedsYou, question.clone())),
        EventKind::SignInNeeded { text, told: false } => Some((Why::NeedsYou, text.clone())),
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

#[derive(Clone)]
pub struct Session {
    desk: Desk,
    out: mpsc::Sender<Report>,
    watched: Arc<Mutex<HashSet<ThreadId>>>,
}

impl Session {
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
        let first = std::future::poll_fn(|context| Poll::Ready(work.as_mut().poll(context))).await;
        match first {
            Poll::Ready(result) => self.answer(id, result).await,
            Poll::Pending => {
                let session = self.clone();
                tokio::spawn(async move { session.answer(id, work.await).await });
            }
        }
    }

    pub async fn refuse(&self, order: &Value) {
        if let Some(id) = order["id"].as_u64() {
            self.answer(
                id,
                Err("that device's meh needs an update first".to_owned()),
            )
            .await;
        }
    }

    async fn answer(&self, order: u64, result: Answer) {
        let _ = self.out.send(Report::Answer { order, result }).await;
    }

    async fn carry_out(&self, order: Order) -> Answer {
        let desk = &self.desk;
        match order.what {
            What::State { state } => {
                desk.set_state(*state);
                Ok(Value::Null)
            }
            What::Release { release } => {
                if let Ok(version) = release.parse() {
                    desk.updates().want(version);
                }
                Ok(Value::Null)
            }
            What::Notice { notice } => {
                desk.updates().take_notice(&notice).map_err(say)?;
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

pub fn log_error<T>(what: &str, result: Result<T, impl std::fmt::Display>) -> Option<T> {
    result
        .map_err(|error| tracing::error!("exception.message" = %error, "{what}"))
        .ok()
}

pub fn new_thread() -> ThreadId {
    ThreadId::made_at(now_ms())
}
