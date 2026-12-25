mod accounts;
mod checkouts;
mod clones;
mod commands;
mod elsewhere;
pub mod extensions;
mod folder;
mod folders;
mod follow;
mod found_servers;
mod guarded;
mod hardware;
mod janitor;
mod known_folders;
pub mod landlord;
pub(crate) mod last_used;
mod left;
mod limits;
mod links;
mod load;
mod mismatches;
pub mod models;
mod new_projects;
mod offers;
mod outgoing;
pub mod parcels;
mod parts;
mod prs;
mod pushes;
mod repos;
mod sandboxes;
mod signing_in;
pub mod skills;
mod tags;
mod trying;
mod usage;
mod used;
mod waits;

pub use crate::proxy::At;

use crate::{
    adapter::Catalog,
    connectors::{self, Connectors, Secrets, Serving, Source},
    doctor,
    files::CanSee,
    habitat::{self, LivesIn, NewSandbox, sandbox::room::Room},
    harness::{Described, has_an_adapter},
    home::Home,
    log_error, machine,
    mcp::{Hidden, Refusal, Token},
    moving,
    one_at_a_time::OneAtATime,
    panels::{self, preview},
    pc,
    processes::Environment,
    proxy::{self, Proxy},
    repository::{self, Toward},
    runner::{Cloud, Followed, Replay, Runtime, ServerInventory},
    search_path,
    secrets::Hears,
    service,
    store::{StoreError, ends_a_turn},
    tools,
    update::{Updates, trial},
    way::Way,
    words::say,
    worker::{NewThread, Said, Update, Worker, WorkerError},
};
use accounts::Place;
pub use commands::all_wanted as commands_wanted;
use extensions::Here;
use folders::Folders;
use found_servers::{Found, Places};
use guarded::Guard;
use hardware::{Asks, Finder, Heard};
pub use janitor::Tried;
use known_folders::KnownFolders;
use meh_link::{
    answer::{Answer, Failure, FailureKind, answer, answer_now, fine},
    api::{
        CloneFolders, Commits, ConnectorUse, ConnectorsThere, ErrorCode, FoundRepository, HeardPr,
        KnownProject, Lent, Order, ProjectsThere, PutAway, Report, SeenFolder, StartThread,
        TerminalAction, TerminalChunk, ThreadCommand, ThreadsThere, UpdateThere, What,
        WorkerCommand, WorkerInfo,
        agents::AgentsThere,
        extensions::ExtensionsThere,
        for_thread::{self, ForThread},
        order,
        parcels::Parcel,
        screen::FollowScreen,
        tools::ConnectorTools,
    },
    build::unpack,
    habitat::{HabitatKind, HabitatsThere, Sandboxes, could_be_in},
    load::Load,
    pairing::Bytes,
    place,
    servers::CONNECTORS,
    shared::{self, Profile, Project, State, shares},
};
use meh_proto::{
    event::Archived,
    extension::{Notes, may_note},
    id::{ConnectorId, DeviceId, ParcelId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
    readable::WithLater,
};
use meh_thread::{AsArchived, AsExpired, HadSeen, TooLate};
pub use prs::Opened;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    pin::{Pin, pin},
    sync::{Arc, Mutex, Weak},
    task::Poll,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, Semaphore, broadcast, mpsc, oneshot, watch},
    task::JoinSet,
};
use tracing::{Instrument, Span, field::Empty};
use trying::Trials;
pub use waits::On;

pub const NO_GATEWAY: &str = "this device has no gateway";
const NOBODY_SAID_WHERE: &str = "the gateway has to update before it can start that";
const KNOWN_PROFILES: &str = "profiles";
const TRY_AGAIN: Duration = Duration::from_secs(60);
const THREADS_AT_ONCE: usize = 8;
const BETWEEN_HELLOS: Duration = Duration::from_secs(2);
const HELLO_WAITS: Duration = Duration::from_secs(10);
const MOST_ANSWERS: usize = 1024;
const MOST_REPORTS: usize = 1024;

#[derive(Clone)]
pub struct Desk(Arc<Inner>);

struct Inner {
    own: DeviceId,
    home: Home,
    user: PathBuf,
    proxy: Proxy,
    connectors: Connectors,
    worker: Worker,
    catalog: Arc<dyn Catalog>,
    runtime: Arc<dyn Runtime>,
    updates: Updates,
    lent: Mutex<order::Lend>,
    held: Mutex<Held>,
    measured: watch::Sender<load::Measured>,
    measures_from: Mutex<Option<Instant>>,
    github_is_off: watch::Sender<bool>,
    fixes_itself: watch::Sender<Option<bool>>,
    others: watch::Sender<BTreeMap<ThreadId, order::Others>>,
    reports: broadcast::Sender<Report>,
    watched: Mutex<Vec<Weak<Mutex<HashSet<ThreadId>>>>>,
    gateways: Mutex<Vec<mpsc::WeakSender<Report>>>,
    asked: Mutex<Asked>,
    heard_prs: tokio::sync::Mutex<prs::AllHeard>,
    agents: Notify,
    began_to_use_sandboxes: Notify,
    has_checked: Notify,
    limits_due: limits::Due,
    linked: Notify,
    heard: Mutex<Weak<Mutex<HashSet<ThreadId>>>>,
    cloning: tokio::sync::Mutex<()>,
    repos_stay: tokio::sync::RwLock<()>,
    making: tokio::sync::Mutex<()>,
    forgetting: tokio::sync::Mutex<()>,
    bringing_memory: Mutex<()>,
    way: Mutex<Option<Way>>,
    refused: Mutex<Option<Refused>>,
    skills: skills::Skills,
    found: mismatches::Found,
    trials: Trials,
    here: Here,
    finder: Mutex<Finder>,
    commands: commands::Commands,
    offered: Mutex<parcels::Offered>,
    receiving: Mutex<OneAtATime<(ThreadId, ParcelId)>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refused {
    pub code: ErrorCode,
    pub message: String,
}

impl Refused {
    pub fn way_back(&self) -> Option<&'static str> {
        let has_to_join_again = self.code == ErrorCode::NotPaired;
        has_to_join_again.then_some("meh setup reset, and then meh setup join <address>")
    }
}

struct Asked {
    last: u64,
    waiting: HashMap<u64, oneshot::Sender<Answer>>,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            last: rand::random::<u64>() >> 12,
            waiting: HashMap::new(),
        }
    }
}

struct Held {
    state: State,
    has_heard_the_state: bool,
    has_been_lent: bool,
    info: WorkerInfo,
    folders: Folders,
    load: Option<Load>,
    checkouts: BTreeMap<ProjectId, PathBuf>,
    known: BTreeMap<ProjectId, KnownProject>,
    known_profiles: WithLater<BTreeMap<ProfileId, Profile>>,
    listed_profiles: BTreeSet<ProfileId>,
    places: WithLater<Vec<Place>>,
    asked: Option<BTreeSet<Harness>>,
    models: Option<models::Models>,
    chosen: WithLater<BTreeMap<Harness, bool>>,
    trouble: Vec<String>,
    refused_keys: BTreeSet<String>,
    signing_in: WithLater<Vec<signing_in::SigningIn>>,
    begun: signing_in::Begun,
    checking: BTreeSet<u64>,
    refused_in_sandboxes: BTreeSet<ProfileId>,
    described: Described,
}

impl Held {
    fn knows(&self, project: ProjectId) -> Option<KnownProject> {
        self.known.get(&project).cloned().or_else(|| {
            let path = self.checkouts.get(&project)?;
            let is_folder = self.state.is_folder(project) || !path.join(".git").exists();
            Some(KnownProject {
                name: path.file_name()?.to_string_lossy().into_owned(),
                remote: (!is_folder).then(|| repository::remote(path)).flatten(),
                is_for_chats: false,
                is_folder,
            })
        })
    }
}

type ForAServer = (BTreeMap<String, String>, Option<Token>, Option<u64>);

fn secrets_for(serving: &Serving, lent: &Lent) -> Result<Secrets, Refusal> {
    serving.secrets(|name| lent.0.get(name).cloned())
}

impl Desk {
    pub fn new(
        own: DeviceId,
        home: Home,
        user: PathBuf,
        worker: Worker,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
    ) -> Result<Self, WorkerError> {
        for folder in [
            home.worktrees(),
            home.chats(),
            home.repositories(),
            home.accounts(),
        ] {
            std::fs::create_dir_all(folder)?;
        }
        worker.keep_files_in(home.files());
        let mut places: WithLater<Vec<Place>> = worker.setting("places")?;
        places.retain(Place::is_where_it_belongs);
        let described = Described::default();
        let can = |of: &Harness| described.accounts(*of).can_run_as_it_is();
        let as_it_is = Harness::IN_MEH.into_iter().filter(can);
        let as_it_is = as_it_is.map(Place::as_it_is);
        let usual = Harness::IN_MEH.map(|of| Place::usual(of, &home.accounts()));
        for folder in usual.iter().filter_map(|place| place.folder.as_ref()) {
            std::fs::create_dir_all(folder)?;
        }
        for place in usual.into_iter().chain(as_it_is) {
            if !places.iter().any(|known| known.is_same(&place)) {
                places.push(place);
            }
        }
        let clones_to = repos::clones_folder(&worker, &home)?;
        let here = Here::load(&worker)?;
        let mut finder = Finder::new();
        let hardware = finder.look();
        let info = WorkerInfo {
            is_getting_ready: true,
            agents: AgentsThere {
                knows_wanted: true,
                ..AgentsThere::default()
            },
            system: meh_link::pretend::system(),
            tags: tags::automatic(&hardware),
            extensions: ExtensionsThere {
                checked: Some(here.there()),
                ..ExtensionsThere::default()
            },
            machine: machine::id(&home),
            wsl: pc::here(),
            hardware: Some(hardware),
            to_stay_on: service::to_stay_on(),
            habitats: HabitatsThere {
                sandboxes: Some(Sandboxes::Checking),
                ..HabitatsThere::default()
            },
            projects: ProjectsThere {
                clones_to: Some(clones::shown(&clones_to, &user)),
                ..ProjectsThere::default()
            },
            update: UpdateThere {
                release: meh_link::release::VERSION.to_owned(),
                number: Some(meh_link::release::BuildNumber::own()),
                ..UpdateThere::default()
            },
            threads: ThreadsThere {
                hears_once: true,
                streams_files: true,
                makes_previews: true,
                makes_light: true,
                knows_edits: true,
                hears_of_others: true,
                follows_several_prs: true,
                tells_of_each: true,
                ..ThreadsThere::default()
            },
            ..WorkerInfo::default()
        };
        let (state, checkouts) = (State::default(), repos::checkouts(&worker)?);
        let held = Mutex::new(Held {
            folders: Folders::new(),
            state,
            has_heard_the_state: false,
            has_been_lent: false,
            info,
            load: None,
            checkouts,
            known: worker.setting("projects")?,
            known_profiles: worker.setting(KNOWN_PROFILES)?,
            listed_profiles: BTreeSet::new(),
            places,
            asked: None,
            models: None,
            chosen: worker.setting("agents")?,
            trouble: vec![],
            refused_keys: BTreeSet::new(),
            signing_in: worker.setting(signing_in::KEPT)?,
            begun: signing_in::Begun::default(),
            checking: BTreeSet::new(),
            refused_in_sandboxes: BTreeSet::new(),
            described: Described::default(),
        });
        let (reports, _) = broadcast::channel(MOST_REPORTS);
        let watched = Mutex::default();
        if let Some(mut chunks) = runtime.terminal_output() {
            let tell = reports.clone();
            tokio::spawn(async move {
                loop {
                    match chunks.recv().await {
                        Ok((terminal, at, bytes)) => {
                            let _ = tell.send(Report::Terminal {
                                terminal,
                                chunk: TerminalChunk { at, bytes },
                            });
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
        }
        let updates = Updates::new(&home);
        let skills = skills::Skills::new(&home, worker.setting(skills::KNOWN)?);
        let trials = Trials::new(worker.setting(trying::AGREED)?);
        let inner = Inner {
            own,
            home,
            user,
            proxy: Proxy::default(),
            connectors: Connectors::new(worker.clone()),
            worker,
            catalog,
            runtime,
            updates,
            lent: Mutex::new(order::Lend::nothing()),
            held,
            measured: watch::Sender::default(),
            measures_from: Mutex::default(),
            github_is_off: watch::Sender::default(),
            fixes_itself: watch::Sender::default(),
            others: watch::Sender::default(),
            reports,
            watched,
            gateways: Mutex::default(),
            asked: Mutex::default(),
            heard_prs: tokio::sync::Mutex::default(),
            agents: Notify::new(),
            began_to_use_sandboxes: Notify::new(),
            has_checked: Notify::new(),
            limits_due: limits::Due::default(),
            linked: Notify::new(),
            heard: Mutex::default(),
            cloning: tokio::sync::Mutex::default(),
            repos_stay: tokio::sync::RwLock::default(),
            making: tokio::sync::Mutex::default(),
            forgetting: tokio::sync::Mutex::default(),
            bringing_memory: Mutex::default(),
            way: Mutex::default(),
            refused: Mutex::default(),
            skills,
            found: mismatches::Found::default(),
            trials,
            here,
            finder: Mutex::new(finder),
            commands: commands::Commands::default(),
            offered: Mutex::default(),
            receiving: Mutex::default(),
        };
        let desk = Self(Arc::new(inner));
        desk.knows_every_branch();
        desk.knows_whats_newest();
        desk.knows_every_screen();
        desk.takes_up_sign_ins();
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
            || own.skills.is_broken()
    }

    pub fn worker(&self) -> &Worker {
        &self.0.worker
    }

    pub fn updates(&self) -> &Updates {
        &self.0.updates
    }

    pub fn catalog(&self) -> &dyn Catalog {
        &*self.0.catalog
    }

    pub fn runtime(&self) -> &dyn Runtime {
        &*self.0.runtime
    }

    pub fn runtime_arc(&self) -> Arc<dyn Runtime> {
        self.0.runtime.clone()
    }

    pub fn attach_servers(&self, servers: Vec<ServerInventory>) {
        self.0.proxy.attach(servers);
    }

    pub fn state(&self) -> State {
        self.0.held.lock().unwrap().state.clone()
    }

    pub fn knows_whats_used(&self) -> bool {
        self.0.held.lock().unwrap().has_heard_the_state
    }

    fn heard_state(&self) -> Option<State> {
        let held = self.0.held.lock().unwrap();
        held.has_heard_the_state.then(|| held.state.clone())
    }

    fn lets_threads_start(&self) {
        if !self.info().is_getting_ready {
            self.0.worker.knows_accounts();
        }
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

    pub fn was_refused(&self, refused: Option<Refused>) {
        *self.0.refused.lock().unwrap() = refused;
    }

    pub fn refused(&self) -> Option<Refused> {
        self.0.refused.lock().unwrap().clone()
    }

    pub fn is_linked(&self) -> bool {
        self.0.heard.lock().unwrap().strong_count() > 0
    }

    pub fn gateway(&self) -> Option<mpsc::Sender<Report>> {
        let gateways = self.0.gateways.lock().unwrap();
        gateways
            .iter()
            .filter_map(mpsc::WeakSender::upgrade)
            .find(|gateway| !gateway.is_closed())
    }

    pub async fn wait_until_linked(&self, within: Duration) {
        let _ = tokio::time::timeout(within, async {
            loop {
                let notified = self.0.linked.notified();
                if self.gateway().is_some() {
                    return;
                }
                notified.await;
            }
        })
        .await;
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

    fn hello(&self, at_once: Option<usize>) -> Result<Vec<Report>, String> {
        let its_projects = self.0.worker.projects().map_err(say)?;
        let held = self.0.held.lock().unwrap();
        let (info, there) = (held.info.clone(), held.folders.clone());
        let projects = its_projects
            .into_iter()
            .filter_map(|id| Some((id, held.knows(id)?)))
            .collect();
        let is_signed_in_here = |profile: &Profile| {
            !profile.account.is_shared() && held.places.iter().any(|place| place.is_for(profile))
        };
        let profiles = held.known_profiles.iter();
        let profiles = profiles
            .filter(|(_, profile)| is_signed_in_here(profile))
            .map(|(id, profile)| (*id, profile.clone()))
            .collect::<BTreeMap<_, _>>();
        drop(held);
        let (mut reports, last) = parts::of(self.0.worker.all().map_err(say)?, there, at_once);
        reports.push(Report::Hello {
            info,
            threads: last.threads,
            projects,
            profiles: profiles.into(),
            there: last.there,
            parts: reports.len(),
        });
        Ok(reports)
    }

    fn follow_projects(&self, held: &mut Held) -> Result<Vec<ProjectId>, WorkerError> {
        let its_projects = self.0.worker.projects()?;
        let mut known = held.known.clone();
        let mut moved = vec![];
        for (id, project) in &held.state.projects {
            let its = KnownProject {
                name: project.name.clone(),
                remote: project.remote.clone(),
                is_for_chats: project.is_for_chats,
                is_folder: project.is_folder,
            };
            known.insert(*id, its);
        }
        for id in its_projects {
            if held.state.projects.contains_key(&id) {
                continue;
            }
            let Some(remote) = held.knows(id).and_then(|project| project.remote) else {
                continue;
            };
            let Some(to) = held.state.project_at(&remote) else {
                continue;
            };
            self.0.worker.move_threads(id, to)?;
            known.remove(&id);
            if let Some(path) = held.checkouts.remove(&id) {
                held.checkouts.entry(to).or_insert(path);
                self.0
                    .worker
                    .set_setting(repos::CHECKOUTS, &held.checkouts)?;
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

    pub async fn open(&self, threads_at_once: Option<usize>) -> (Session, mpsc::Receiver<Report>) {
        self.looks_at_its_hardware().await;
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
        self.0.linked.notify_waiters();
        log_error(
            "couldn't tell other devices what they missed",
            self.0.worker.try_letters_now(),
        );
        let (answers, given) = mpsc::channel(MOST_ANSWERS);
        let session = Session {
            desk: self.clone(),
            out: out.clone(),
            answers,
            watched: watched.clone(),
        };
        let desk = self.clone();
        let from = Sources {
            updates: self.0.worker.updates(),
            extra: self.0.reports.subscribe(),
            answers: given,
            threads_at_once,
        };
        let (handing_over, gateway) = (self.clone(), out.clone());
        tokio::spawn(async move {
            tokio::join!(
                handing_over.hand_over_usage(gateway.clone()),
                handing_over.hand_over_mismatches(gateway.clone()),
                handing_over.hand_over_load(gateway),
            )
        });
        tokio::spawn(async move {
            if let Err(error) = desk.forward(&out, &watched, from).await {
                meh_telemetry::report!(error, "stopped reporting to a gateway");
            }
        });
        (session, received)
    }

    async fn forward(
        &self,
        out: &mpsc::Sender<Report>,
        watched: &Mutex<HashSet<ThreadId>>,
        Sources {
            mut updates,
            mut extra,
            mut answers,
            threads_at_once,
        }: Sources,
    ) -> Result<(), String> {
        let (mut say_hello, mut after_it) = (true, AfterIt::default());
        let mut said_last: Option<tokio::time::Instant> = None;
        loop {
            if std::mem::take(&mut say_hello) {
                if let Some(last) = said_last {
                    let sources = (&mut extra, &mut answers);
                    if !pauses(last + BETWEEN_HELLOS, out, sources, &mut after_it).await {
                        return Ok(());
                    }
                    updates = updates.resubscribe();
                }
                after_it.adds_all(&mut extra);
                let hello = self.hello(threads_at_once)?;
                let (load, models, quotas) = {
                    let held = self.0.held.lock().unwrap();
                    let is_there =
                        |id: &ProfileId| !held.has_heard_the_state || held.state.has_profile(*id);
                    let quotas = self.0.worker.quotas_of(is_there);
                    (held.load.clone(), held.models.clone(), quotas)
                };
                let load = load.map(|load| Report::Load { load });
                let models = models.map(|models| Report::Models { models });
                let quotas = quotas.into_iter();
                let quotas = quotas.map(|(profile, readings)| Report::Quota { profile, readings });
                let hello = hello.into_iter().chain(load).chain(models).chain(quotas);
                for report in hello.chain(after_it.take()) {
                    if out.send(report).await.is_err() {
                        return Ok(());
                    }
                }
                said_last = Some(tokio::time::Instant::now());
            }
            let reports = tokio::select! {
                biased;
                () = out.closed() => return Ok(()),
                Some(answer) = answers.recv() => {
                    let (mut reports, mut fell_behind) = self.what_happened(&mut updates, watched);
                    for _ in 0..extra.len() {
                        match extra.try_recv() {
                            Ok(report) => reports.push(report),
                            Err(broadcast::error::TryRecvError::Lagged(_)) => fell_behind = true,
                            Err(_) => break,
                        }
                    }
                    say_hello = fell_behind;
                    match fell_behind {
                        true => after_it.answers.push(answer),
                        false => reports.push(answer),
                    }
                    reports
                }
                update = updates.recv() => match update {
                    Ok(update) => self.describe(update, watched),
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                report = extra.recv() => match report {
                    Ok(report) => {
                        let (mut reports, fell_behind) = self.what_happened(&mut updates, watched);
                        say_hello = fell_behind;
                        match fell_behind {
                            true => after_it.adds(report),
                            false => reports.push(report),
                        }
                        reports
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
            };
            for report in reports {
                if out.send(report).await.is_err() {
                    return Ok(());
                }
            }
        }
    }

    fn what_happened(
        &self,
        updates: &mut broadcast::Receiver<Update>,
        watched: &Mutex<HashSet<ThreadId>>,
    ) -> (Vec<Report>, bool) {
        let mut reports = vec![];
        for _ in 0..updates.len() {
            match updates.try_recv() {
                Ok(update) => reports.extend(self.describe(update, watched)),
                Err(broadcast::error::TryRecvError::Lagged(_)) => return (reports, true),
                Err(_) => break,
            }
        }
        (reports, false)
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
                if event.kind.is_a_measurement() {
                    let event = watching(thread).then_some(Report::Event { thread, event });
                    return event.into_iter().collect();
                }
                let mut reports = vec![Report::Thread {
                    thread,
                    project,
                    summary,
                }];
                let has_trail = ends_a_turn(&event.kind).then(|| self.0.worker.trail(thread));
                let trail = has_trail.and_then(Result::ok).map(Box::new);
                reports.extend(trail.map(|trail| Report::Trail { thread, trail }));
                if watching(thread) {
                    reports.push(Report::Event { thread, event });
                }
                reports
            }
            Update::Summary {
                thread,
                project,
                summary,
            } => vec![Report::Thread {
                thread,
                project,
                summary,
            }],
            Update::Live { thread, live } if watching(thread) => {
                vec![Report::Live { thread, live }]
            }
            Update::Live { .. } => vec![],
            Update::Quota { profile, readings } => {
                vec![Report::Quota { profile, readings }]
            }
            Update::SignIn { .. }
            | Update::NeedsTitle { .. }
            | Update::BranchNamed { .. }
            | Update::SetupsChanged => vec![],
            Update::Gone { thread } => vec![Report::ThreadGone { thread }],
            Update::CommitsCounted => vec![],
        }
    }

    fn places_of_the_agents(&self) -> Places {
        let held = self.0.held.lock().unwrap();
        let own = held.places.iter();
        let own = own.filter_map(|place| Some((place.harness, place.folder.clone()?)));
        Places::of_the_agents(&self.0.user, own, &held.checkouts)
    }

    fn folders_of_the_person(&self) -> BTreeSet<PathBuf> {
        let held = self.0.held.lock().unwrap();
        held.described.folders_of_the_person()
    }

    fn known_folders(&self) -> Result<KnownFolders, String> {
        let own = self.0.home.repositories();
        Ok(KnownFolders {
            guard: Guard::of(&self.0.user),
            user: self.0.user.clone(),
            clones: self.clones_folder()?,
            own,
            places: self.places_of_the_agents(),
        })
    }

    fn known_repositories(&self) -> Result<Vec<FoundRepository>, String> {
        let mut all = self.known_folders()?.look();
        let held = self.0.held.lock().unwrap();
        for known in all.iter_mut().filter(|known| known.is_guarded) {
            let is_there = |path: &PathBuf| Path::new(&known.repository.path).starts_with(path);
            let mut its = held.checkouts.iter().filter(|(_, path)| is_there(path));
            let project = its.find_map(|(id, _)| held.state.projects.get(id));
            known.repository.remote = project.and_then(|project| project.remote.clone());
        }
        for known in &mut all {
            let mut its = held.checkouts.iter();
            let its = its.find(|(id, path)| {
                **path == Path::new(&known.repository.path) && held.state.projects.contains_key(id)
            });
            known.repository.used_for = its.map(|(id, _)| *id);
        }
        Ok(all.into_iter().map(|known| known.repository).collect())
    }

    fn look_for(&self, missing: &[(ProjectId, String)]) -> Result<(), String> {
        for found in self.known_folders()?.look() {
            let FoundRepository { path, remote, .. } = found.repository;
            let Some(remote) = remote else { continue };
            for (project, its) in missing {
                if shared::same_remote(&remote, its) {
                    self.add_checkout(*project, PathBuf::from(&path))?;
                }
            }
        }
        Ok(())
    }

    fn may_run(&self, project: &Project) -> Result<(), String> {
        let held = self.0.held.lock().unwrap();
        let own = held.state.devices.get(&self.0.own);
        place::may_run(own.ok_or("this device was removed")?, project)
    }

    pub async fn start(
        &self,
        mut start: StartThread,
        from: Option<Commits>,
        parcel: Option<Parcel>,
        device: Option<DeviceId>,
    ) -> Result<ThreadId, Failure> {
        let only = self.0.worker.only_start(start.id).await;
        if self.0.worker.has_begun(start.id)? {
            return Ok(start.id);
        }
        let state = self.state();
        let project = state
            .projects
            .get(&start.project)
            .ok_or("no such project")?;
        for (by, note) in &start.notes {
            may_note(&Notes::new(), by, note)?;
        }
        let profile = state.profile(start.profile)?;
        if let Some(group) = &profile.group
            && !shares(&project.group, &profile.group)
        {
            return Err(format!("{} is only for {group} projects", profile.name).into());
        }
        self.may_run(project)?;
        let habitat = start.habitat.ok_or(NOBODY_SAID_WHERE)?;
        could_be_in(habitat, project)?;
        if let Some(harness) = self.0.catalog.harness(start.profile)
            && self.0.catalog.agents().is_some()
        {
            self.use_agent(harness, true);
        }
        search_path::to_start(start.id).await;
        let is_chat = project.is_for_chats;
        let is_folder = project.is_folder;
        let _its_repo_stays = self.0.repos_stay.read().await;
        let worker = &self.0.worker;
        let parent = start.parent.map(|parent| {
            let local = worker.local(parent)?;
            let habitat = worker.habitat_of(parent, &local);
            Ok::<_, WorkerError>((local, habitat))
        });
        let repo = match &parent {
            Some(Ok((parent, _))) if is_chat => parent.repo.clone(),
            _ if is_chat => self.start_chat(start.id).await?,
            _ => self.repo_for(start.project, start.parent).await?,
        };
        let is_sandboxed = match &parent {
            Some(Ok((parent, _))) => matches!(parent.lives_in, LivesIn::Sandbox(_)),
            _ => habitat == HabitatKind::Sandbox,
        };
        let at = repo.clone();
        let from = if is_folder {
            String::new()
        } else {
            match (parent, from) {
                (Some(Ok((_, habitat))), _) => habitat.comes_back_at().await.map_err(say)?,
                (Some(Err(_)), Some(commits)) => {
                    let commit = commits.commit.clone();
                    let passage = self.passage(&at, Toward::Fetching).await;
                    let receive =
                        move || repository::receive(&at, &commits, None, passage.as_ref());
                    meh_telemetry::blocking(receive)
                        .await
                        .map_err(say)?
                        .map_err(say)?;
                    commit
                }
                (Some(Err(error)), None) => return Err(say(error).into()),
                (None, _) => {
                    let passage = self.passage(&at, Toward::Fetching).await;
                    meh_telemetry::blocking(move || repository::start_point(&at, passage.as_ref()))
                        .await
                        .map_err(say)?
                        .map_err(say)?
                }
            }
        };
        let root = match (is_folder, is_chat) {
            (true, _) => PathBuf::new(),
            (false, true) => self.0.home.chats(),
            (false, false) => self.0.home.worktrees().join(habitat::slug(&project.name)),
        };
        if !is_folder {
            std::fs::create_dir_all(&root).map_err(say)?;
        }
        let sandbox = match is_sandboxed {
            false => None,
            true => Some(self.new_sandbox(start.id, start.profile, &repo).await?),
        };
        if let Some(parcel) = &parcel {
            let can_see = CanSee::of_one(sandbox.is_some());
            let links = self.receive((start.id, can_see), parcel).await?;
            start.content.splice(0..0, links);
        }
        let setup = match is_folder {
            true => meh_link::shared::Setup::default(),
            false => project.setup.clone(),
        };
        let new = NewThread {
            sandbox,
            id: start.id,
            title: start.title,
            project: start.project,
            profile: start.profile,
            choice: start.choice,
            repo,
            is_chat,
            is_folder,
            root,
            from,
            parent: start.parent,
            sender: start.sender,
            message: start.message,
            content: start.content,
            device,
            setup,
            notes: start.notes,
        };
        let thread = self.0.worker.create_alone(new, &only).await?;
        self.knows_the_branch_of(thread);
        Ok(thread)
    }

    async fn starts(
        &self,
        asked: order::Start,
        device: Option<DeviceId>,
    ) -> Result<ThreadId, Failure> {
        if let Some(extension) = &asked.extension {
            self.works_here(extension).await?;
        }
        self.start(*asked.start, asked.from, asked.parcel, device)
            .await
    }

    async fn new_sandbox(
        &self,
        thread: ThreadId,
        profile: ProfileId,
        repo: &Path,
    ) -> Result<NewSandbox, String> {
        self.gets_to_its_models(profile)?;
        let can = self.0.runtime.can_make_rooms().await;
        can.map_err(|its| its.why)?;
        let home = &self.0.home;
        Ok(NewSandbox {
            room: Room::of(&home.rooms(), thread),
            stores: home.stores(),
            passage: self.passage(repo, Toward::Fetching).await,
        })
    }

    async fn start_chat(&self, thread: ThreadId) -> Result<PathBuf, String> {
        let repo = self.0.home.chat_repositories().join(thread.to_string());
        let at = repo.clone();
        let started = meh_telemetry::blocking(move || habitat::start_chat(&at)).await;
        started.map_err(say)?.map_err(say)?;
        Ok(repo)
    }

    pub fn info(&self) -> WorkerInfo {
        self.0.held.lock().unwrap().info.clone()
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

    async fn looks_at_its_hardware(&self) {
        if let Some(asks) = self.looks(None).await {
            let answer = tokio::spawn(self.clone().asks_nvidia(asks));
            let _ = tokio::time::timeout(HELLO_WAITS, answer).await;
        }
    }

    async fn asks_nvidia(self, mut asks: Asks) {
        while let Some(again) = self.looks(Some(asks.answer().await)).await {
            asks = again;
        }
    }

    async fn looks(&self, heard: Option<Heard>) -> Option<Asks> {
        let desk = self.clone();
        let looked = meh_telemetry::blocking(move || {
            let mut finder = desk.0.finder.lock().unwrap();
            match heard {
                Some(heard) => finder.hears(heard),
                None => finder.doubts_what_it_didnt_find(),
            }
            let hardware = finder.look();
            desk.set_info(|info| {
                info.tags = tags::automatic(&hardware);
                info.hardware = Some(hardware);
            });
            finder.asks()
        });
        log_error("couldn't look at the hardware", looked.await)?
    }

    pub(crate) fn set_state(&self, state: State) {
        let mut held = self.0.held.lock().unwrap();
        if let Some(own) = state.devices.get(&self.0.own) {
            self.0.worker.set_name(own.name.clone());
            let set = self.0.worker.set_most_turns(own.most_turns);
            log_error("couldn't save how many turns run at once", set);
        }
        let set = self.0.worker.set_advanced(state.advanced);
        log_error("couldn't save the advanced settings", set);
        state.apply_to_reports();
        if (&state.diagnostics, state.install) != (&held.state.diagnostics, held.state.install) {
            let saved = meh_link::reporting::save(&self.0.home.0, &state);
            log_error("couldn't save the diagnostics setting", saved);
        }
        let (off, gone) = self.profiles_off(&state, &held);
        self.catalog().forget_keys(&gone);
        self.forgets_sign_ins_of_another_company(&held, &state);
        let mut known = held.known_profiles.clone();
        known.retain(|id, _| !held.listed_profiles.contains(id));
        held.listed_profiles = state.profiles.keys().copied().collect();
        known.extend(state.profiles.clone().into_known());
        if known != held.known_profiles {
            let saved = self.0.worker.set_setting(KNOWN_PROFILES, &known);
            log_error("couldn't save which profiles there are", saved);
            held.known_profiles = known;
        }
        self.0.worker.agents_are_off(off);
        self.follow_skills(&state);
        self.0.here.forget_whats_off(&state);
        let github_is_off = state.github_is_off();
        let fixes_itself = state.fixes_pull_requests();
        let set = self.0.worker.set_fixes_itself(fixes_itself);
        log_error("couldn't save if pull requests are fixed", set);
        let fixes_itself = Some(fixes_itself);
        let own = self.own();
        if state.uses_sandboxes_on(own) && !held.state.uses_sandboxes_on(own) {
            self.0.began_to_use_sandboxes.notify_one();
        }
        held.described = self.described(&state);
        self.catalog().hears_of_agents(held.described.clone());
        self.makes_places_for_added_agents(&mut held);
        held.state = state;
        held.has_heard_the_state = true;
        let moved = log_error(
            "couldn't follow where projects went",
            self.follow_projects(&mut held),
        );
        self.takes_sign_ins_for_sandboxes(&mut held);
        self.forgets_sign_ins_for_sandboxes(&held);
        self.match_up(&mut held);
        self.0.agents.notify_one();
        self.0
            .github_is_off
            .send_if_modified(|is_off| std::mem::replace(is_off, github_is_off) != github_is_off);
        self.0
            .fixes_itself
            .send_if_modified(|its| std::mem::replace(its, fixes_itself) != fixes_itself);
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
        let servers = self.all_on_this_device();
        self.0.connectors.keep_only(&servers);
        self.0.proxy.end_replaced_extensions(self);
        self.0.here.changed.notify_one();
        self.tell_connectors();
        self.describe_what_was_saved();
        if missing.is_empty() {
            return;
        }
        let desk = self.clone();
        meh_telemetry::blocking(move || {
            log_error(
                "couldn't look for missing projects",
                desk.look_for(&missing),
            )
        });
    }

    fn profiles_off(
        &self,
        state: &State,
        held: &Held,
    ) -> (BTreeSet<ProfileId>, BTreeSet<ProfileId>) {
        let mut all = self.0.worker.profiles_in_use();
        all.extend(held.known_profiles.keys());
        all.extend(state.profiles.keys());
        let mut gone = all.clone();
        gone.retain(|id| match held.known_profiles.get(id) {
            _ if state.has_profile(*id) || held.known_profiles.is_from_later(id) => false,
            Some(its) => its.account.is_shared() || held.listed_profiles.contains(id),
            None => self.0.worker.agent_is_off(*id),
        });
        all.retain(|id| gone.contains(id) || !state.is_on(*id));
        (all, gone)
    }

    async fn asked_of_thread(
        &self,
        thread: ThreadId,
        what: ForThread,
        device: Option<DeviceId>,
    ) -> Answer {
        match what {
            ForThread::ThreadCommand(command) => {
                answer(command, |command| self.command(thread, command, device)).await
            }
            ForThread::Panels(panels) => {
                answer(panels, async |_| fine(panels::tabs(self, thread).await)).await
            }
            ForThread::Panel(panel) => {
                answer(panel, async |for_thread::Panel { panel, action, at }| {
                    panels::act(self, (thread, device), &panel, action, at).await
                })
                .await
            }
            ForThread::App(app) => {
                answer(app, async |app| {
                    let at = (app.seq, app.index);
                    let proxy = &self.0.proxy;
                    proxy
                        .app(self, thread, at, &app.method, app.params, device)
                        .await
                })
                .await
            }
            ForThread::Fetch(fetch) => {
                answer(fetch, async |its| {
                    self.may_open(thread, &format!("http://localhost:{}/", its.fetch.port))
                        .await?;
                    let host = self.0.runtime.leads_in(thread);
                    let host = host.ok_or("its dev server isn't running")?;
                    let fetched = preview::fetch(host, its.fetch).await?;
                    fine(match self.0.worker.is_sandboxed(thread) {
                        Ok(false) => fetched,
                        _ => preview::only_leading_out(fetched),
                    })
                })
                .await
            }
            ForThread::LookInFolder(look) => {
                answer(look, |its| self.look_in_folder(thread, its.look)).await
            }
            ForThread::SayTried(said) => answer(said, async |_| fine(())).await,
            ForThread::WatchFolder(watch) => {
                answer(watch, |its| self.watch_folder(thread, its.watched)).await
            }
            ForThread::SeeScreens(see) => {
                answer(see, async |see| {
                    self.0.runtime.see_screens(thread, see.after).await
                })
                .await
            }
            ForThread::DrewScreen(its) => {
                answer(its, async |its| {
                    self.0
                        .runtime
                        .drew_screen(thread, &its.by, &its.id, its.drew)
                        .await
                })
                .await
            }
            ForThread::UseScreen(used) => {
                answer(used, async |used| {
                    self.0
                        .runtime
                        .use_screen(thread, &used.by, &used.id, used.inputs, used.in_turn)
                        .await
                })
                .await
            }
        }
    }

    fn isnt_on_trial(&self) -> Result<(), Failure> {
        let why = "this device is being updated. Try again in a few minutes";
        match trial::is_on(self.home()) {
            true => Err(Failure::new(FailureKind::NotYet, why)),
            false => Ok(()),
        }
    }

    async fn once_expired(
        &self,
        thread: ThreadId,
        expires: impl Future<Output = Result<(), WorkerError>>,
    ) -> Result<PutAway, Failure> {
        self.isnt_on_trial()?;
        expires.await?;
        self.0.proxy.forget(self, thread);
        self.measures_soon();
        Ok(PutAway {
            expired_at_ms: self.0.worker.summary(thread)?.expired_at_ms,
            ..PutAway::default()
        })
    }

    fn has_deleted(&self, thread: ThreadId) {
        self.0.proxy.forget(self, thread);
        self.measures_soon();
    }

    async fn command(
        &self,
        thread: ThreadId,
        command: ThreadCommand,
        device: Option<DeviceId>,
    ) -> Result<Option<PutAway>, Failure> {
        let worker = &self.0.worker;
        let done = match command {
            ThreadCommand::Send {
                id,
                content,
                from,
                seen,
                saw,
            } => {
                let state = self.state();
                if !self.runs_threads(&state) && !worker.knows(thread, id)? {
                    let name = state.devices.get(&self.0.own).map(|own| own.name.as_str());
                    let name = name.unwrap_or("this device");
                    return Err(format!(
                        "{name} doesn't run threads any more. You can change that in Settings, under Devices"
                    )
                    .into());
                }
                let said = Said {
                    id,
                    content,
                    device,
                    from,
                    seen: seen.map(|upto| HadSeen {
                        upto,
                        messages: saw,
                    }),
                };
                worker.hear(thread, said).await?;
                if device.is_none() {
                    return Ok(Some(PutAway {
                        waits_for_you: worker.summary(thread)?.waits_for_you,
                        ..PutAway::default()
                    }));
                }
                Ok(())
            }
            ThreadCommand::Edit {
                message,
                content,
                edit,
            } => worker.edit(thread, message, content, edit).await,
            ThreadCommand::Remove { message } => worker.remove(thread, message).await,
            ThreadCommand::BeginEdit { message, edit } => {
                worker.begin_edit(thread, message, edit).await
            }
            ThreadCommand::LeaveEdit { message, edit } => {
                worker.leave_edit(thread, message, edit).await
            }
            ThreadCommand::SendPaused { message } => worker.send_paused(thread, message).await,
            ThreadCommand::Move { message, before } => {
                worker.move_before(thread, message, before).await
            }
            ThreadCommand::CancelWait { wait } => worker.cancel_wait(thread, wait).await,
            ThreadCommand::StopTask { task } => worker.stop_task(thread, task).await,
            ThreadCommand::Stop if device.is_none() => worker.stop_turn_for_a_thread(thread).await,
            ThreadCommand::Stop => worker.stop_turn(thread).await,
            ThreadCommand::InterruptTurn {
                messages,
                keeps_what_runs,
            } => worker.interrupt(thread, messages, keeps_what_runs).await,
            ThreadCommand::Answer { question, answer } => {
                self.answer_question(thread, question, answer, device)
                    .await?;
                Ok(())
            }
            ThreadCommand::DismissQuestion { question } => {
                worker.dismiss_question(thread, question).await
            }
            ThreadCommand::GiveSecret { request, value } => {
                let person = device.unwrap_or(self.own());
                worker.give_secret(thread, request, value, person).await
            }
            ThreadCommand::AnswerAsThread {
                question,
                answer,
                from,
            } => {
                let own = self.own();
                worker
                    .answer_as_thread(thread, question, answer, own, from)
                    .await?;
                return Ok(Some(PutAway {
                    waits_for_you: worker.summary(thread)?.waits_for_you,
                    ..PutAway::default()
                }));
            }
            ThreadCommand::Suggestion { suggestion, act } => {
                self.act_on_suggestion(thread, suggestion, act, device)
                    .await?;
                Ok(())
            }
            ThreadCommand::Choose { choice } => worker.choose(thread, choice).await,
            ThreadCommand::Rename { title } => worker.rename(thread, title).await,
            ThreadCommand::RenameAsThread { title, .. } => {
                worker.rename_as_thread(thread, title).await
            }
            ThreadCommand::DontResume { until_ms } => worker.dont_resume(thread, until_ms).await,
            ThreadCommand::Pin { pinned } => worker.pin(thread, pinned).await,
            ThreadCommand::Read { upto } => worker.read(thread, upto).await,
            ThreadCommand::Unread => worker.unread(thread).await,
            ThreadCommand::Archive => self.archive(thread, Archived::ByHand).await,
            ThreadCommand::ArchiveAsThread { from } => {
                worker.archive_as_thread(thread, from).await?;
                self.0.proxy.forget(self, thread);
                Ok(())
            }
            ThreadCommand::Expire { archived_at_ms } => {
                let expires = worker.expire(thread, archived_at_ms);
                return self.once_expired(thread, expires).await.map(Some);
            }
            ThreadCommand::ExpireByItself {
                archived_at_ms,
                last_active_ms,
            } => {
                let seen = AsArchived {
                    archived_at_ms,
                    last_active_ms,
                };
                let expires = worker.expire_by_itself(thread, seen);
                return self.once_expired(thread, expires).await.map(Some);
            }
            ThreadCommand::Restore => worker.restore(thread).await,
            ThreadCommand::Keep => self.keep(thread),
            ThreadCommand::LetRun { mark } => {
                self.let_run(thread, &mark, device).await?;
                Ok(())
            }
            ThreadCommand::StopTrying => self.stop_trying(thread).await,
            ThreadCommand::Note { by, note } => {
                let summary = worker.summary(thread)?;
                may_note(&summary.notes, &by, &note)?;
                match (ThreadCommand::Note { by, note }).changes(&summary) {
                    Some(noted) => worker.record(thread, noted).await,
                    None => Ok(()),
                }
            }
            ThreadCommand::Delete => match worker.delete(thread).await {
                Err(_) if worker.summary(thread).is_err() => {
                    self.report(Report::ThreadGone { thread });
                    Ok(())
                }
                Ok(()) => {
                    self.has_deleted(thread);
                    Ok(())
                }
                failed => failed,
            },
            ThreadCommand::DeleteByItself {
                expired_at_ms,
                last_active_ms,
            } => {
                self.isnt_on_trial()?;
                let seen = AsExpired {
                    expired_at_ms,
                    last_active_ms,
                };
                worker.delete_by_itself(thread, seen).await?;
                self.has_deleted(thread);
                Ok(())
            }
        };
        done?;
        Ok(None)
    }

    pub async fn archive(&self, thread: ThreadId, why: Archived) -> Result<(), WorkerError> {
        self.0.worker.archive(thread, why).await?;
        self.0.proxy.forget(self, thread);
        let mut above = vec![thread];
        while !above.is_empty() {
            let below = self.0.worker.look_up(|reads| reads.just_below(&above))?;
            let open = below.iter().filter(|its| its.is_open);
            let archived = self.each_of(open.map(|its| its.id), |desk, child| async move {
                desk.0.worker.archive(child, Archived::WithParent).await?;
                desk.0.proxy.forget(&desk, child);
                Ok::<_, WorkerError>(())
            });
            archived.await.into_iter().collect::<Result<(), _>>()?;
            above = below.into_iter().map(|its| its.id).collect();
        }
        Ok(())
    }

    async fn each_of<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        threads: impl IntoIterator<Item = ThreadId>,
        work: impl Fn(Self, ThreadId) -> F,
    ) -> Vec<T> {
        let room = Arc::new(Semaphore::new(THREADS_AT_ONCE));
        let mut working = JoinSet::new();
        for (at, thread) in threads.into_iter().enumerate() {
            let (room, work) = (room.clone(), work(self.clone(), thread));
            let work = async move {
                let _room = room.acquire().await;
                (at, work.await)
            };
            working.spawn(work.in_current_span());
        }
        let mut done = working.join_all().await;
        done.sort_unstable_by_key(|(at, _)| *at);
        done.into_iter().map(|(_, done)| done).collect()
    }

    pub fn family(&self, thread: ThreadId) -> Result<Vec<ThreadId>, WorkerError> {
        let (mut family, mut above) = (vec![], vec![thread]);
        while !above.is_empty() {
            let below = self.0.worker.look_up(|reads| reads.just_below(&above))?;
            above = below.into_iter().map(|its| its.id).collect();
            family.extend_from_slice(&above);
        }
        Ok(family)
    }

    async fn own_command(&self, command: WorkerCommand) -> Answer {
        let updates = &self.0.updates;
        match command {
            WorkerCommand::KnownRepositories(known) => {
                let desk = self.clone();
                let looking = meh_telemetry::blocking(move || desk.known_repositories());
                answer(known, async |_| looking.await.map_err(say)?).await
            }
            WorkerCommand::KnownCloneFolders(known) => {
                answer(known, |_| self.clone_folders()).await
            }
            WorkerCommand::CloneTo(clone) => {
                answer(clone, |its| self.clone_to(its.folder, its.move_repos)).await
            }
            WorkerCommand::LookForNew(look) => {
                answer(look, async |its| self.look_for_new(&its.path).await).await
            }
            WorkerCommand::Checkout(checkout) => {
                answer(checkout, |its| self.use_checkout(its.project, its.path)).await
            }
            WorkerCommand::UseFolder(its) => {
                answer(its, |its| {
                    self.use_folder(its.project, its.path, its.move_repo)
                })
                .await
            }
            WorkerCommand::FindAccounts(find) => {
                answer(find, async |_| fine(self.look_for_accounts().await.into())).await
            }
            WorkerCommand::FindServers(find) => {
                answer(find, async |_| {
                    let found = self.found_servers().await?.into_iter();
                    fine(found.map(|found| found.is).collect())
                })
                .await
            }
            WorkerCommand::UseAgent(agent) => answer_now(agent, |its| {
                match (its.on, its.again) {
                    (false, _) => self.lets_go_of(its.harness),
                    (true, true) => self.tries_agent_again(its.harness),
                    (true, false) => {
                        let desk = self.clone();
                        tokio::spawn(async move { desk.need_agent(its.harness).await });
                    }
                }
                fine(())
            }),
            WorkerCommand::UpdateAgent(update) => {
                answer_now(update, |its| self.0.catalog.update(its.harness))
            }
            WorkerCommand::Models(models) => answer(models, |its| self.models(its.profile)).await,
            WorkerCommand::Skills(skills) => answer(skills, |its| self.list_skills(its)).await,
            WorkerCommand::ReadGuide(read) => {
                answer(read, |its| self.read_guide(its.project)).await
            }
            WorkerCommand::ReadGuidePart(read) => {
                answer(read, |its| self.read_guide_part(its)).await
            }
            WorkerCommand::ReadGuideFile(read) => {
                answer(read, |its| self.read_guide_file(its)).await
            }
            WorkerCommand::SetKey(set) => {
                answer(set, async |its| {
                    self.try_key(its.harness, its.key.0.trim()).await
                })
                .await
            }
            WorkerCommand::UseAgentPlatform(platform) => {
                answer(platform, |its| {
                    self.try_agent_platform(Cloud {
                        project: its.project,
                        location: its.location,
                    })
                })
                .await
            }
            WorkerCommand::BeginAgentSignIn(begin) => {
                answer(begin, |its| self.begin_agent_sign_in(its)).await
            }
            WorkerCommand::WhoSignedIn(who) => {
                answer(who, async |its| self.who_signed_in(its.id).await).await
            }
            WorkerCommand::CouldHost(could) => {
                answer_now(could, |_| moving::could_host(self.home(), self.0.own))
            }
            WorkerCommand::CanReach(can) => {
                answer(can, async |its| {
                    fine(meh_link::client::can_reach(&its.addresses).await)
                })
                .await
            }
            WorkerCommand::LookForUpdate(look) => {
                answer(look, async |_| {
                    let version = updates.look_now().await?;
                    fine(version.map(|version| version.to_string()))
                })
                .await
            }
            WorkerCommand::Update(update) => answer_now(update, |_| updates.now()),
            WorkerCommand::TakeBuild(take) => {
                answer_now(take, |its| updates.take_build(self.home(), its.build))
            }
            WorkerCommand::TakePart(take) => {
                answer(take, async |its| {
                    let part = match its.packed {
                        true => unpack(&its.bytes.0).map_err(say)?,
                        false => its.bytes.0,
                    };
                    updates.take_part(its.at, &part).await
                })
                .await
            }
            WorkerCommand::DebugReport(report) => {
                answer(report, async |_| {
                    fine(doctor::diagnose(self.home()).await.report)
                })
                .await
            }
            WorkerCommand::Diagnose(diagnose) => {
                answer(diagnose, async |_| {
                    fine(doctor::diagnose(self.home()).await)
                })
                .await
            }
            WorkerCommand::CheckExtension(check) => {
                answer(check, async |its| {
                    let desk = self.clone();
                    let checks = async move {
                        desk.check_extension(&its.extension, true).await;
                        desk.extension_there(&its.extension)
                    };
                    fine(tokio::spawn(checks.in_current_span()).await.map_err(say)?)
                })
                .await
            }
            WorkerCommand::Terminal(terminal) => {
                answer(terminal, |its| self.terminal(its.terminal, its.action)).await
            }
        }
    }

    async fn clone_folders(&self) -> Result<CloneFolders, String> {
        let own = clones::shown(&self.0.home.repositories(), &self.0.user);
        let known = self.known_folders()?;
        let found = meh_telemetry::blocking(move || known.for_clones());
        let found = found.await.map_err(say)?;
        Ok(CloneFolders { own, found })
    }

    async fn use_checkout(&self, project: ProjectId, path: String) -> Result<(), String> {
        let user = self.0.user.clone();
        if self.is_folder(project) {
            let folder = clones::read(&path, &user)?;
            if !folder.is_dir() {
                return Err(format!("{} isn't a folder", clones::shown(&folder, &user)));
            }
            return self.set_checkout(project, folder);
        }
        let top = meh_telemetry::blocking(move || repository_at(&path, &user));
        let top = top.await.map_err(say)?.map_err(say)?;
        self.set_checkout(project, top)
    }

    async fn look_at_folder(&self, path: String) -> Result<SeenFolder, Failure> {
        let user = self.0.user.clone();
        if let Ok(read) = clones::read(&path, &user)
            && let Some((id, name)) = self.uses_folder(&read)
        {
            return Ok(SeenFolder {
                path: read.display().to_string(),
                repository: KnownProject {
                    name,
                    remote: None,
                    is_for_chats: false,
                    is_folder: true,
                },
                used_for: Some(id),
            });
        }
        let looking = meh_telemetry::blocking(move || {
            let top = repository_at(&path, &user)?;
            let remote = repository::remote(&top);
            Ok::<_, Failure>((top, remote))
        });
        let (top, remote) = looking.await.map_err(say)??;
        self.refuse_files_without_a_commit(&top).await?;
        let name = top.file_name().unwrap_or(top.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let held = self.0.held.lock().unwrap();
        let is_live = |id: &ProjectId| held.state.projects.contains_key(id);
        let mut checkouts = held.checkouts.iter();
        let used_for = checkouts.find(|(id, path)| **path == top && is_live(id));
        Ok(SeenFolder {
            path: top.display().to_string(),
            repository: KnownProject {
                name,
                remote,
                is_for_chats: false,
                is_folder: false,
            },
            used_for: used_for.map(|(id, _)| *id),
        })
    }

    pub fn proxy(&self) -> &Proxy {
        &self.0.proxy
    }

    fn show_screen(&self, asked: FollowScreen, to: String) -> Result<(), String> {
        let runtime = self.runtime_arc();
        if !runtime.has_screen(asked.thread, &asked.by, &asked.id) {
            return Err("that closed".to_owned());
        }
        let way = self.way().ok_or(NO_GATEWAY)?;
        tokio::spawn(async move {
            let Ok(Followed { body, _sending }) = runtime
                .follow_screen(asked.thread, &asked.by, &asked.id, asked.takes())
                .await
            else {
                return;
            };
            way.hand_on_live(&to, body).await;
        });
        Ok(())
    }

    pub fn needs_node(&self) -> bool {
        let tried = self.0.trials.all_serving();
        let runs_an_adapter = || self.used_agents().into_iter().any(has_an_adapter);
        !tried.is_empty()
            || !self.extensions(&self.state()).is_empty()
            || runs_an_adapter()
            || self.has_commands_that_need_node()
    }

    pub fn connectors(&self) -> &Connectors {
        &self.0.connectors
    }

    pub fn servers(&self, thread: ThreadId) -> Vec<Serving> {
        let Ok(project) = self.0.worker.project(thread) else {
            return vec![];
        };
        let state = self.state();
        let extensions = self.extensions(&state);
        let mut all = connectors::serving(&state, project, extensions, self.tried(thread));
        if self.0.worker.is_sandboxed(thread).unwrap_or(true) {
            all.retain(Serving::keeps_secrets_from_its_thread);
        }
        all
    }

    pub fn serves_as(&self, thread: ThreadId, at: &At) -> Option<Serving> {
        let mut servers = self.servers(thread).into_iter();
        servers.find(|serving| at.is(serving))
    }

    pub fn serves(&self, thread: ThreadId, serving: &Serving) -> bool {
        self.servers(thread).contains(serving)
    }

    fn all_on_this_device(&self) -> Vec<Serving> {
        let held = self.0.held.lock().unwrap();
        let connectors = held.state.connectors.iter();
        let connectors = connectors.map(|(id, connector)| Serving::connector(*id, connector));
        let extensions = self.extensions(&held.state);
        let tried = self.0.trials.all_serving();
        connectors
            .filter(|serving| !serving.is_a_service())
            .chain(extensions)
            .chain(tried)
            .collect()
    }

    pub fn tell_connectors(&self) {
        let used = self.0.connectors.used(&self.all_on_this_device());
        let heard = self.0.connectors.heard();
        self.set_info(|info| info.connectors = ConnectorsThere { used, heard });
    }

    pub fn hears_of_a_sign_in(&self, connector: ConnectorId) -> Hears {
        let desk = Arc::downgrade(&self.0);
        Arc::new(move |said| {
            if let Some(desk) = desk.upgrade().map(Desk)
                && desk.connectors().hears(connector, said)
            {
                desk.tell_connectors();
            }
        })
    }

    fn describe_what_was_saved(&self) {
        let mut all = self.all_on_this_device();
        all.retain(|serving| self.connectors().has_saved_what_to_describe(serving));
        if all.is_empty() {
            return;
        }
        let lent = self.0.lent.lock().unwrap().lent.clone();
        let hidden = |serving: Serving| {
            let (secrets, token) = secrets_for(&serving, &lent).ok()?;
            let hidden = Hidden::new(secrets.values(), token.as_ref());
            Some((serving, hidden))
        };
        let ready: Vec<_> = all.into_iter().filter_map(hidden).collect();
        if ready.is_empty() {
            return;
        }
        let desk = self.clone();
        meh_telemetry::blocking(move || {
            let mut has_news = false;
            for (serving, hidden) in ready {
                has_news |= desk.connectors().describe_what_was_saved(&serving, &hidden);
            }
            if has_news {
                desk.tell_connectors();
            }
        });
    }

    async fn found_servers(&self) -> Result<Vec<Found>, String> {
        let places = self.places_of_the_agents();
        meh_telemetry::blocking(move || places.look())
            .await
            .map_err(say)
    }

    async fn secrets_of_found(&self, id: &str) -> Result<BTreeMap<String, String>, String> {
        let mut all = self.found_servers().await?.into_iter();
        let found = all.find(|found| found.is.id == id);
        Ok(found.ok_or("it isn't set up there any more")?.secrets.0)
    }

    fn set_up_by_itself(&self, id: ConnectorId, lent: &Lent) -> Result<proxy::Setup, String> {
        let found = self.state().connectors.get(&id).cloned();
        let connector = found.ok_or("that connector was removed")?;
        let serving = Serving::connector(id, &connector);
        let (secrets, token) = secrets_for(&serving, lent)?;
        let folder = match connector.used_in.only_for() {
            Some(project) => {
                let held = self.0.held.lock().unwrap();
                let folder = held.checkouts.get(&project).cloned();
                folder.ok_or("this device doesn't have its project")?
            }
            None => self.0.user.clone(),
        };
        Ok(proxy::Setup {
            serving,
            secrets,
            token,
            signed_in_ms: None,
            folder,
            port: None,
        })
    }

    async fn copy_of_a_skill(&self, asked: order::CopyOfSkill) -> Result<String, Failure> {
        let setup = self.set_up_by_itself(asked.connector, &asked.lent)?;
        self.0.proxy.copy_of_a_skill(self, &setup, &asked).await
    }

    async fn look_at_connector(&self, id: ConnectorId, lent: Lent) -> Result<ConnectorUse, String> {
        let setup = self.set_up_by_itself(id, &lent)?;
        let used = self.0.proxy.look(self, &setup).await;
        self.tell_connectors();
        used
    }

    fn describe_connector(&self, id: ConnectorId) -> Result<ConnectorTools, String> {
        let found = self.state().connectors.get(&id).cloned();
        let connector = found.ok_or("that connector was removed")?;
        let serving = Serving::connector(id, &connector);
        let described = self.connectors().described(&serving);
        described.ok_or_else(|| "nobody has looked at its tools here".into())
    }

    pub fn mcp_servers(&self, thread: ThreadId) -> Vec<String> {
        let all = self
            .servers(thread)
            .into_iter()
            .filter(|serving| !self.lacks_something(serving))
            .map(|its| match its.source {
                Source::Extension { .. } => its.name,
                Source::Connector(_) | Source::Service { .. } => CONNECTORS.to_owned(),
            });
        let mut seen = BTreeSet::new();
        all.filter(|name| seen.insert(name.clone())).collect()
    }

    pub fn mcp_server(&self, thread: ThreadId, at: &At) -> Result<proxy::Setup, Refusal> {
        let name = &at.name;
        let serving = self.serves_as(thread, at).ok_or_else(|| match &at.leads {
            Some(_) => "it was removed or changed since this agent started".to_owned(),
            None if self.0.trials.serves_as(thread, name) => {
                "its program changed, so somebody has to agree to it again beside this \
                     thread"
                    .to_owned()
            }
            None => format!("this project has no server called {name}"),
        })?;
        let (secrets, token, signed_in_ms) = self.lent_for(&serving)?;
        let local = self.0.worker.local(thread).map_err(say)?;
        Ok(proxy::Setup {
            serving,
            secrets,
            token,
            signed_in_ms,
            folder: self.0.worker.habitat_of(thread, &local).runs_in(),
            port: local.port,
        })
    }

    pub fn lent_for(&self, serving: &Serving) -> Result<ForAServer, Refusal> {
        if serving.is_a_service() {
            return Ok(ForAServer::default());
        }
        let lend = self.0.lent.lock().unwrap();
        let (secrets, token) = secrets_for(serving, &lend.lent)?;
        let signed_in_ms = serving.connector_id();
        let signed_in_ms = signed_in_ms.and_then(|id| lend.signed_in_ms.get(&id).copied());
        Ok((secrets, token, signed_in_ms))
    }

    pub fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        let mut environment = self.0.catalog.environment(thread, port);
        environment.extend(search_path::latest());
        environment
    }

    async fn terminal(
        &self,
        id: String,
        action: TerminalAction,
    ) -> Result<Option<TerminalChunk>, String> {
        match action {
            TerminalAction::Read => {
                let Replay { bytes, end, .. } = self
                    .0
                    .runtime
                    .replay_terminal(&id)
                    .await?
                    .ok_or("that terminal has closed")?;
                let at = end - bytes.len() as u64;
                let bytes = Bytes(bytes);
                return Ok(Some(TerminalChunk { at, bytes }));
            }
            TerminalAction::Type { bytes } => self.0.runtime.write_terminal(&id, bytes.0).await?,
            TerminalAction::Resize { rows, columns } => {
                self.0.runtime.resize_terminal(&id, rows, columns);
            }
            TerminalAction::Close => {
                self.0.runtime.close_terminal(&id);
                self.gives_up_a_sign_in(&id);
            }
        }
        Ok(None)
    }
}

fn repository_at(path: &str, user: &Path) -> Result<PathBuf, Failure> {
    let path = match path.strip_prefix("~/") {
        Some(rest) => user.join(rest),
        None => PathBuf::from(path),
    };
    repository::top(&path).map_err(|_| {
        let why = format!("{} isn't a git repository", path.display());
        Failure::new(FailureKind::NotARepository, why)
    })
}

struct Sources {
    updates: broadcast::Receiver<Update>,
    extra: broadcast::Receiver<Report>,
    answers: mpsc::Receiver<Report>,
    threads_at_once: Option<usize>,
}

async fn pauses(
    until: tokio::time::Instant,
    out: &mpsc::Sender<Report>,
    (extra, answers): (
        &mut broadcast::Receiver<Report>,
        &mut mpsc::Receiver<Report>,
    ),
    after_it: &mut AfterIt,
) -> bool {
    loop {
        let has_room = after_it.answers.len() < MOST_ANSWERS;
        tokio::select! {
            biased;
            () = out.closed() => return false,
            () = tokio::time::sleep_until(until) => return true,
            Some(answer) = answers.recv(), if has_room => after_it.answers.push(answer),
            report = extra.recv() => match report {
                Ok(output @ Report::Terminal { .. }) => {
                    if out.send(output).await.is_err() {
                        return false;
                    }
                }
                Ok(report) => after_it.adds(report),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return false,
            },
        }
    }
}

fn is_in_a_hello(report: &Report) -> bool {
    matches!(
        report,
        Report::Thread { .. }
            | Report::ThreadGone { .. }
            | Report::There { .. }
            | Report::Info { .. }
            | Report::Load { .. }
            | Report::Models { .. }
    )
}

#[derive(Default)]
struct AfterIt {
    reports: VecDeque<Report>,
    answers: Vec<Report>,
}

impl AfterIt {
    fn adds(&mut self, report: Report) {
        if is_in_a_hello(&report) {
            return;
        }
        if self.reports.len() == MOST_REPORTS {
            self.reports.pop_front();
        }
        self.reports.push_back(report);
    }

    fn adds_all(&mut self, extra: &mut broadcast::Receiver<Report>) {
        for _ in 0..extra.len() {
            if let Ok(report) = extra.try_recv() {
                self.adds(report);
            }
        }
    }

    fn take(&mut self) -> impl Iterator<Item = Report> + use<> {
        let Self { reports, answers } = std::mem::take(self);
        reports.into_iter().chain(answers)
    }
}

#[derive(Clone)]
pub struct Session {
    desk: Desk,
    out: mpsc::Sender<Report>,
    answers: mpsc::Sender<Report>,
    watched: Arc<Mutex<HashSet<ThreadId>>>,
}

impl Session {
    pub fn was_heard(&self) {
        *self.desk.0.heard.lock().unwrap() = Arc::downgrade(&self.watched);
    }

    pub async fn take(&self, order: Order) {
        let id = order.id;
        let session = self.clone();
        let span = asked(&order);
        let timed = order.traceparent.is_some().then(|| order.what.method());
        let mut work: Pin<Box<dyn Future<Output = Answer> + Send>> = Box::pin(
            async move {
                let began = Instant::now();
                let answer = session.carry_out(order).await;
                if let Some(method) = timed {
                    answered_within(&method, began.elapsed());
                }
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
            let why = "that device's meh needs an update first";
            let failure = Failure::new(FailureKind::TooOld, why);
            self.answer(id, Err(failure)).await;
        }
    }

    async fn answer(&self, order: u64, result: Answer) {
        let after_what_it_changed = Report::Answer { order, result };
        if let Err(mpsc::error::SendError(answer)) = self.answers.send(after_what_it_changed).await
        {
            let _ = self.out.send(answer).await;
        }
    }

    async fn carry_out(&self, order: Order) -> Answer {
        let (desk, device) = (&self.desk, order.device);
        let worker = desk.worker();
        match order.what {
            What::State(state) => {
                answer(state, async |its| {
                    desk.set_state(*its.state);
                    desk.lets_threads_start();
                    log_error(
                        "couldn't forget what removed extensions noted",
                        desk.forget_notes_of_removed().await,
                    );
                    fine(())
                })
                .await
            }
            What::Skills(skills) => answer_now(skills, |its| {
                desk.use_skills(its.skills);
                fine(())
            }),
            What::Notice(notice) => answer_now(notice, |its| {
                desk.updates().take_notice(&its.notice).map_err(say)
            }),
            What::NewestAgents(agents) => answer_now(agents, |its| {
                desk.catalog().hear_newest(its.newest);
                fine(())
            }),
            What::Lend(lend) => answer_now(lend, |its| {
                desk.set_lent(its);
                desk.describe_what_was_saved();
                desk.lets_threads_start();
                fine(())
            }),
            What::TryChatGpt(trial) => {
                answer(trial, |its| desk.try_chatgpt(its.account, its.lent)).await
            }
            What::LookAtFolder(look) => answer(look, |its| desk.look_at_folder(its.path)).await,
            What::MakeProject(make) => answer(make, |its| desk.make_project(its)).await,
            What::SecretsOfFound(secrets) => {
                answer(secrets, async |its| desk.secrets_of_found(&its.found).await).await
            }
            What::LookAtConnector(look) => {
                answer(look, |its| desk.look_at_connector(its.connector, its.lent)).await
            }
            What::CopyOfSkill(skill) => answer(skill, |its| desk.copy_of_a_skill(its)).await,
            What::DescribeConnector(describe) => {
                answer_now(describe, |its| desk.describe_connector(its.connector))
            }
            What::TakeOver(take) => answer(take, |its| moving::take_over(desk, its)).await,
            What::Moved(moved) => answer_now(moved, |_| fine(())),
            What::Pr(pr) => {
                answer(pr, async |order::Pr { pr, looked_for }| {
                    desk.take_prs(&[HeardPr { pr, looked_for }]).await
                })
                .await
            }
            What::Prs(prs) => answer(prs, async |its| desk.take_prs(&its.each).await).await,
            What::Checked(checked) => {
                answer(checked, async |its| {
                    desk.hears_of_a_build(its.at_ms, its.is).await.map_err(say)
                })
                .await
            }
            What::Others(others) => answer_now(others, |its| {
                desk.0.others.send_modify(|all| {
                    all.insert(its.thread, its);
                });
                fine(())
            }),
            What::FoundPr(found) => {
                answer(found, async |its| desk.take_pr(its.thread, &its.pr).await).await
            }
            What::Start(start) => pin!(answer(start, |its| desk.starts(its, device))).await,
            What::StartInSandbox(asked) => {
                pin!(answer(asked, |its| desk.starts(its.start, device))).await
            }
            What::Thread(order::Thread {
                thread,
                mut command,
                parcel,
            }) => {
                let Some(parcel) = parcel else {
                    return desk.asked_of_thread(thread, command, device).await;
                };
                pin!(desk.with_its_files(thread, &mut command, &parcel)).await?;
                let answer = pin!(desk.asked_of_thread(thread, command, device)).await;
                if answer.is_err() {
                    desk.home().files().forget_parcel(thread, parcel.id);
                }
                answer
            }
            What::Worker(order::Worker { command }) => desk.own_command(command).await,
            What::ShowScreen(show) => answer_now(show, |its| desk.show_screen(its.screen, its.to)),
            What::Read(read) => answer_now(read, |its| {
                if its.brief {
                    return fine(worker.after(its.thread, its.after, its.limit)?);
                }
                fine(worker.opened_after(its.thread, its.after, its.limit)?)
            }),
            What::Turns(turns) => answer_now(turns, |its| {
                worker.turn_page(its.thread, its.before, its.limit)
            }),
            What::Turn(turn) => answer_now(turn, |its| worker.turn(its.thread, its.at)),
            What::Trail(trail) => answer_now(trail, |its| worker.trail(its.thread)),
            What::Things(things) => answer_now(things, |its| {
                worker.look_up(|reads| reads.things(its.thread, &its.words, its.before, its.limit))
            }),
            What::SendFile(send) => answer(send, |its| desk.send_file(its)).await,
            What::Answered(answered) => answer_now(answered, |its| {
                desk.answered(its.ask, Some(its.result));
                fine(())
            }),
            What::Describe(describe) => {
                answer(describe, |its| {
                    tools::describe(desk, its.thread, its.limit, its.at)
                })
                .await
            }
            What::Search(search) => answer_now(search, |its| worker.search(&its.search)),
            What::Commits(commits) => answer(commits, |its| desk.commits(its.thread)).await,
            What::Finished(finished) => {
                pin!(answer(finished, |its| desk.take_news(its.finished))).await
            }
            What::ArchiveWithParent(archive) => {
                answer(archive, |its| {
                    desk.archive(its.thread, Archived::WithParent)
                })
                .await
            }
            What::Watch(watch) => answer_now(watch, |its| {
                let mut watched = self.watched.lock().unwrap();
                if its.watch {
                    watched.insert(its.thread)
                } else {
                    watched.remove(&its.thread)
                };
                fine(())
            }),
        }
    }
}

impl From<WorkerError> for Failure {
    fn from(error: WorkerError) -> Self {
        let kind = match &error {
            WorkerError::Store(StoreError::NoThread) => FailureKind::NoThread,
            WorkerError::Deleted => FailureKind::Gone,
            WorkerError::Expired => FailureKind::Expired,
            WorkerError::NoMessage => FailureKind::NoMessage,
            WorkerError::Taken => FailureKind::Taken,
            WorkerError::TooLate(TooLate::Archived) => FailureKind::Archived,
            WorkerError::TooLate(TooLate::MovedOn) => FailureKind::MovedOn,
            WorkerError::TooLate(TooLate::Asked) => FailureKind::Asked,
            _ => FailureKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

fn answered_within(method: &str, took: Duration) {
    if !meh_telemetry::waits_for_news(method) {
        let about = [("rpc.method", method)];
        meh_telemetry::timed("rpc.server.call.duration", took, &about);
    }
}

fn asked(order: &Order) -> Span {
    if order.traceparent.is_none() {
        return Span::none();
    }
    let method = order.what.method();
    let panel = match &order.what {
        What::Thread(order::Thread {
            command: ForThread::Panel(for_thread::Panel { panel, .. }),
            ..
        }) => Some(panel.as_str()),
        _ => None,
    };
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
        meh.panel = panel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mcp::Listed, no_agents, secrets::connector_secret};
    use meh_link::{
        api::order::Lend,
        shared::{Connector, McpServer, UsedIn},
    };
    use meh_proto::{
        content::Block,
        event::ModelChoice,
        id::{ProfileId, ProjectId},
        profile::{Account, Harness},
    };

    pub(super) async fn with_a_thread(desk: &Desk, folder: &meh_testing::Folder) -> ThreadId {
        let thread = ThreadId::made_at(1);
        let new = crate::worker::NewThread {
            sandbox: None,
            id: thread,
            title: Some("Fix race".into()),
            project: ProjectId::made_at(1),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: folder.repository("repo"),
            is_chat: false,
            is_folder: false,
            root: desk.0.home.0.clone(),
            from: "HEAD".into(),
            parent: None,
            sender: None,
            message: None,
            content: vec![Block::text("Fix the race")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
        };
        desk.worker().hold_turns();
        desk.worker().create(new).await.unwrap();
        thread
    }

    #[tokio::test]
    async fn a_removed_profile_stops_its_threads_but_not_one_the_gateway_hasnt_heard_of() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let thread = with_a_thread(&desk, &folder).await;
        let its = desk.worker().summary(thread).unwrap().profile;
        let own = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        for (account, is_claimed) in [(own, true), (Account::key("sk-one-4f2a"), false)] {
            let mut with_it = State::default();
            let profile = Profile {
                name: "Mine".into(),
                harness: Harness::Codex,
                account,
                group: None,
            };
            with_it.profiles.insert(its, profile);
            desk.set_state(with_it.clone());
            assert!(!desk.worker().agent_is_off(its));

            let _another_gateway = desk.open(None).await;
            desk.set_state(State::default());
            assert_eq!(desk.worker().agent_is_off(its), !is_claimed);

            desk.set_state(with_it);
            assert!(!desk.worker().agent_is_off(its));
            for _ in 0..2 {
                desk.set_state(State::default());
                assert!(desk.worker().agent_is_off(its));
            }
        }
    }

    #[tokio::test]
    async fn a_devices_answer_comes_after_what_it_changed() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let thread = with_a_thread(&desk, &folder).await;
        let (session, mut reports) = desk.open(None).await;
        for id in 1..=50 {
            let title = format!("Title {id}");
            let command = ThreadCommand::Rename {
                title: title.clone(),
            };
            let what = order::Thread {
                thread,
                command: command.into(),
                parcel: None,
            };
            let order = Order {
                id,
                device: None,
                traceparent: None,
                what: what.into(),
            };
            session.take(order).await;
            let mut shown = String::new();
            loop {
                match meh_testing::soon(reports.recv()).await.unwrap() {
                    Report::Thread { summary, .. } => shown = summary.title,
                    Report::Answer { order, result } => {
                        result.unwrap();
                        assert_eq!((order, shown), (id, title));
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_that_falls_behind_pauses_before_it_says_all_it_has_again() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let (_session, mut reports) = desk.open(None).await;
        let mut hellos = vec![];
        while hellos.len() < 3 {
            let report = meh_testing::soon(reports.recv()).await.unwrap();
            if matches!(report, Report::Hello { .. }) {
                hellos.push(tokio::time::Instant::now());
                let load = Report::Load {
                    load: Default::default(),
                };
                for _ in 0..3000 {
                    let _ = desk.0.reports.send(load.clone());
                }
            }
        }
        for two in hellos.windows(2) {
            assert!(two[1] - two[0] >= BETWEEN_HELLOS);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn what_a_thread_was_in_a_pause_never_comes_after_what_it_is() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let thread = with_a_thread(&desk, &folder).await;
        let (project, was) = desk.0.worker.all().unwrap()[&thread].clone();
        let (session, mut reports) = desk.open(None).await;
        let is_hello = |report: &Report| matches!(report, Report::Hello { .. });
        while !is_hello(&reports.recv().await.unwrap()) {}
        for _ in 0..3000 {
            desk.report(Report::Thread {
                thread,
                project,
                summary: Box::new(was.clone()),
            });
        }
        let renamed = desk.worker().rename(thread, "New title".into());
        renamed.await.unwrap();
        session.answer(1, Ok(Value::Null)).await;
        let mut title = String::new();
        loop {
            match reports.recv().await.unwrap() {
                Report::Hello { threads, .. } => title = threads[&thread].1.title.clone(),
                Report::Thread { summary, .. } => title = summary.title,
                Report::Answer { .. } => break,
                _ => {}
            }
        }
        assert_eq!(title, "New title");
    }

    #[tokio::test(start_paused = true)]
    async fn a_terminal_that_never_stops_holds_up_no_answers() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let (session, mut reports) = desk.open(None).await;
        let says = |many: usize| {
            for at in 0..many {
                let bytes = meh_link::pairing::Bytes(vec![b'a']);
                let chunk = meh_link::api::TerminalChunk {
                    at: at as u64,
                    bytes,
                };
                let terminal = "one".to_owned();
                let _ = desk.0.reports.send(Report::Terminal { terminal, chunk });
            }
        };
        let is_hello = |report: &Report| matches!(report, Report::Hello { .. });
        while !is_hello(&reports.recv().await.unwrap()) {}
        says(3000);
        for order in 0..10 {
            session.answer(order, Ok(Value::Null)).await;
        }
        let (mut hellos, mut answers, mut chunks) = (0, 0, 0);
        let mut each = tokio::time::interval(Duration::from_millis(100));
        let mut ticks = 0;
        while ticks < 100 {
            tokio::select! {
                _ = each.tick() => {
                    ticks += 1;
                    says(100);
                }
                Some(report) = reports.recv() => {
                    hellos += usize::from(is_hello(&report));
                    answers += usize::from(matches!(report, Report::Answer { .. }));
                    chunks += usize::from(matches!(report, Report::Terminal { .. }));
                }
            }
        }
        assert_eq!((hellos, answers), (1, 10));
        assert!(chunks > 9000, "{chunks}");
    }

    #[test]
    fn an_answer_to_a_question_from_before_a_restart_answers_no_other() {
        let folder = meh_testing::Folder::new();
        let asks = || {
            let desk = no_agents::desk(&folder);
            let (reply, answer) = oneshot::channel();
            (desk.expect(reply), answer, desk)
        };
        let (old, ..) = asks();
        let (new, mut answer, desk) = asks();
        assert_ne!(old, new);
        desk.answered(old, Some(Ok(Value::from("for the old one"))));
        assert!(answer.try_recv().is_err());
        desk.answered(new, Some(Ok(Value::from("for the new one"))));
        assert_eq!(answer.try_recv().unwrap(), Ok("for the new one".into()));
    }

    #[tokio::test]
    async fn saved_tools_are_described_once_their_keys_are_here_and_nothing_starts() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let (id, started) = (ConnectorId::made_at(1), folder.join("started"));
        let connector = Connector {
            name: "Notes".into(),
            server: McpServer::Command {
                command: "touch".into(),
                args: vec![started.display().to_string()],
                secrets: vec!["NOTES_KEY".into()],
            },
            used_in: UsedIn::default(),
        };
        let serving = Serving::connector(id, &connector);
        let hello = serde_json::json!({});
        let tool = serde_json::json!({"name": "find", "description": "As ntn-secret-1"});
        let listed = Listed {
            tools: vec![tool],
            fresh_for_ms: None,
            skills: None,
        };
        let connectors = desk.connectors();
        connectors.learn(&serving, &hello, listed, &Hidden::default());
        connectors.forget_descriptions();
        let state = State {
            connectors: [(id, connector)].into(),
            ..State::default()
        };
        desk.set_state(state);
        assert!(connectors.has_saved_what_to_describe(&serving));

        let key = (connector_secret(id, "NOTES_KEY"), "ntn-secret-1".into());
        desk.is_lent([key].into());
        desk.describe_what_was_saved();
        let told = async || {
            desk.0
                .held
                .lock()
                .unwrap()
                .info
                .connectors
                .used
                .get(&id)
                .cloned()
        };
        let is_described =
            |its: &Option<ConnectorUse>| its.as_ref().is_some_and(|its| !its.described.is_empty());
        meh_testing::until(told, is_described).await;
        let described = connectors.described(&serving).unwrap();
        assert_eq!(described.tools[0].about, "As •••");
        assert!(!started.exists());
    }

    #[tokio::test]
    async fn threads_start_only_once_both_the_keys_and_the_profiles_are_here() {
        let state = || order::State {
            state: Box::default(),
        };
        let both: [[What; 2]; 2] = [
            [Lend::nothing().into(), state().into()],
            [state().into(), Lend::nothing().into()],
        ];
        for orders in both {
            let folder = meh_testing::Folder::new();
            let desk = no_agents::desk(&folder);
            let (session, _reports) = desk.open(None).await;
            for (id, what) in (1..).zip(orders) {
                assert!(!desk.worker().has_heard_of_accounts());
                let order = Order {
                    id,
                    device: None,
                    traceparent: None,
                    what,
                };
                session.take(order).await;
            }
            assert!(desk.worker().has_heard_of_accounts());
        }
    }
}
