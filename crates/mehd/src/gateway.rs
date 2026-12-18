mod access;
mod adding;
mod agents;
mod ages;
mod asked;
mod builds;
mod challenges;
mod chatgpt;
mod clicks;
mod concerns;
mod connectors;
mod git;
pub mod github;
mod handing;
pub mod http;
mod its_projects;
pub mod kept;
mod new_projects;
mod notifications;
mod outside;
mod prs;
mod receipts;
mod repositories;
mod restarting;
mod search;
mod services;
mod sign_in;
mod skills;
mod store;
mod suspending;

pub use builds::folder as builds_folder;
pub use store::{Audited, StoreError};

use crate::{
    arriving::Arriving,
    aside::Aside,
    install::Sources,
    now_ms,
    secrets::{
        GITHUB, Secrets, chatgpt_name, is_chatgpt, key_name, key_of, project_secrets, secret_name,
        used,
    },
    update::Updates,
    worker::Worker,
};
use ages::Ages;
use builds::Builds;
use challenges::{Challenges, Used};
use chatgpt::Session;
use kept::{Held, Kept};
use meh_link::{
    answer::{Answer, Failure, FailureKind, Request, answer, answer_now, fine, read, written},
    api::{
        AddProfiles, AddProject, AppInfo, Ask, BlobReply, Challenge, ChatGptStarted, Commits,
        Expected, FinishChatGpt, ForThread, Index, KnownProject, Lent, Listed, Moved, NewAccount,
        NewCode, News, Order, PairFinish, PairFinished, PairStart, PairStarted, ProjectSource,
        Report, SeenFolder, SignIn, StartChatGpt, StartThread, TerminalChunk, ThreadCommand,
        ThreadNews, Token, TurnPage, UsableProfile, What, WorkerCommand, WorkerInfo,
        ask::{self, KnownComputer, KnownThread},
        family, for_worker, order, proof_of_key,
    },
    concern::Concern,
    keys::{DeviceKey, Purpose},
    pairing::{Attempt, Bytes, Code, DeviceKind, Introduction, Offer, PairError, Welcome},
    place::{self, Computer},
    release::Version,
    search::Searched,
    shared::{Change, Device, Op, Profile, Refused, Shared, Signed, State, Where, repository_name},
    tls::GatewayCertificate,
};
use meh_proto::{
    brief::in_brief,
    event::{Archived, Event},
    id::{BlobId, ConnectorId, DeviceId, MessageId, ProfileId, ProjectId, ThreadId},
    outline::Turn,
    pr::{PrDetail, PrId},
    profile::{Account, Harness, Model},
    quota::Reading,
};
use receipts::{Odd, Receipts};
use serde_json::Value;
pub(crate) use sign_in::random;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, MutexGuard, OnceLock, Weak},
    time::{Duration, Instant},
};
use store::{Gone, Store};
use suspending::suspended;
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use tracing::{Instrument, Span, field::Empty};

const TOKEN_LIFE: Duration = Duration::from_secs(10 * 60);
const TICKET_LIFE: Duration = Duration::from_secs(10 * 60);
const WORKER_SILENCE: Duration = Duration::from_secs(45);
const ORDER_LIMIT: Duration = Duration::from_secs(15 * 60);
const MODELS_LIMIT: Duration = Duration::from_secs(30);
const FOLDER_LIMIT: Duration = Duration::from_secs(60);
const PAGE: usize = 200;
const MOST_TURNS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("sign in again")]
    SignedOut,
    #[error("this device isn't paired with the gateway, or was removed")]
    NotPaired,
    #[error("this device is suspended. Resume it on another one of yours")]
    Suspended,
    #[error("{0} is offline")]
    Offline(String),
    #[error(
        "meh is already set up on this device, as {0}. If that's no longer true, remove {0} in the \
         app first, under Settings, Devices"
    )]
    SetUpAlready(String),
    #[error("no such thread")]
    NoThread,
    #[error("the gateway doesn't know that request. It may need an update")]
    UnknownRequest,
    #[error("the gateway can't read that request: {0}")]
    Unreadable(String),
    #[error("that's more than the gateway takes at once")]
    TooLarge,
    #[error("this app is too old for the gateway. Update meh")]
    TooOld,
    #[error("{0} is taking over as your gateway. Give it a minute")]
    Moving(String),
    #[error("{} is your gateway now", .0.name)]
    Moved(Box<Moved>),
    #[error(transparent)]
    Pairing(#[from] PairError),
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error("{0} took too long to answer")]
    TooSlow(String),
    #[error(transparent)]
    Worker(#[from] Failure),
    #[error(transparent)]
    ChatGpt(#[from] chatgpt::Error),
    #[error(transparent)]
    SignIn(#[from] sign_in::Error),
    #[error("the gateway couldn't save that: {0}")]
    Store(#[from] StoreError),
    #[error("the gateway's key, certificate or secrets: {0}")]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, GatewayError>;

impl From<GatewayError> for Failure {
    fn from(error: GatewayError) -> Self {
        let kind = match &error {
            GatewayError::NoThread => FailureKind::NoThread,
            GatewayError::Offline(_) | GatewayError::Moving(_) => FailureKind::Unreachable,
            GatewayError::TooSlow(_) => FailureKind::TimedOut,
            GatewayError::Worker(failure) => failure.kind,
            _ => FailureKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

#[derive(Clone)]
pub struct Gateway(Arc<Inner>);

struct Inner {
    own: DeviceId,
    key: DeviceKey,
    folder: PathBuf,
    name: String,
    certificate: GatewayCertificate,
    challenges: Challenges,
    core: Aside<Core>,
    worker: OnceLock<Worker>,
    updates: OnceLock<Updates>,
    arriving: tokio::sync::Mutex<BTreeMap<String, Arriving>>,
    builds_changed: Notify,
    restarted: watch::Sender<()>,
    openai: chatgpt::OpenAi,
    github: github::GitHub,
    prs: prs::Prs,
    asked: asked::Asked<outside::Outside>,
    services: services::Services,
    repositories: repositories::Repositories,
    skills: skills::Skills,
    newest_agents: agents::Newest,
    packs: skills::Repositories,
    fetching_skills: tokio::sync::Mutex<()>,
    skills_wanted: Notify,
    agents_wanted: Notify,
    sign_ins: sign_in::SignIns,
    renewing: tokio::sync::Mutex<()>,
    news: broadcast::Sender<(Option<DeviceId>, News)>,
}

struct LetIn {
    offer: Offer,
    is_from_here: bool,
    only: Option<DeviceKind>,
}

struct Core {
    shared: Shared,
    store: Store,
    index: Index,
    offer: Option<LetIn>,
    attempts: HashMap<String, Attempt>,
    used_challenges: Used,
    receipts: Receipts,
    ages: Ages,
    tokens: HashMap<String, (DeviceId, Instant)>,
    sessions: HashMap<DeviceId, watch::Sender<()>>,
    links: HashMap<DeviceId, Link>,
    open_apps: HashMap<DeviceId, usize>,
    watches: HashMap<ThreadId, Watched>,
    terminals: HashMap<String, broadcast::Sender<TerminalChunk>>,
    used: HashMap<DeviceId, u64>,
    rows: notifications::Rows,
    skills: skills::InUse,
    placed: HashMap<ThreadId, DeviceId>,
    clicks: clicks::Clicks,
    adding: HashMap<DeviceId, Arc<tokio::sync::Mutex<()>>>,
    made_on: BTreeMap<ProjectId, DeviceId>,
    secrets: Secrets,
    new_secrets: BTreeMap<String, String>,
    chatgpts: HashMap<DeviceId, chatgpt::Attempt>,
    githubs: HashMap<DeviceId, github::Attempt>,
    signing_in: HashMap<(DeviceId, ConnectorId), sign_in::Attempt>,
    moving: Moving,
    expecting: Option<Expecting>,
    is_proven: bool,
    offers_release: bool,
    builds: Builds,
    notice: Option<String>,
    most_agents: BTreeMap<Harness, Version>,
    next: u64,
}

struct OpenApp {
    gateway: Gateway,
    app: DeviceId,
}

impl Drop for OpenApp {
    fn drop(&mut self) {
        self.gateway.app_closed(self.app);
    }
}

struct Expecting {
    from: DeviceId,
    ticket: String,
    until: Instant,
}

enum Moving {
    No,
    Taking,
    From(DeviceId),
    To(String),
    Done(Box<Moved>),
}

struct Link {
    id: u64,
    orders: mpsc::UnboundedSender<Order>,
    pending: HashMap<u64, oneshot::Sender<Answer>>,
    heard: Instant,
    lent: Option<Lent>,
    packs: Option<BTreeMap<String, String>>,
}

struct Watched {
    apps: usize,
    wake: broadcast::Sender<Wake>,
}

#[derive(Clone)]
enum Wake {
    News(ThreadNews),
    Back,
}

fn secret() -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn has_a_screen(device: &Device) -> bool {
    matches!(device.kind, DeviceKind::App | DeviceKind::Phone)
}

impl Core {
    fn next(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn device_name(&self, id: DeviceId) -> String {
        let device = self.shared.state().devices.get(&id);
        device.map_or_else(|| "that device".to_owned(), |d| d.name.clone())
    }

    fn is_worker(&self, id: DeviceId) -> bool {
        let device = self.shared.state().devices.get(&id);
        device.is_some_and(|device| device.kind == DeviceKind::Computer)
    }

    fn only_clients(&self, device: DeviceId, what: &str) -> Result<()> {
        let device = self.shared.state().devices.get(&device);
        if device.is_some_and(|device| device.kind != DeviceKind::Computer) {
            return Ok(());
        }
        let why = format!("only a client can {what}. Open meh, then Settings");
        Err(GatewayError::Worker(why.into()))
    }

    fn only_an_app(&self, id: DeviceId) -> Result<()> {
        let device = self.shared.state().devices.get(&id);
        if device.is_some_and(|device| device.kind == DeviceKind::App) {
            return Ok(());
        }
        let why = "only an app can choose the gateway";
        Err(GatewayError::Worker(why.into()))
    }

    fn send(
        &mut self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: impl Into<What>,
    ) -> Result<oneshot::Receiver<Answer>> {
        let id = self.next();
        let offline = GatewayError::Offline(self.device_name(worker));
        let Some(link) = self.links.get_mut(&worker) else {
            return Err(offline);
        };
        link.orders
            .send(Order {
                id,
                device,
                traceparent: meh_telemetry::here(),
                what: what.into(),
            })
            .map_err(|_| offline)?;
        let (reply, wait) = oneshot::channel();
        link.pending.insert(id, reply);
        Ok(wait)
    }

    fn pass_on(&mut self, worker: DeviceId) {
        if let Some(notice) = self.notice.clone() {
            let _ = self.send(worker, None, order::Notice { notice });
        }
    }

    fn offer_release(&mut self, worker: DeviceId) {
        let release = Version::own().to_string();
        let _ = self.send(worker, None, order::Release { release });
    }

    fn gone_in(&self, next: &State) -> Gone {
        let now = &self.index.state;
        let devices = now.devices.keys().copied();
        let devices = devices.filter(|id| !next.devices.contains_key(id));
        let devices = devices.collect::<Vec<_>>();
        let profiles = now.profiles.keys().copied();
        let profiles = profiles.filter(|id| !next.profiles.contains_key(id));
        let threads = self.index.threads.iter();
        let threads = threads.filter(|(_, listed)| devices.contains(&listed.worker));
        Gone {
            profiles: profiles.collect(),
            threads: threads.map(|(id, _)| *id).collect(),
            devices,
            slots: vec![],
        }
    }

    fn lend(&mut self) {
        for worker in self.links.keys().copied().collect::<Vec<_>>() {
            let lent = self.has_a_use_for(worker);
            let link = self.links.get(&worker);
            if link.is_none_or(|link| link.lent.as_ref() == Some(&lent)) {
                continue;
            }
            let what = order::Lend { lent: lent.clone() };
            if self.send(worker, None, what).is_ok()
                && let Some(link) = self.links.get_mut(&worker)
            {
                link.lent = Some(lent);
            }
        }
    }

    fn has_a_use_for(&self, worker: DeviceId) -> Lent {
        let index = &self.index;
        let profiles = index.state.profiles.iter();
        let keys = profiles
            .filter(|(id, _)| place::could_use(&index.state, worker, **id))
            .filter_map(|(_, profile)| key_of(profile));
        let projects = index.state.projects.iter();
        let servers = projects
            .filter(|(id, _)| place::runs(index, worker, **id).is_ok())
            .filter(|(id, _)| place::can_have(index, worker, **id).is_ok())
            .flat_map(|(id, project)| project_secrets(*id, project));
        let held = |name: String| {
            let mut kept = self.secret_to_lend(&name)?;
            if is_chatgpt(&name) {
                kept = Session::read(&kept)?.access()?.to_owned();
            }
            Some((name, kept))
        };
        let connectors = self.connectors_for(worker);
        let all = keys.chain(servers).chain(connectors);
        Lent(all.filter_map(held).collect())
    }
}

impl Gateway {
    pub fn open(dir: &Path, own: DeviceId, key: DeviceKey, name: &str) -> Result<Self> {
        let (openai, github) = (chatgpt::OpenAi::address(), github::Places::usual());
        Self::open_with(dir, own, key, name, openai, github, Sources::default())
    }

    pub fn open_with(
        dir: &Path,
        own: DeviceId,
        key: DeviceKey,
        name: &str,
        openai: String,
        github: github::Places,
        agents: Sources,
    ) -> Result<Self> {
        let store = Store::open(&dir.join("gateway.db"))?;
        let shared = Shared::load(own, store.changes()?)?;
        let mut shared = shared.of_install(store.install()?);
        let certificate = GatewayCertificate::load_or_create(dir)?;
        if !shared.state().devices.contains_key(&own) {
            let (name, kind) = (name.to_owned(), DeviceKind::Computer);
            let device = Introduction {
                id: own,
                key: key.public(),
                name,
                kind,
            };
            let signed = shared.sign(Op::Device { device }, &key, now_ms());
            if let Some(change) = shared.accept(&signed, now_ms())? {
                store.put_changes(&[(change.op.slot(), &signed)], &Gone::default())?;
            }
        }
        let mut workers = store.workers()?;
        workers.values_mut().for_each(|info| info.online = false);
        let mut apps = store.apps()?;
        for (id, info) in apps.iter_mut().filter(|(_, info)| info.online) {
            (info.online, info.seen_ms) = (false, now_ms());
            store.put_app(*id, info)?;
        }
        let secrets = Secrets::open(&dir.join("secrets.json"))?;
        let session = secrets
            .get(GITHUB)
            .and_then(|kept| github::Session::read(&kept));
        let github = github::GitHub::new(github);
        github.use_token(session.as_ref().and_then(github::Session::access));
        let held = store.kept::<PrId, Held<PrDetail>>("pr")?;
        let cards = held
            .iter()
            .map(|(id, held)| (id.clone(), held.known.is.card()));
        let prs = cards.collect();
        let rows = notifications::Rows::open(&store)?;
        let index = Index {
            state: shared.state().clone(),
            newest: shared.newest(),
            threads: store.threads()?,
            workers,
            quotas: store.quotas()?,
            sign_ins: BTreeMap::new(),
            apps,
            loads: BTreeMap::new(),
            prs,
            github: github.account(session.as_ref()),
            skills: BTreeMap::new(),
            handouts: Some(BTreeMap::new()),
            notifications: rows.shown(&store, now_ms())?,
            newest_agents: BTreeMap::new(),
        };
        let newest_skills = store.kept("skills")?;
        let made_on = store.kept(new_projects::MADE_ON)?;
        let skills = skills::InUse::open(&store)?;
        let packs =
            skills::Repositories::on(github.clone(), dir.join("skills/packs"), &newest_skills);
        let builds = Builds::open(dir, &store)?;
        let receipts = Receipts::open(&store)?;
        let ages = Ages::open(&store, &Version::own(), now_ms())?;
        let core = Core {
            shared,
            store,
            index,
            offer: None,
            clicks: clicks::Clicks::default(),
            attempts: HashMap::new(),
            used_challenges: Used::default(),
            receipts,
            ages,
            tokens: HashMap::new(),
            sessions: HashMap::new(),
            links: HashMap::new(),
            open_apps: HashMap::new(),
            watches: HashMap::new(),
            terminals: HashMap::new(),
            used: HashMap::new(),
            rows,
            skills,
            placed: HashMap::new(),
            adding: HashMap::new(),
            made_on,
            secrets,
            new_secrets: BTreeMap::new(),
            chatgpts: HashMap::new(),
            githubs: HashMap::new(),
            signing_in: HashMap::new(),
            moving: Moving::No,
            expecting: None,
            is_proven: false,
            offers_release: false,
            builds,
            notice: None,
            most_agents: BTreeMap::new(),
            next: 0,
        };
        let (news, _) = broadcast::channel(1024);
        let challenges = Challenges::new()?;
        let name = name.to_owned();
        let inner = Arc::new_cyclic(|gateway: &Weak<Inner>| Inner {
            own,
            key,
            folder: dir.to_owned(),
            name,
            certificate,
            challenges,
            core: Aside::new(core),
            worker: OnceLock::new(),
            updates: OnceLock::new(),
            arriving: tokio::sync::Mutex::default(),
            builds_changed: Notify::new(),
            restarted: watch::Sender::new(()),
            openai: chatgpt::OpenAi::new(openai),
            prs: Kept::new(github.clone(), held, {
                let gateway = gateway.clone();
                move |id: &PrId, held: Option<&Held<PrDetail>>| {
                    if let Some(gateway) = gateway.upgrade() {
                        Gateway(gateway).pr_changed(id, held);
                    }
                }
            }),
            asked: asked::Asked::of(outside::Outside::new(github.clone())),
            services: Default::default(),
            repositories: repositories::OfAccount::on(github.clone()),
            skills: Kept::new(packs.clone(), newest_skills, {
                let gateway = gateway.clone();
                move |repository: &String, held: Option<&Held<skills::Version>>| {
                    if let Some(gateway) = gateway.upgrade() {
                        Gateway(gateway).skills_changed(repository, held);
                    }
                }
            }),
            packs,
            newest_agents: agents::Makers::at(agents),
            fetching_skills: Default::default(),
            skills_wanted: Notify::new(),
            agents_wanted: Notify::new(),
            github,
            sign_ins: sign_in::SignIns::default(),
            renewing: Default::default(),
            news,
        });
        let gateway = Self(inner);
        gateway.settle_skills(&mut gateway.core());
        Ok(gateway)
    }

    pub fn is_broken(&self) -> bool {
        self.0.core.is_poisoned()
            || self.0.prs.is_broken()
            || self.0.github.is_broken()
            || self.0.asked.is_broken()
            || self.0.services.is_broken()
            || self.0.repositories.is_broken()
            || self.0.skills.is_broken()
            || self.0.newest_agents.is_broken()
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        self.0.core.lock()
    }

    pub fn id(&self) -> DeviceId {
        self.0.own
    }

    pub fn certificate(&self) -> &GatewayCertificate {
        &self.0.certificate
    }

    pub fn key(&self) -> &DeviceKey {
        &self.0.key
    }

    pub fn folder(&self) -> &Path {
        &self.0.folder
    }

    pub fn may_move(&self, device: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let core = self.core();
        let refuse = |why: String| Err(GatewayError::Worker(why.into()));
        core.only_an_app(device)?;
        let (own, name) = (core.device_name(self.0.own), core.device_name(to));
        if to == self.0.own {
            return refuse(format!("{own} is the gateway already"));
        }
        if !core.links.contains_key(&to) {
            return Err(GatewayError::Offline(name));
        }
        let release = core
            .index
            .workers
            .get(&to)
            .map(|info| info.release.parse::<Version>());
        if matches!(release, Some(Ok(release)) if release < Version::own()) {
            return refuse(format!(
                "{name} runs an older meh than {own}. Update it first"
            ));
        }
        let mut threads = core.index.threads.values();
        let running = threads.find(|listed| {
            let here = listed.worker == to || listed.worker == self.0.own;
            here && listed.summary.now().is_running()
        });
        if let Some(listed) = running {
            let at = core.device_name(listed.worker);
            return refuse(format!(
                "{at} is running a thread. Wait for it to finish, or stop it"
            ));
        }
        Ok((own, name))
    }

    pub fn may_move_out(&self, app: DeviceId) -> Result<String> {
        let core = self.changing()?;
        core.only_an_app(app)?;
        let own = core.device_name(self.0.own);
        let mut threads = core.index.threads.values();
        if threads.any(|listed| listed.worker == self.0.own && listed.summary.now().is_running()) {
            return Err(GatewayError::Worker(
                format!("{own} is running a thread. Wait for it to finish, or stop it").into(),
            ));
        }
        Ok(own)
    }

    pub fn other_workers(&self) -> Vec<(DeviceId, String)> {
        let core = self.core();
        let others = core.links.keys().filter(|id| **id != self.0.own);
        others.map(|id| (*id, core.device_name(*id))).collect()
    }

    pub fn expect(&self, app: DeviceId, from: DeviceId) -> Result<Expected> {
        let mut core = self.changing()?;
        core.only_an_app(app)?;
        let own = core.shared.state().devices.get(&self.0.own);
        let to = own.and_then(|own| {
            let gateway = own.gateway.as_ref()?;
            Some(Moved {
                gateway: self.0.own,
                key: self.0.key.public(),
                name: own.name.clone(),
                addresses: gateway.addresses.clone(),
                certificate: gateway.certificate.clone(),
            })
        });
        let to = to.ok_or_else(|| GatewayError::Worker("it hasn't started yet".into()))?;
        let ticket = secret();
        core.expecting = Some(Expecting {
            from,
            ticket: ticket.clone(),
            until: Instant::now() + TICKET_LIFE,
        });
        self.audit(&mut core, app, "asked to take over another gateway", false);
        Ok(Expected {
            to,
            release: Version::own().to_string(),
            ticket,
        })
    }

    pub fn expects(&self, ticket: &str) -> bool {
        let core = self.core();
        let expecting = core.expecting.as_ref();
        expecting.is_some_and(|it| it.ticket == ticket && it.until > Instant::now())
    }

    pub fn wait_for(&self, from: DeviceId) -> Result<()> {
        let mut core = self.changing()?;
        let expected = core.expecting.take().filter(|it| it.from == from);
        expected.ok_or(GatewayError::SignedOut)?;
        core.moving = Moving::Taking;
        Ok(())
    }

    pub fn let_nobody_in(&self) {
        self.core().moving = Moving::Taking;
    }

    pub fn waits_for(&self, from: DeviceId) -> bool {
        matches!(self.core().moving, Moving::From(it) if it == from)
    }

    pub fn is_linked(&self, worker: DeviceId) -> bool {
        self.core().links.contains_key(&worker)
    }

    pub fn is_known_in(&self, folder: &Path) -> Result<()> {
        let store = Store::open(&folder.join("gateway.db"))?;
        let shared = Shared::load(self.0.own, store.changes()?)?;
        let this = shared.state().devices.get(&self.0.own);
        match this {
            Some(this) if this.key == self.0.key.public() => Ok(()),
            _ => Err(GatewayError::NotPaired),
        }
    }

    pub fn all_it_keeps_for(&self, new: &Moved) -> Result<(String, Bytes, Lent)> {
        let mut core = self.core();
        let secrets = Lent(core.secrets.all());
        let state = core.shared.state();
        if let Some(known) = state.devices.get(&new.gateway) {
            if known.key != new.key {
                return Err(GatewayError::NotPaired);
            }
            let name = known.name.clone();
            let database = core.store.copy(&self.0.folder)?;
            return Ok((name, Bytes(database), secrets));
        }
        if core.shared.is_gone(new.gateway) {
            return Err(Refused::Removed.into());
        }
        let mut device = Introduction {
            id: new.gateway,
            key: new.key,
            name: new.name.clone(),
            kind: DeviceKind::Computer,
        };
        if let Some(name) = another_name(state, &device) {
            device.name = name;
        }
        let name = device.name.clone();
        let op = Op::Device { device };
        let slot = op.slot();
        let signed = core.shared.sign(op, &self.0.key, now_ms());
        let database = core.store.copy_with(&self.0.folder, &slot, &signed)?;
        Ok((name, Bytes(database), secrets))
    }

    pub fn hold(&self, name: &str) -> Result<()> {
        self.changing()?.moving = Moving::To(name.to_owned());
        Ok(())
    }

    pub fn only(&self, before: DeviceId) {
        self.core().moving = Moving::From(before);
    }

    pub fn has_worker(&self, worker: Worker) {
        let _ = self.0.worker.set(worker);
    }

    pub fn worker(&self) -> Option<&Worker> {
        self.0.worker.get()
    }

    pub fn carry_on(&self) {
        self.core().moving = Moving::No;
    }

    pub async fn renewing(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.renewing.lock().await
    }

    pub fn note_move(&self, device: DeviceId, name: &str) {
        let what = format!("asked for {name} to be the gateway");
        self.audit(&mut self.core(), device, &what, false);
    }

    pub fn all_it_keeps(&self) -> Result<(Bytes, Lent)> {
        let core = self.core();
        let database = core.store.copy(&self.0.folder)?;
        Ok((Bytes(database), Lent(core.secrets.all())))
    }

    pub async fn hand(
        &self,
        worker: DeviceId,
        to: Moved,
        database: Bytes,
        secrets: Lent,
    ) -> Result<()> {
        let what = order::TakeOver {
            to: Box::new(to),
            database,
            secrets,
        };
        self.order(worker, self.0.own, what).await
    }

    pub fn step_down(&self, to: Moved) {
        self.core().moving = Moving::Done(Box::new(to));
    }

    pub fn point_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.moving = Moving::Done(to.clone());
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(worker, None, order::Moved { to: to.clone() });
        }
        self.tell(News::Moved { to });
    }

    fn admits(&self, device: DeviceId, link: bool) -> Result<()> {
        let core = self.core();
        if link && !core.is_worker(device) {
            let why = "only a worker can take orders";
            return Err(GatewayError::Worker(why.into()));
        }
        match &core.moving {
            Moving::From(before) if *before == device => Ok(()),
            Moving::To(_) if link => Ok(()),
            moving => self.stays(moving),
        }
    }

    fn stays(&self, moving: &Moving) -> Result<()> {
        match moving {
            Moving::No => Ok(()),
            Moving::Taking | Moving::From(_) => Err(GatewayError::Moving(self.0.name.clone())),
            Moving::To(name) => Err(GatewayError::Moving(name.clone())),
            Moving::Done(to) => Err(GatewayError::Moved(to.clone())),
        }
    }

    fn changing(&self) -> Result<MutexGuard<'_, Core>> {
        let core = self.core();
        self.stays(&core.moving)?;
        Ok(core)
    }

    fn tell(&self, news: News) {
        let _ = self.0.news.send((None, news));
    }

    pub fn offer(&self, code: Code) {
        self.only_take(Offer::new(code, now_ms()), true, None);
    }

    pub fn accept_code(&self, device: DeviceId, code: Code) -> Result<()> {
        self.asked_for_code(device)?;
        self.only_take(Offer::from_device(code, now_ms()), false, None);
        Ok(())
    }

    fn only_take(&self, offer: Offer, is_from_here: bool, only: Option<DeviceKind>) {
        let mut core = self.core();
        core.offer = Some(LetIn {
            offer,
            is_from_here,
            only,
        });
        core.attempts.clear();
    }

    fn asked_for_code(&self, device: DeviceId) -> Result<()> {
        let mut core = self.core();
        core.only_clients(device, "add a device")?;
        self.audit(&mut core, device, "asked to add a device", false);
        Ok(())
    }

    pub fn new_code(&self) -> NewCode {
        self.shown_code(true, None)
    }

    pub fn new_code_for(&self, device: DeviceId, only: Option<DeviceKind>) -> Result<NewCode> {
        self.asked_for_code(device)?;
        Ok(self.shown_code(false, only))
    }

    fn shown_code(&self, is_from_here: bool, only: Option<DeviceKind>) -> NewCode {
        let code = Code::generate();
        let shown = code.reveal().to_owned();
        self.only_take(Offer::new(code, now_ms()), is_from_here, only);
        let core = self.core();
        let addresses = core
            .shared
            .state()
            .devices
            .get(&self.0.own)
            .and_then(|device| device.gateway.as_ref())
            .map_or_else(Vec::new, |gateway| gateway.addresses.clone());
        let expires_ms = now_ms() + meh_link::pairing::CODE_LIFETIME_MS;
        NewCode {
            code: shown,
            expires_ms,
            addresses,
        }
    }

    pub fn pair_start(&self, start: &PairStart) -> Result<PairStarted> {
        let mut core = self.changing()?;
        let let_in = core.offer.as_mut().ok_or(PairError::Expired)?;
        let (attempt, message) = let_in
            .offer
            .answer(&start.message, start.own_code, now_ms())?;
        let id = secret();
        core.attempts.insert(id.clone(), attempt);
        Ok(PairStarted {
            attempt: id,
            message,
        })
    }

    pub fn pair_finish(&self, finish: &PairFinish) -> Result<PairFinished> {
        let mut core = self.changing()?;
        let attempt = core
            .attempts
            .remove(&finish.attempt)
            .ok_or(PairError::Expired)?;
        let let_in = core.offer.as_ref().ok_or(PairError::Expired)?;
        let (is_from_here, only) = (let_in.is_from_here, let_in.only);
        let own = self.0.certificate.fingerprint();
        let (gateway, key) = (self.0.own, self.0.key.public());
        let device = finish.introduction.clone();
        let another = another_name(&core.index.state, &device);
        let welcome = Welcome {
            gateway,
            key,
            name: self.0.name.clone(),
            you_are: another.clone(),
        };
        let confirmation = attempt.accept(own, &device, &finish.confirmation, &welcome)?;
        if let Some(name) = already_there(&core.index, finish.machine.as_deref()) {
            return Err(GatewayError::SetUpAlready(name));
        }
        if only.is_some_and(|only| only != device.kind) {
            let why = "that code lets in another kind of device. Get a new one from the app";
            return Err(GatewayError::Worker(why.into()));
        }
        let id = device.id;
        let op = Op::Device { device };
        let what = op.describe(&core.index.state);
        let mut ops = vec![op];
        ops.extend(another.map(|name| Op::DeviceName { id, name }));
        let is_asked_about = !is_from_here || core.has_somebody_to_tell();
        self.decide(&mut core, ops)?;
        if is_asked_about {
            self.raise(&mut core, id, Concern::Joined)?;
        }
        core.offer = None;
        core.attempts.clear();
        self.note(&core, id, &what, false);
        Ok(PairFinished {
            welcome,
            confirmation,
        })
    }

    pub fn challenge(&self) -> Challenge {
        Challenge {
            challenge: Bytes(self.0.challenges.make()),
        }
    }

    pub fn sign_in(&self, sign_in: &SignIn) -> Result<Token> {
        if !self.0.challenges.is_open(&sign_in.challenge.0) {
            return Err(GatewayError::SignedOut);
        }
        let mut core = self.core();
        let device = core.shared.state().devices.get(&sign_in.device);
        let key = match (device, &core.moving) {
            (Some(device), _) => device.key,
            (None, Moving::Taking) => return Err(GatewayError::Moving(self.0.name.clone())),
            (None, _) => return Err(GatewayError::NotPaired),
        };
        let proof = proof_of_key(self.0.own, &sign_in.challenge);
        key.verify(Purpose::SignIn, &proof, &sign_in.signature.0)
            .map_err(|_| GatewayError::NotPaired)?;
        core.not_suspended(sign_in.device)?;
        if !core.used_challenges.is_new(&sign_in.challenge.0) {
            return Err(GatewayError::SignedOut);
        }
        let receipt = self.receipt_for(&mut core, sign_in)?;
        core.tokens.retain(|_, (_, until)| *until > Instant::now());
        let token = secret();
        core.tokens
            .insert(token.clone(), (sign_in.device, Instant::now() + TOKEN_LIFE));
        Ok(Token {
            token,
            expires_in_ms: TOKEN_LIFE.as_millis() as u64,
            receipt,
        })
    }

    pub fn odd_sign_ins(&self, device: DeviceId) -> u32 {
        self.core().receipts.odd_in_a_row(device)
    }

    fn receipt_for(&self, core: &mut Core, sign_in: &SignIn) -> Result<Option<String>> {
        let device = sign_in.device;
        if device == self.0.own {
            return Ok(None);
        }
        let shown = sign_in.receipt.as_deref();
        let checked = core.receipts.check(&core.store, device, shown);
        let checked = checked.inspect_err(|error| {
            meh_telemetry::report!(error, "couldn't save a device's receipt");
        });
        let Ok(checked) = checked else {
            return Ok(None);
        };
        if let Some((odd, in_a_row)) = checked.odd {
            tracing::warn!(%device, in_a_row, "{}", odd.words());
            if odd == Odd::TooOldToSay {
                return Err(GatewayError::TooOld);
            }
        }
        if checked.is_copied
            && let Err(error) = self.raise(core, device, Concern::CopiedKey)
        {
            meh_telemetry::report!(error, "couldn't say that a key is in two places");
        }
        Ok(checked.receipt)
    }

    fn forget_receipt(&self, core: &mut Core, device: DeviceId) {
        if let Err(error) = core.receipts.forget(&core.store, device) {
            meh_telemetry::report!(&error, "couldn't forget a device's receipt");
        }
    }

    fn who_has(&self, token: &str) -> Result<(DeviceId, watch::Receiver<()>)> {
        let mut core = self.core();
        let (device, until) = *core.tokens.get(token).ok_or(GatewayError::SignedOut)?;
        if until <= Instant::now() {
            return Err(GatewayError::SignedOut);
        }
        let session = core.sessions.entry(device);
        let session = session.or_insert_with(|| watch::channel(()).0);
        Ok((device, session.subscribe()))
    }

    fn app_opened(
        &self,
        app: DeviceId,
        release: Option<Version>,
        system: String,
    ) -> Option<OpenApp> {
        let mut core = self.core();
        let device = core.index.state.devices.get(&app)?;
        if device.kind == DeviceKind::Computer {
            return None;
        }
        *core.open_apps.entry(app).or_default() += 1;
        let info = AppInfo {
            online: true,
            seen_ms: now_ms(),
            release: release.map_or_else(String::new, |release| release.to_string()),
            system,
        };
        self.set_app(&mut core, app, info);
        Some(OpenApp {
            gateway: self.clone(),
            app,
        })
    }

    fn app_closed(&self, app: DeviceId) {
        let mut core = self.core();
        let Some(open) = core.open_apps.get_mut(&app) else {
            return;
        };
        *open -= 1;
        if *open > 0 {
            return;
        }
        core.open_apps.remove(&app);
        if let Some(info) = core.index.apps.get(&app) {
            let info = AppInfo {
                online: false,
                seen_ms: now_ms(),
                ..info.clone()
            };
            self.set_app(&mut core, app, info);
        }
    }

    fn set_app(&self, core: &mut Core, app: DeviceId, info: AppInfo) {
        if let Err(error) = core.store.put_app(app, &info) {
            meh_telemetry::report!(error, "couldn't save when an app was seen");
        }
        core.index.apps.insert(app, info.clone());
        self.tell(News::App { app, info });
    }

    pub fn is_known_to_nobody(&self) -> bool {
        let own = self.id();
        self.core().index.state.devices.keys().all(|id| *id == own)
    }

    pub fn index(&self) -> Index {
        self.core().index.clone()
    }

    fn news(&self) -> (Index, broadcast::Receiver<(Option<DeviceId>, News)>) {
        let core = self.core();
        (core.index.clone(), self.0.news.subscribe())
    }

    fn may_send(&self, core: &Core, change: &Change) -> Result<()> {
        let author = change.stamp.device;
        core.not_suspended(author)?;
        self.may_change(core, author, &change.op)?;
        let why = match &change.op {
            Op::Device { .. } => "a device can only be added with a code",
            Op::Gateway { .. } => "only the gateway says where it is",
            Op::DeviceGone { id } if *id == self.0.own => {
                "that's your gateway. Make another device the gateway first"
            }
            Op::DeviceGone { id } if author != self.0.own && author != *id => {
                return core.only_clients(author, "remove a device");
            }
            Op::DeviceConcern {
                concern, since_ms, ..
            } => {
                return self.may_settle(core, author, *concern, *since_ms);
            }
            Op::DeviceSuspended { id, suspended } => {
                return self.may_suspend(core, author, *id, *suspended);
            }
            _ => return Ok(()),
        };
        Err(GatewayError::Worker(why.into()))
    }

    pub fn change(&self, device: DeviceId, changes: &[Signed]) -> Result<()> {
        let mut core = self.changing()?;
        for signed in changes {
            if let Ok(change) = serde_json::from_str::<Change>(&signed.change) {
                self.may_send(&core, &change)?;
            }
        }
        for what in self.accept(&mut core, changes, Shared::accept)? {
            self.audit(&mut core, device, &what, false);
        }
        self.settle_what_is_moot(&mut core)
    }

    pub fn set(&self, op: Op) -> Result<()> {
        let mut core = self.core();
        self.decide(&mut core, vec![op])?;
        self.settle_what_is_moot(&mut core)
    }

    fn decide(&self, core: &mut Core, ops: Vec<Op>) -> Result<()> {
        let changes = self.signed(core, ops);
        self.accept(core, &changes, Shared::accept).map(drop)
    }

    fn add(&self, core: &mut Core, ops: Vec<Op>) -> Result<Vec<String>> {
        let changes = self.signed(core, ops);
        self.accept(core, &changes, Shared::accept_added)
    }

    fn add_for(&self, core: &mut Core, device: DeviceId, ops: Vec<Op>) -> Result<()> {
        for what in self.add(core, ops)? {
            self.audit(core, device, &what, false);
        }
        Ok(())
    }

    fn signed(&self, core: &mut Core, ops: Vec<Op>) -> Vec<Signed> {
        let sign = |op| core.shared.sign(op, &self.0.key, now_ms());
        ops.into_iter().map(sign).collect()
    }

    fn accept(
        &self,
        core: &mut Core,
        changes: &[Signed],
        by: fn(&mut Shared, &Signed, u64) -> std::result::Result<Option<Change>, Refused>,
    ) -> Result<Vec<String>> {
        let mut next = core.shared.clone();
        let (mut newer, mut did) = (vec![], vec![]);
        for signed in changes {
            let before = next.state().clone();
            if let Some(change) = by(&mut next, signed, now_ms())? {
                newer.push((change.op.slot(), signed));
                if *next.state() != before {
                    did.push(change.op.describe(&before));
                }
            }
        }
        if newer.is_empty() {
            return Ok(did);
        }
        let slots: BTreeSet<_> = next.changes().map(|(slot, _)| slot).collect();
        newer.retain(|(slot, _)| slots.contains(&**slot));
        let before = core.shared.changes().map(|(slot, _)| slot);
        let gone = Gone {
            slots: before
                .filter(|slot| !slots.contains(slot))
                .map(str::to_owned)
                .collect(),
            ..core.gone_in(next.state())
        };
        core.secrets.keep(next.state(), &core.new_secrets)?;
        core.store.put_changes(&newer, &gone)?;
        let were_suspended = suspended(core.shared.state());
        core.shared = next;
        core.index.state = core.shared.state().clone();
        for profile in &gone.profiles {
            core.index.quotas.remove(profile);
        }
        for device in gone.devices {
            self.cut_off(core, device);
        }
        for thread in gone.threads {
            self.unlist(core, thread);
        }
        self.follow_suspensions(core, &were_suspended);
        core.index.newest = core.shared.newest();
        let (state, newest) = (Box::new(core.index.state.clone()), core.index.newest);
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(
                worker,
                None,
                order::State {
                    state: state.clone(),
                },
            );
        }
        self.tell(News::State { state, newest });
        self.0.builds_changed.notify_one();
        self.settle_skills(core);
        self.0.skills_wanted.notify_one();
        self.0.agents_wanted.notify_one();
        self.tidy(core);
        Ok(did)
    }

    fn settle(&self, core: &mut Core) -> Result<()> {
        let kept = core.secrets.keep(&core.index.state, &core.new_secrets);
        self.tidy(core);
        Ok(kept?)
    }

    fn tidy(&self, core: &mut Core) {
        let before = core.secrets.chatgpts();
        let sign_ins = core.secrets.sign_ins();
        let used = used(&core.index.state);
        core.new_secrets.retain(|name, _| !used.contains(name));
        if let Err(error) = core.secrets.forget_unused(&core.index.state) {
            meh_telemetry::report!(error, "couldn't forget the secrets nothing uses");
        }
        core.lend();
        for (name, kept) in before {
            if core.secrets.get(&name).is_none()
                && let Some(session) = Session::read(&kept)
            {
                self.revoke(session);
            }
        }
        for (name, kept) in sign_ins {
            if core.secrets.get(&name).is_none()
                && let Some(session) = sign_in::Session::read(&kept)
            {
                self.end_sign_in(session);
            }
        }
        self.show_sign_ins(core);
    }

    fn revoke(&self, session: Session) {
        let gateway = self.clone();
        tokio::spawn(async move {
            if let Err(error) = gateway.0.openai.revoke(&session).await {
                tracing::warn!("exception.message" = %error, "couldn't end a ChatGPT sign-in");
            }
        });
    }

    pub async fn begin_chatgpt(
        &self,
        device: DeviceId,
        start: StartChatGpt,
    ) -> Result<ChatGptStarted> {
        let again = {
            let mut core = self.core();
            self.audit(&mut core, device, "started signing in to ChatGPT", false);
            let profile = start
                .again
                .and_then(|id| core.index.state.profiles.get(&id));
            let kept = profile.and_then(key_of).filter(|name| is_chatgpt(name));
            kept.and_then(|name| Session::read(&core.secrets.get(&name)?))
        };
        let host = self.0.key.public().thumbprint();
        let begun = self.0.openai.begin(start.redirect, &host, again).await?;
        let (url, attempt) = begun;
        self.core().chatgpts.insert(device, attempt);
        Ok(ChatGptStarted { url })
    }

    pub async fn finish_chatgpt(&self, device: DeviceId, finish: FinishChatGpt) -> Result<Value> {
        let attempt = self.core().chatgpts.remove(&device).ok_or_else(|| {
            chatgpt::Error::Refused("that sign-in isn't open any more. Start again".to_owned())
        })?;
        let session = self.0.openai.finish(attempt, &finish.back).await?;
        let name = chatgpt_name(&session.id);
        let lent = session
            .access()
            .map(|token| (name.clone(), token.to_owned()));
        let what = order::TryChatGpt {
            account: Account::ChatGpt {
                id: session.id.clone(),
                email: session.email.clone(),
            },
            lent: Lent(lent.into_iter().collect()),
        };
        {
            let _one = self.0.renewing.lock().await;
            let mut core = self.changing()?;
            core.new_secrets.insert(name, session.kept());
            self.settle(&mut core)?;
        }
        self.relay(finish.worker, device, what).await
    }

    #[doc(hidden)]
    pub fn end_chatgpts_soon(&self) {
        let core = self.core();
        for (name, kept) in core.secrets.chatgpts() {
            if let Some(mut session) = Session::read(&kept) {
                session.end_soon();
                let _ = core.secrets.set(&name, &session.kept());
            }
        }
    }

    pub async fn renew_chatgpts(&self) {
        let _one = self.0.renewing.lock().await;
        let Ok(kept) = self.changing().map(|core| core.secrets.chatgpts()) else {
            return;
        };
        for (name, kept) in kept {
            let Some(mut session) = Session::read(&kept).filter(Session::needs_renewing) else {
                continue;
            };
            match self.0.openai.renew(&mut session).await {
                Ok(()) => {}
                Err(chatgpt::Error::Over) => session.end(),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't renew a ChatGPT sign-in");
                    continue;
                }
            }
            let mut core = self.core();
            if core.secrets.get(&name).is_none() {
                self.revoke(session);
                continue;
            }
            if let Err(error) = core.secrets.set(&name, &session.kept()) {
                meh_telemetry::report!(error, "couldn't save a ChatGPT sign-in");
            }
            core.lend();
        }
    }

    pub fn set_secret(
        &self,
        device: DeviceId,
        project: ProjectId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        core.only_clients(device, "set a secret")?;
        let own = secret_name(project, name);
        if value.is_empty() {
            core.new_secrets.remove(&own);
            core.secrets.set(&own, "")?;
        } else {
            core.new_secrets.insert(own, value.to_owned());
        }
        let place = core.index.state.projects.get(&project);
        let place = place.map_or("a project", |project| &project.name);
        let what = format!("set {name} for {place}");
        self.audit(&mut core, device, &what, false);
        self.settle(&mut core)
    }

    fn cut_off(&self, core: &mut Core, device: DeviceId) {
        let gone = core.index.workers.remove(&device);
        self.shut_out(core, device);
        self.forget_receipt(core, device);
        core.index.loads.remove(&device);
        if let Some(machine) = gone.and_then(|gone| gone.machine) {
            let took_its_place = core.index.workers.iter();
            let took_its_place = took_its_place
                .filter(|(_, info)| info.machine.as_ref() == Some(&machine))
                .map(|(id, _)| *id);
            for id in took_its_place.collect::<Vec<_>>() {
                core.links.remove(&id);
            }
        }
        core.index.apps.remove(&device);
        core.forget_handed(device);
        self.0.builds_changed.notify_one();
    }

    fn audit(&self, core: &mut Core, device: DeviceId, what: &str, ongoing: bool) {
        core.used.insert(device, now_ms());
        self.note(core, device, what, ongoing);
    }

    fn note(&self, core: &Core, device: DeviceId, what: &str, ongoing: bool) {
        if let Err(error) = core.store.audit(now_ms(), device, what, ongoing) {
            meh_telemetry::report!(error, "couldn't write the audit log");
        }
    }

    pub fn audited(&self, limit: u32) -> Result<Vec<Audited>> {
        Ok(self.core().store.audited(limit)?)
    }

    pub fn link(&self, worker: DeviceId) -> (u64, mpsc::UnboundedReceiver<Order>) {
        let mut core = self.core();
        let id = core.next();
        let (orders, received) = mpsc::unbounded_channel();
        let link = Link {
            id,
            orders,
            pending: HashMap::new(),
            heard: Instant::now(),
            lent: None,
            packs: None,
        };
        core.links.insert(worker, link);
        let state = Box::new(core.index.state.clone());
        let _ = core.send(worker, None, order::State { state });
        core.send_skills(worker);
        core.pass_on(worker);
        core.tell_newest_agents(worker);
        if core.offers_release {
            core.offer_release(worker);
        }
        core.lend();
        (id, received)
    }

    pub fn pass_on(&self, notice: String) {
        let mut core = self.core();
        core.notice = Some(notice);
        self.0.builds_changed.notify_one();
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            core.pass_on(worker);
        }
    }

    pub fn offer_release(&self) {
        let mut core = self.core();
        core.offers_release = true;
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            core.offer_release(worker);
        }
    }

    pub fn unlink(&self, worker: DeviceId, link: u64) {
        let mut core = self.core();
        if core
            .links
            .get(&worker)
            .is_none_or(|current| current.id != link)
        {
            return;
        }
        self.went_offline(&mut core, worker);
    }

    fn went_offline(&self, core: &mut Core, worker: DeviceId) {
        if core.links.remove(&worker).is_none() {
            return;
        }
        core.index.loads.remove(&worker);
        if let Some(info) = core.index.workers.get_mut(&worker) {
            (info.online, info.gone_ms) = (false, Some(now_ms()));
            let info = info.clone();
            if let Err(error) = core.store.put_worker(worker, &info) {
                meh_telemetry::report!(error, "couldn't save when a device left");
            }
            self.tell(News::Worker {
                worker,
                info: Box::new(info),
            });
            self.0.builds_changed.notify_one();
        }
        self.wake(core, worker, &Wake::News(ThreadNews::Offline));
    }

    pub fn drop_silent(&self) {
        let silent = |link: &Link| link.heard.elapsed() > WORKER_SILENCE;
        let gone: Vec<_> = {
            let core = self.core();
            core.links
                .iter()
                .filter(|(_, l)| silent(l))
                .map(|(id, l)| (*id, l.id))
                .collect()
        };
        gone.into_iter()
            .for_each(|(worker, link)| self.unlink(worker, link));
    }

    fn wake(&self, core: &Core, worker: DeviceId, wake: &Wake) {
        for (thread, watched) in &core.watches {
            if core
                .index
                .threads
                .get(thread)
                .is_some_and(|listed| listed.worker == worker)
            {
                let _ = watched.wake.send(wake.clone());
            }
        }
    }

    pub fn report(&self, worker: DeviceId, link: u64, reports: Vec<Report>) -> Result<bool> {
        let mut core = self.core();
        match core.links.get_mut(&worker) {
            Some(current) if current.id == link => current.heard = Instant::now(),
            _ => return Ok(false),
        }
        for report in reports {
            self.take(&mut core, worker, report)?;
        }
        Ok(true)
    }

    fn take(&self, core: &mut Core, worker: DeviceId, report: Report) -> Result<()> {
        let owns = |core: &Core, thread: ThreadId| {
            core.index
                .threads
                .get(&thread)
                .is_none_or(|listed| listed.worker == worker)
        };
        match report {
            Report::Hello {
                info,
                threads,
                projects,
                profiles,
            } => {
                self.set_info(core, worker, info)?;
                self.take_in(core, projects)?;
                let used = threads.values().map(|(_, summary)| summary.profile);
                self.take_in_profiles(core, worker, profiles, &used.collect())?;
                let gone =
                    core.index.threads.iter().filter(|(id, listed)| {
                        listed.worker == worker && !threads.contains_key(id)
                    });
                for thread in gone.map(|(id, _)| *id).collect::<Vec<_>>() {
                    self.forget(core, thread)?;
                }
                let deletions = core.store.deletions(worker)?;
                for (thread, (project, summary)) in threads {
                    if owns(core, thread) && !deletions.contains(&thread) {
                        self.list(
                            core,
                            thread,
                            Listed {
                                worker,
                                project,
                                summary,
                            },
                        )?;
                    }
                }
                for thread in deletions {
                    let what = order::Thread {
                        thread,
                        command: ThreadCommand::Delete.into(),
                    };
                    let _ = core.send(worker, None, what);
                }
                let watched = core.watches.keys().copied().filter(|id| {
                    core.index
                        .threads
                        .get(id)
                        .is_some_and(|listed| listed.worker == worker)
                });
                for thread in watched.collect::<Vec<_>>() {
                    let _ = core.send(
                        worker,
                        None,
                        order::Watch {
                            thread,
                            watch: true,
                        },
                    );
                }
                self.archive_along(core, |_, child| child.worker == worker);
                self.catch_up_on_prs(core, worker);
                self.wake(core, worker, &Wake::Back);
            }
            Report::Info { info } => self.set_info(core, worker, info)?,
            Report::Load { load } => {
                core.index.loads.insert(worker, load.clone());
                self.tell(News::Load { worker, load });
            }
            Report::Answer { order, result } => {
                let link = core.links.get_mut(&worker);
                if let Some(reply) = link.and_then(|link| link.pending.remove(&order)) {
                    let _ = reply.send(result);
                }
            }
            Report::Thread {
                thread,
                project,
                summary,
            } if owns(core, thread) => {
                self.list(
                    core,
                    thread,
                    Listed {
                        worker,
                        project,
                        summary: *summary,
                    },
                )?;
            }
            Report::ThreadGone { thread } if owns(core, thread) => {
                core.store.deleted(thread)?;
                self.forget(core, thread)?;
            }
            Report::Event { thread, event } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Event { event }));
                }
            }
            Report::Live { thread, live } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Live { live }));
                }
            }
            Report::Quota { profile, readings } => self.quota(core, profile, readings),
            Report::Ask { ask, what } => {
                let gateway = self.clone();
                tokio::spawn(async move {
                    let result = gateway.answer(worker, what).await;
                    let _ = gateway
                        .core()
                        .send(worker, None, order::Answered { ask, result });
                });
            }
            Report::Terminal { terminal, chunk } => {
                if let Some(watchers) = core.terminals.get(&terminal) {
                    let _ = watchers.send(chunk);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn set_info(&self, core: &mut Core, worker: DeviceId, mut info: WorkerInfo) -> Result<()> {
        (info.online, info.gone_ms) = (true, None);
        core.store.put_worker(worker, &info)?;
        core.index.workers.insert(worker, info.clone());
        self.show_whats_held(core, worker)?;
        self.0.restarted.send_replace(());
        core.heard_of_builds(worker, &info);
        self.settle_if_current(core, worker, now_ms())?;
        self.0.builds_changed.notify_one();
        core.lend();
        let unknown = |id: &_| {
            core.shared
                .state()
                .projects
                .get(id)
                .is_some_and(|p| p.remote.is_none())
        };
        let remotes: Vec<_> = info
            .remotes
            .clone()
            .into_iter()
            .filter(|(id, _)| unknown(id) && core.may_say_the_remote_of(worker, *id))
            .collect();
        self.tell(News::Worker {
            worker,
            info: Box::new(info),
        });
        for (id, remote) in remotes {
            let remote = Some(remote);
            self.decide(core, vec![Op::ProjectRemote { id, remote }])?;
        }
        Ok(())
    }

    fn list(&self, core: &mut Core, thread: ThreadId, mut listed: Listed) -> Result<()> {
        core.show_if_held(thread, &mut listed);
        if core.index.threads.get(&thread) == Some(&listed) {
            return Ok(());
        }
        core.store.put_thread(thread, &listed)?;
        let archived = |listed: &Listed| listed.summary.archived.is_some();
        let is = archived(&listed);
        let before = core.index.threads.insert(thread, listed.clone());
        let was = before.as_ref().is_some_and(archived);
        self.tell(News::Thread {
            thread,
            listed: Box::new(listed),
        });
        self.thread_changed(core, thread, before.as_ref().map(|before| &before.summary))?;
        if is && !was {
            self.archive_along(core, |parent, _| parent == thread);
        }
        Ok(())
    }

    fn archive_along(&self, core: &mut Core, among: impl Fn(ThreadId, &Listed) -> bool) {
        let threads = &core.index.threads;
        let due = threads.iter().filter_map(|(id, child)| {
            let above = child.summary.parent?;
            let parent = threads.get(&above)?;
            let before = child.summary.last_active_ms <= parent.summary.archived_at_ms?;
            let left = parent.worker != child.worker && child.summary.archived.is_none();
            (before && left && among(above, child)).then_some((child.worker, *id))
        });
        for (worker, thread) in due.collect::<Vec<_>>() {
            let _ = core.send(worker, None, order::ArchiveWithParent { thread });
        }
    }

    fn take_in(&self, core: &mut Core, known: BTreeMap<ProjectId, KnownProject>) -> Result<()> {
        for (id, repository) in known {
            let state = &core.index.state;
            let is_known = adding::project_there(state, id, None, &repository).is_some();
            let is_gone = core.shared.is_project_gone(id);
            if is_known || is_gone || repository.name.trim().is_empty() {
                continue;
            }
            let ops = adding::new_project(state, id, repository);
            self.add(core, ops)?;
        }
        Ok(())
    }

    fn take_in_profiles(
        &self,
        core: &mut Core,
        worker: DeviceId,
        known: BTreeMap<ProfileId, Profile>,
        used: &BTreeSet<ProfileId>,
    ) -> Result<()> {
        for (id, profile) in known {
            let state = &core.index.state;
            if state.profiles.contains_key(&id) || core.shared.is_profile_gone(id) {
                continue;
            }
            let there = state.profile_of(profile.harness, &profile.account);
            if there.is_some() && !used.contains(&id) {
                continue;
            }
            let name = match there {
                Some(_) => format!("{}, on {}", profile.name, core.device_name(worker)),
                None => adding::free_name(state, &profile),
            };
            let (harness, account) = (profile.harness, profile.account);
            let new = NewAccount {
                id,
                harness,
                account,
            };
            self.add(core, adding::new_profile(new, name))?;
        }
        Ok(())
    }

    pub async fn add_project(&self, device: DeviceId, add: AddProject) -> Result<ProjectId> {
        let AddProject { id, from } = add;
        match from {
            ProjectSource::New(new) => self.make_project(device, id, new).await,
            ProjectSource::Folder { worker, path } => {
                self.add_folder(device, id, worker, path).await
            }
            ProjectSource::Remote { remote } => {
                let remote = remote.trim().to_owned();
                let name = repository_name(&remote).to_owned();
                if name.is_empty() || !remote.contains(['/', ':']) {
                    return Err(Failure::from("that isn't a repository's address").into());
                }
                let remote = Some(remote);
                let repository = KnownProject { name, remote };
                let mut core = self.changing()?;
                core.only_clients(device, "add a project")?;
                match adding::project_there(&core.index.state, id, None, &repository) {
                    Some(there) => Ok(there),
                    None => self.add_repository(&mut core, device, id, repository),
                }
            }
        }
    }

    fn turn_to_add(
        &self,
        device: DeviceId,
        worker: DeviceId,
    ) -> Result<Arc<tokio::sync::Mutex<()>>> {
        let mut core = self.changing()?;
        core.only_clients(device, "add a project")?;
        if !core.is_worker(worker) {
            return Err(GatewayError::Offline(core.device_name(worker)));
        }
        Ok(core.adding.entry(worker).or_default().clone())
    }

    async fn add_folder(
        &self,
        device: DeviceId,
        id: ProjectId,
        worker: DeviceId,
        path: String,
    ) -> Result<ProjectId> {
        let turn = self.turn_to_add(device, worker)?;
        let _one_at_a_time = turn.lock().await;
        let look = order::LookAtFolder { path };
        let SeenFolder {
            path,
            repository,
            used_for,
        } = self.soon(worker, self.order(worker, device, look)).await?;
        let mut told = None;
        loop {
            let project = {
                let mut core = self.changing()?;
                core.only_clients(device, "add a project")?;
                let there = adding::project_there(&core.index.state, id, used_for, &repository);
                match there {
                    Some(there) if told == Some(there) => return Ok(there),
                    None if told == Some(id) => {
                        return self.add_repository(&mut core, device, id, repository);
                    }
                    there => there.unwrap_or(id),
                }
            };
            let path = path.clone();
            let checkout = for_worker::Checkout { project, path };
            let telling = self.command_worker(device, worker, checkout.into());
            self.soon(worker, telling).await?;
            told = Some(project);
        }
    }

    async fn soon<T>(
        &self,
        worker: DeviceId,
        answer: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let answered = tokio::time::timeout(FOLDER_LIMIT, answer).await;
        answered.map_err(|_| GatewayError::TooSlow(self.core().device_name(worker)))?
    }

    fn add_repository(
        &self,
        core: &mut Core,
        device: DeviceId,
        id: ProjectId,
        repository: KnownProject,
    ) -> Result<ProjectId> {
        if core.shared.is_project_gone(id) {
            return Err(Failure::from("that project was removed. Add it again").into());
        }
        let ops = adding::new_project(&core.index.state, id, repository);
        self.add_for(core, device, ops)?;
        Ok(id)
    }

    pub fn add_profiles(&self, device: DeviceId, add: AddProfiles) -> Result<Vec<ProfileId>> {
        let mut core = self.changing()?;
        core.only_clients(device, "add a profile")?;
        let is_gone = |new: &NewAccount| core.shared.is_profile_gone(new.id);
        if add.accounts.iter().any(is_gone) {
            return Err(Failure::from("that profile was removed. Add it again").into());
        }
        let (ids, ops) = adding::new_profiles(&core.index.state, add);
        self.add_for(&mut core, device, ops)?;
        Ok(ids)
    }

    fn forget(&self, core: &mut Core, thread: ThreadId) -> Result<()> {
        core.store.remove_thread(thread)?;
        self.unlist(core, thread);
        Ok(())
    }

    fn unlist(&self, core: &mut Core, thread: ThreadId) {
        core.index.threads.remove(&thread);
        self.forget_notifications(core, thread);
        if let Some(watched) = core.watches.get(&thread) {
            let _ = watched.wake.send(Wake::News(ThreadNews::Gone));
        }
        self.tell(News::ThreadGone { thread });
    }

    fn quota(&self, core: &mut Core, profile: ProfileId, readings: Vec<Reading>) {
        let held = core.index.quotas.entry(profile).or_default();
        for new in readings {
            match held
                .iter_mut()
                .find(|r| r.limit == new.limit && r.window == new.window)
            {
                Some(old) if old.as_of_ms > new.as_of_ms => {}
                Some(old) => *old = new,
                None => held.push(new),
            }
        }
        let readings = held.clone();
        if let Err(error) = core.store.put_quota(profile, &readings) {
            meh_telemetry::report!(error, "couldn't save a quota");
        }
        self.tell(News::Quota { profile, readings });
    }

    async fn order<R: Request + Into<What>>(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        request: R,
    ) -> Result<R::Reply> {
        let answer = self.relay(worker, device, request).await?;
        Ok(read::<R>(answer)?)
    }

    async fn relay(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        what: impl Into<What>,
    ) -> Result<Value> {
        let (wait, name) = {
            let mut core = self.core();
            (
                core.send(worker, device.into(), what)?,
                core.device_name(worker),
            )
        };
        match tokio::time::timeout(ORDER_LIMIT, wait).await {
            Ok(Ok(answer)) => Ok(answer?),
            Ok(Err(_)) => Err(GatewayError::Offline(name)),
            Err(_) => Err(GatewayError::TooSlow(name)),
        }
    }

    fn worker_of(&self, thread: ThreadId) -> Result<DeviceId> {
        let core = self.core();
        Ok(core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker)
    }

    pub async fn start(&self, device: DeviceId, start: StartThread) -> Result<ThreadId> {
        self.audit(
            &mut self.core(),
            device,
            &format!("started thread {}", start.id),
            false,
        );
        let id = start.id;
        self.begin(Some(device), start, None).await?;
        Ok(id)
    }

    async fn begin(
        &self,
        device: Option<DeviceId>,
        mut start: StartThread,
        from: Option<Commits>,
    ) -> Result<DeviceId> {
        let id = start.id;
        let worker = {
            let mut core = self.core();
            let known = core.index.threads.get(&id).map(|listed| listed.worker);
            let worker = match known.or_else(|| core.placed.get(&id).copied()) {
                Some(worker) => worker,
                None => place::pick_or_wait_for_a_sign_in(
                    &core.index,
                    start.project,
                    start.profile,
                    &start.on,
                )
                .map_err(Failure::from)?,
            };
            core.placed.insert(id, worker);
            worker
        };
        start.on = Where::Computer { id: worker };
        let order = order::Start {
            start: Box::new(start),
            from,
        };
        let result = self.relay_once_its_back(worker, device, order).await;
        if let Err(GatewayError::Worker(_)) = &result {
            self.core().placed.remove(&id);
        }
        read::<order::Start>(result?)?;
        Ok(worker)
    }

    async fn profiles(
        &self,
        asker: DeviceId,
        project: ProjectId,
        only: Option<ProfileId>,
    ) -> Vec<UsableProfile> {
        let asked: Vec<_> = {
            let core = self.core();
            let all = place::profiles(&core.index, project).into_iter();
            let all = all.filter(|(id, _)| only.is_none_or(|only| only == *id));
            all.map(|(id, devices)| {
                let profile = &core.index.state.profiles[&id];
                let usable = UsableProfile {
                    id,
                    name: profile.name.clone(),
                    harness: profile.harness,
                    devices: devices.iter().map(|its| core.device_name(*its)).collect(),
                    models: vec![],
                    no_models_because: None,
                };
                let is_online = |its: &&DeviceId| core.index.workers[*its].online;
                let mut online = devices.iter().filter(is_online).copied();
                let first = online.clone().next();
                (usable, online.find(|its| *its == asker).or(first))
            })
            .collect()
        };
        let reading = asked.into_iter().map(|(mut usable, on)| {
            let gateway = self.clone();
            tokio::spawn(async move {
                match gateway.models(on, usable.id).await {
                    Ok(models) => usable.models = models,
                    Err(why) => usable.no_models_because = Some(why),
                }
                usable
            })
        });
        let mut all = vec![];
        for one in reading.collect::<Vec<_>>() {
            all.extend(one.await);
        }
        all
    }

    async fn models(
        &self,
        on: Option<DeviceId>,
        profile: ProfileId,
    ) -> std::result::Result<Vec<Model>, String> {
        let on = on.ok_or("every device it's signed in on is offline")?;
        let asked = self.ask_worker(None, on, for_worker::Models { profile });
        let asked = tokio::time::timeout(MODELS_LIMIT, asked).await;
        let slow = |_| GatewayError::TooSlow(self.core().device_name(on)).to_string();
        asked.map_err(slow)?.map_err(|error| error.to_string())
    }

    async fn answer(&self, worker: DeviceId, what: Ask) -> Answer {
        self.may_ask(worker, &what)?;
        match what {
            Ask::Computers(computers) => {
                answer_now(computers, |its| fine(self.known_computers(its.project)))
            }
            Ask::Profiles(profiles) => {
                answer(profiles, async |its| {
                    fine(self.profiles(worker, its.project, its.only).await)
                })
                .await
            }
            Ask::Threads(threads) => {
                answer_now(threads, |its| fine(self.known_threads(its.project)))
            }
            Ask::Start(start) => {
                answer(start, async |ask::Start { start, from }| {
                    let did = format!("started subthread {}", start.id);
                    self.note(&self.core(), worker, &did, false);
                    self.begin(None, *start, Some(from)).await
                })
                .await
            }
            Ask::Thread(ask::Thread { thread, command }) => {
                let worker = self.worker_of(thread)?;
                Ok(self
                    .pass_to_thread(worker, None, thread, command.into())
                    .await?)
            }
            Ask::Describe(describe) => self.relay_to_thread(describe.thread, describe).await,
            Ask::Commits(commits) => self.relay_to_thread(commits.thread, commits).await,
            Ask::Finished(finished) => self.pass_on_news(finished).await,
            Ask::Search(search) => {
                answer(search, async |its| {
                    let mut answers = self.search(None, &its.search);
                    let mut searched = Searched::default();
                    while let Some(results) = answers.recv().await {
                        searched.take(results);
                    }
                    fine(searched)
                })
                .await
            }
            Ask::Pr(pr) => {
                answer(pr, async |its| {
                    let at_most = Duration::from_millis(its.at_most_ms);
                    self.pr_for(worker, &its.pr, at_most).await
                })
                .await
            }
            Ask::OpenPr(open) => answer(open, |its| self.open_pr(worker, *its.new)).await,
            Ask::ChangePr(change) => {
                answer(change, async |its| {
                    self.change_pr(worker, &its.pr, its.change).await
                })
                .await
            }
            Ask::GitHubToken(token) => answer_now(token, |_| fine(())),
        }
    }

    async fn pass_on_news(&self, news: order::Finished) -> Answer {
        let gives_up_when_told = news.finished.line.is_some();
        match self.relay_to_thread(news.finished.parent, news).await {
            Err(gone) if gone.kind == FailureKind::NoThread && !gives_up_when_told => {
                written::<order::Finished>(())
            }
            answer => answer,
        }
    }

    fn has_heard_from_all(&self) -> bool {
        let core = self.core();
        let mut devices = core.index.state.devices.iter();
        devices.all(|(id, device)| {
            device.kind != DeviceKind::Computer || core.index.workers.contains_key(id)
        })
    }

    async fn relay_to_thread(&self, thread: ThreadId, what: impl Into<What>) -> Answer {
        match self.worker_of(thread) {
            Ok(worker) => Ok(self.relay(worker, None, what).await?),
            Err(_) if !self.has_heard_from_all() => Err(Failure::new(
                FailureKind::Unreachable,
                "a device that may have that thread hasn't linked yet",
            )),
            Err(gone) => Err(gone.into()),
        }
    }

    fn known_computers(&self, project: ProjectId) -> Vec<KnownComputer> {
        let core = self.core();
        let gone = |id: DeviceId| core.index.workers.get(&id)?.gone_ms;
        let all = place::computers(&core.index, project).into_iter();
        let known = |its: Computer| KnownComputer {
            gone_ms: gone(its.id),
            its,
        };
        all.map(known).collect()
    }

    fn known_threads(&self, project: ProjectId) -> BTreeMap<ThreadId, KnownThread> {
        let core = self.core();
        let its = core.index.threads.iter();
        let its = its.filter(|(_, listed)| listed.project == project);
        let known = |(id, listed): (&ThreadId, &Listed)| {
            let worker = core.index.workers.get(&listed.worker);
            let branch = worker.and_then(|its| its.branches.get(id)).cloned();
            let listed = listed.clone();
            (*id, KnownThread { listed, branch })
        };
        its.map(known).collect()
    }

    pub async fn command(
        &self,
        device: DeviceId,
        thread: ThreadId,
        command: ForThread,
    ) -> Result<Value> {
        self.may_command(device, &command)?;
        let worker = self.worker_of(thread)?;
        self.core().note_click(worker, thread, &command, now_ms());
        match command {
            ForThread::ThreadCommand(ThreadCommand::Send { .. }) => {
                self.core().only_up_to_date(worker)?;
            }
            ForThread::ThreadCommand(ThreadCommand::Read { upto }) => {
                self.read_thread(device, thread, upto).await?;
                return Ok(Value::Null);
            }
            ForThread::ThreadCommand(ThreadCommand::Unread) if self.put_back(thread)? => {
                return Ok(Value::Null);
            }
            _ => {}
        }
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let title = core
                .index
                .threads
                .get(&thread)
                .map_or("", |listed| &listed.summary.title);
            let what = format!("{did} thread {thread} \"{title}\"");
            self.audit(core, device, &what, command.is_ongoing());
        }
        let deleting = command == ThreadCommand::Delete.into();
        let below: Vec<_> = if deleting || command == ThreadCommand::Restore.into() {
            let threads = &self.core().index.threads;
            let below = family(threads, thread)
                .into_iter()
                .map(|id| (id, &threads[&id]));
            let follows =
                |child: &Listed| deleting || child.summary.archived == Some(Archived::WithParent);
            below
                .filter(|(_, child)| follows(child))
                .map(|(id, child)| (id, child.worker))
                .collect()
        } else {
            vec![]
        };
        let result = self
            .tell_thread(worker, device, thread, command.clone())
            .await?;
        for (child, worker) in below {
            if let Err(error) = self
                .tell_thread(worker, device, child, command.clone())
                .await
            {
                tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %child, "a subthread didn't follow its parent");
            }
        }
        Ok(result)
    }

    async fn tell_thread(
        &self,
        worker: DeviceId,
        device: DeviceId,
        thread: ThreadId,
        command: ForThread,
    ) -> Result<Value> {
        let deleting = command == ThreadCommand::Delete.into();
        match self.pass_to_thread(worker, device, thread, command).await {
            Err(GatewayError::Offline(_)) if deleting => {
                let mut core = self.core();
                core.store.delete_later(thread, worker)?;
                self.unlist(&mut core, thread);
                Ok(Value::Null)
            }
            result => result,
        }
    }

    async fn pass_to_thread(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        thread: ThreadId,
        mut command: ForThread,
    ) -> Result<Value> {
        let is_said = match &mut command {
            ForThread::ThreadCommand(ThreadCommand::Send { id, .. }) => {
                id.get_or_insert_with(|| MessageId::made_at(now_ms()));
                true
            }
            _ => false,
        };
        let device = device.into();
        let order = order::Thread { thread, command };
        match is_said {
            true => self.relay_once_its_back(worker, device, order).await,
            false => self.relay(worker, device, order).await,
        }
    }

    pub async fn ask_worker<R: Request + Into<WorkerCommand>>(
        &self,
        device: impl Into<Option<DeviceId>>,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        let command = request.into();
        let answer = self
            .relay(worker, device, order::Worker { command })
            .await?;
        Ok(read::<R>(answer)?)
    }

    pub async fn command_worker(
        &self,
        device: DeviceId,
        worker: DeviceId,
        command: WorkerCommand,
    ) -> Result<Value> {
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let what = format!("{did} on {}", core.device_name(worker));
            self.audit(core, device, &what, command.is_ongoing());
        }
        let key = match &command {
            WorkerCommand::SetKey(for_worker::SetKey { harness, key }) => {
                match Account::key(key.0.trim()) {
                    Account::ApiKey { ends, .. } => {
                        Some((key_name(*harness, &ends), key.0.trim().to_owned()))
                    }
                    Account::Subscription { .. }
                    | Account::ChatGpt { .. }
                    | Account::AgentPlatform { .. }
                    | Account::OnDevice { .. } => None,
                }
            }
            _ => None,
        };
        let reply = self
            .relay(worker, device, order::Worker { command })
            .await?;
        if let Some((name, key)) = key {
            let mut core = self.changing()?;
            core.new_secrets.insert(name, key);
            self.settle(&mut core)?;
        }
        Ok(reply)
    }

    pub async fn blob(
        &self,
        device: DeviceId,
        thread: ThreadId,
        blob: BlobId,
    ) -> Result<BlobReply> {
        let blob = order::Blob { thread, blob };
        self.order(self.worker_of(thread)?, device, blob).await
    }

    pub async fn events(
        &self,
        device: DeviceId,
        thread: ThreadId,
        after: u64,
        limit: usize,
        brief: bool,
    ) -> Result<Vec<Event>> {
        let read = order::Read {
            thread,
            after,
            limit: limit.min(PAGE),
            brief,
        };
        let page = self.order(self.worker_of(thread)?, device, read).await?;
        Ok(in_brief(page, brief))
    }

    pub async fn turns(
        &self,
        device: DeviceId,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<TurnPage> {
        let turns = order::Turns {
            thread,
            before,
            limit: limit.clamp(1, MOST_TURNS),
        };
        self.order(self.worker_of(thread)?, device, turns).await
    }

    pub async fn turn(&self, device: DeviceId, thread: ThreadId, at: u64) -> Result<Option<Turn>> {
        let turn = order::Turn { thread, at };
        self.order(self.worker_of(thread)?, device, turn).await
    }

    fn terminal(&self, terminal: &str) -> broadcast::Receiver<TerminalChunk> {
        let mut core = self.core();
        core.terminals
            .retain(|_, watchers| watchers.receiver_count() > 0);
        let watchers = core.terminals.entry(terminal.to_owned());
        watchers
            .or_insert_with(|| broadcast::channel(256).0)
            .subscribe()
    }

    fn watch(&self, thread: ThreadId) -> Result<Watching> {
        let mut core = self.core();
        let worker = core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker;
        let watched = core.watches.entry(thread).or_insert_with(|| Watched {
            apps: 0,
            wake: broadcast::channel(1024).0,
        });
        watched.apps += 1;
        let (first, wake) = (watched.apps == 1, watched.wake.subscribe());
        if first {
            let _ = core.send(
                worker,
                None,
                order::Watch {
                    thread,
                    watch: true,
                },
            );
        }
        drop(core);
        Ok(Watching {
            gateway: self.clone(),
            thread,
            worker,
            wake,
        })
    }

    async fn follow(
        &self,
        device: DeviceId,
        thread: ThreadId,
        asked: Asked,
        out: mpsc::Sender<ThreadNews>,
        mut asked_by: Option<String>,
    ) -> Result<()> {
        let mut watching = self.watch(thread)?;
        let brief = asked.brief || asked.turns.is_some();
        let mut last = asked.after;
        loop {
            let (span, from) = (catching_up(asked_by.take().as_deref()), last);
            let caught_up = self.catch_up(device, thread, (&mut last, asked), &out);
            let caught_up = caught_up.instrument(span.clone()).await;
            span.record("meh.events", last - from);
            let state = match caught_up {
                Ok(()) => ThreadNews::CaughtUp,
                Err(GatewayError::Offline(_)) => {
                    meh_telemetry::failed(&span, "offline");
                    ThreadNews::Offline
                }
                Err(error) => return Err(error),
            };
            drop(span);
            if out.send(state).await.is_err() {
                return Ok(());
            }
            loop {
                let wake = tokio::select! {
                    wake = watching.wake.recv() => wake,
                    () = out.closed() => return Ok(()),
                };
                let news = match wake {
                    Ok(Wake::News(ThreadNews::Event { event })) if brief => ThreadNews::Event {
                        event: event.brief(),
                    },
                    Ok(Wake::News(news)) => news,
                    Ok(Wake::Back) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                };
                if let ThreadNews::Event { event } = &news {
                    if event.seq <= last {
                        continue;
                    }
                    if event.seq != last + 1 {
                        break;
                    }
                    last = event.seq;
                }
                let gone = news == ThreadNews::Gone;
                if out.send(news).await.is_err() || gone {
                    return Ok(());
                }
            }
        }
    }

    fn is_far_behind(&self, thread: ThreadId, last: u64) -> Result<bool> {
        let core = self.core();
        let listed = core.index.threads.get(&thread);
        let newest = listed.ok_or(GatewayError::NoThread)?.summary.seq;
        Ok(last == 0 || newest.saturating_sub(last) > PAGE as u64)
    }

    async fn catch_up(
        &self,
        device: DeviceId,
        thread: ThreadId,
        (last, asked): (&mut u64, Asked),
        out: &mpsc::Sender<ThreadNews>,
    ) -> Result<()> {
        if let Some(limit) = asked.turns
            && self.is_far_behind(thread, *last)?
        {
            match self.turns(device, thread, None, limit).await {
                Ok(page) => {
                    *last = page.summary.seq;
                    let page = Box::new(page);
                    if out.send(ThreadNews::Turns { page }).await.is_err() {
                        return Ok(());
                    }
                }
                Err(GatewayError::Worker(why)) => {
                    tracing::info!("exception.message" = %why, "sending a thread by events");
                }
                Err(error) => return Err(error),
            }
        }
        let brief = asked.brief || asked.turns.is_some();
        loop {
            let page = self.events(device, thread, *last, PAGE, brief).await?;
            let Some(end) = page.last() else {
                return Ok(());
            };
            *last = end.seq;
            for event in page {
                if out.send(ThreadNews::Event { event }).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Asked {
    after: u64,
    brief: bool,
    turns: Option<usize>,
}

fn catching_up(asked_by: Option<&str>) -> Span {
    tracing::info_span!(
        "catch_up",
        sentry.op = "meh.catch_up",
        sentry.name = "catch up",
        sentry.trace = meh_telemetry::resume(asked_by),
        otel.status_code = Empty,
        "error.type" = Empty,
        meh.events = Empty,
    )
}

struct Watching {
    gateway: Gateway,
    thread: ThreadId,
    worker: DeviceId,
    wake: broadcast::Receiver<Wake>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut core = self.gateway.core();
        let Some(watched) = core.watches.get_mut(&self.thread) else {
            return;
        };
        watched.apps -= 1;
        if watched.apps == 0 {
            core.watches.remove(&self.thread);
            let what = order::Watch {
                thread: self.thread,
                watch: false,
            };
            let _ = core.send(self.worker, None, what);
        }
    }
}

fn already_there(index: &Index, machine: Option<&str>) -> Option<String> {
    let machine = machine?;
    let same = |info: &WorkerInfo| info.online && info.machine.as_deref() == Some(machine);
    let (id, _) = index.workers.iter().find(|(_, info)| same(info))?;
    index
        .state
        .devices
        .get(id)
        .map(|device| device.name.clone())
}

fn another_name(state: &State, device: &Introduction) -> Option<String> {
    let taken = |name: &str| {
        let mut others = state.devices.iter();
        others
            .any(|(id, other)| *id != device.id && other.kind == device.kind && other.name == name)
    };
    let mut names = (2..).map(|n| format!("{} {n}", device.name));
    taken(&device.name)
        .then(|| names.find(|name| !taken(name)))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aside::tests::{goes_on_while_locked, locked};
    use meh_link::{pairing::Joining, shared::McpServer};
    use meh_proto::{
        event::{EventKind, ModelChoice},
        hlc::Clock,
        profile::Account,
        thread::Summary,
    };
    use rusqlite::Connection;

    struct Bench {
        gateway: Gateway,
        clock: Clock,
    }

    impl Bench {
        fn new() -> Self {
            let folder = format!("meh-unsaved-{:x}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            let own = DeviceId::made_at(1);
            let gateway = Gateway::open(&folder, own, DeviceKey::generate(), "atlas").unwrap();
            let clock = Clock::new(own);
            Self { gateway, clock }
        }

        fn sign(&mut self, op: Op, at_ms: u64) -> Signed {
            let stamp = self.clock.tick(at_ms);
            Signed::new(&Change { stamp, op }, self.gateway.key())
        }

        fn database(&self) -> PathBuf {
            self.gateway.folder().join("gateway.db")
        }

        fn refuse(&self, writes: &str) -> Connection {
            let database = Connection::open(self.database()).unwrap();
            let trigger = format!(
                "CREATE TRIGGER refuse BEFORE {writes} BEGIN SELECT RAISE(ABORT, 'disk full'); END"
            );
            database.execute_batch(&trigger).unwrap();
            database
        }

        fn after_a_restart(&self) -> (State, BTreeMap<ThreadId, Listed>) {
            let store = Store::open(&self.database()).unwrap();
            let shared = Shared::load(self.gateway.id(), store.changes().unwrap()).unwrap();
            let shared = shared.of_install(store.install().unwrap());
            (shared.state().clone(), store.threads().unwrap())
        }

        fn shown(&self) -> (State, BTreeMap<ThreadId, Listed>) {
            let index = self.gateway.index();
            (index.state, index.threads)
        }

        fn audited(&self) -> Vec<String> {
            let all = self.gateway.audited(10).unwrap().into_iter().rev();
            all.map(|it| it.what).collect()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.gateway.folder());
        }
    }

    fn allow(database: &Connection) {
        database.execute_batch("DROP TRIGGER refuse").unwrap();
    }

    fn project(id: ProjectId, name: &str) -> Op {
        let name = name.to_owned();
        Op::Project { id, name }
    }

    #[test]
    fn a_failure_means_the_same_to_apps_and_to_agents() {
        use crate::problem::{Exit, Problem};
        use axum::{http::StatusCode, response::IntoResponse as _};
        let means = |error: &dyn Fn() -> GatewayError| {
            let problem = Problem::from(Failure::from(error()));
            assert_eq!(problem.text, error().to_string());
            (error().into_response().status(), problem.exit)
        };
        let worker = |kind| means(&|| GatewayError::Worker(Failure::new(kind, "no")));
        let offline = (StatusCode::SERVICE_UNAVAILABLE, Exit::Unreachable);
        assert_eq!(means(&|| GatewayError::Offline("atlas".into())), offline);
        assert_eq!(worker(FailureKind::Unreachable), offline);
        let slow = (StatusCode::GATEWAY_TIMEOUT, Exit::TimedOut);
        assert_eq!(means(&|| GatewayError::TooSlow("atlas".into())), slow);
        assert_eq!(worker(FailureKind::TimedOut), slow);
        let refused = (StatusCode::CONFLICT, Exit::Failed);
        assert_eq!(worker(FailureKind::Other), refused);
        assert_eq!(worker(FailureKind::TooOld), refused);
        let gone = (StatusCode::NOT_FOUND, Exit::Failed);
        assert_eq!(means(&|| GatewayError::NoThread), gone);
        assert_eq!(worker(FailureKind::NoThread), gone);
    }

    #[test]
    fn a_change_that_couldnt_be_saved_leaves_nothing_behind() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let first = [bench.sign(project(ProjectId::made_at(1), "first"), now_ms())];
        let second = [bench.sign(project(ProjectId::made_at(2), "second"), now_ms())];
        let (_, mut news) = gateway.news();
        let other = locked(&bench.database());
        let error = gateway.change(own, &first).unwrap_err();
        assert!(error.to_string().contains("database is locked"), "{error}");
        assert!(news.try_recv().is_err());
        drop(other);
        assert_eq!(bench.shown(), before);

        gateway.change(own, &second).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 1);
        assert_eq!(bench.after_a_restart(), bench.shown());

        gateway.change(own, &first).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 2);
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(
            bench.audited(),
            ["added project second", "added project first"]
        );
    }

    #[test]
    fn a_list_of_changes_happens_whole_or_not_at_all() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let id = ProjectId::made_at(1);
        let remote = Some("git@github.com:acme/api.git".to_owned());
        let list = [project(id, "api"), Op::ProjectRemote { id, remote }];
        let list = list.map(|op| bench.sign(op, now_ms()));
        let database = bench.refuse("INSERT ON changes WHEN NEW.slot LIKE '%/remote'");
        let error = gateway.change(own, &list).unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        let far = bench.sign(
            project(ProjectId::made_at(2), "web"),
            now_ms() + 60 * 60 * 1000,
        );
        let error = gateway.change(own, &[list[0].clone(), far]).unwrap_err();
        assert!(matches!(error, GatewayError::Refused(Refused::Clock(_))));
        let gone = bench.sign(Op::DeviceGone { id: own }, now_ms());
        let error = gateway.change(own, &[list[0].clone(), gone]).unwrap_err();
        assert!(matches!(error, GatewayError::Worker(_)));
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(bench.audited().is_empty());

        gateway.change(own, &list).unwrap();
        assert!(gateway.index().state.projects[&id].remote.is_some());
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(
            bench.audited(),
            ["added project api", "set where api is cloned from"]
        );
    }

    #[test]
    fn a_device_that_couldnt_be_saved_can_use_its_code_again() {
        let bench = Bench::new();
        let (gateway, before) = (&bench.gateway, bench.shown());
        let code = || "K7Q4M2".parse::<Code>().unwrap();
        gateway.offer(code());
        let device = Introduction {
            id: DeviceId::made_at(2),
            key: DeviceKey::generate().public(),
            name: "atlas".into(),
            kind: DeviceKind::Computer,
        };
        let pair = || {
            let (joining, message) = Joining::start(&code());
            let own_code = false;
            let started = gateway.pair_start(&PairStart { message, own_code })?;
            let seen = gateway.certificate().fingerprint();
            let (_, confirmation) = joining.prove(&started.message, seen, &device)?;
            gateway.pair_finish(&PairFinish {
                attempt: started.attempt,
                introduction: device.clone(),
                confirmation,
                machine: None,
            })
        };
        let database = bench.refuse("INSERT ON changes WHEN NEW.slot LIKE '%/name'");
        let error = pair().unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        pair().unwrap();
        let state = gateway.index().state;
        assert_eq!(state.devices[&device.id].name, "atlas 2");
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert!(matches!(
            pair().unwrap_err(),
            GatewayError::Pairing(PairError::Expired)
        ));
    }

    #[test]
    fn an_app_with_two_connections_is_online_until_both_are_gone() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let app = DeviceId::made_at(3);
        let device = Introduction {
            id: app,
            key: DeviceKey::generate().public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        gateway.set(Op::Device { device }).unwrap();
        let opens = || gateway.app_opened(app, None, "linux".into()).unwrap();
        let is_online = || gateway.index().apps[&app].online;
        let (first, again) = (opens(), opens());
        drop(first);
        assert!(is_online());
        drop(again);
        assert!(!is_online());
    }

    fn with_a_thread(bench: &Bench) -> (DeviceId, u64, ThreadId) {
        let gateway = &bench.gateway;
        let (worker, thread) = (DeviceId::made_at(2), ThreadId::made_at(1));
        let device = Introduction {
            id: worker,
            key: DeviceKey::generate().public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        gateway.set(Op::Device { device }).unwrap();
        let created = EventKind::Created {
            title: "Fix it".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
        };
        let summary = Summary::start(&Event {
            seq: 1,
            at_ms: 0,
            kind: created,
        });
        let (link, _) = gateway.link(worker);
        let has_a_thread = Report::Hello {
            info: WorkerInfo::default(),
            threads: [(thread, (ProjectId::made_at(1), summary.unwrap()))].into(),
            projects: BTreeMap::new(),
            profiles: BTreeMap::new(),
        };
        gateway.report(worker, link, vec![has_a_thread]).unwrap();
        (worker, link, thread)
    }

    #[test]
    fn a_device_that_couldnt_be_removed_keeps_all_it_had() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (worker, ..) = with_a_thread(&bench);
        let before = bench.shown();
        assert_eq!(before.1.len(), 1);

        let database = bench.refuse("DELETE ON threads");
        let error = gateway.set(Op::DeviceGone { id: worker }).unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(gateway.is_linked(worker));
        assert!(gateway.index().workers.contains_key(&worker));

        gateway.set(Op::DeviceGone { id: worker }).unwrap();
        assert!(gateway.index().threads.is_empty());
        assert!(!gateway.index().workers.contains_key(&worker));
        assert!(!gateway.is_linked(worker));
        assert_eq!(bench.after_a_restart(), bench.shown());
        let store = Store::open(&bench.database()).unwrap();
        assert!(store.workers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_thread_that_couldnt_be_deleted_isnt_deleted_later() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (worker, link, thread) = with_a_thread(&bench);
        gateway.unlink(worker, link);
        let before = bench.shown();
        let delete = || gateway.command(gateway.id(), thread, ThreadCommand::Delete.into());
        let deletions = || {
            let store = Store::open(&bench.database()).unwrap();
            store.deletions(worker).unwrap()
        };
        let database = bench.refuse("DELETE ON threads");
        let error = delete().await.unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(deletions().is_empty());

        delete().await.unwrap();
        assert!(gateway.index().threads.is_empty());
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(deletions(), [thread]);
    }

    #[test]
    fn a_profile_isnt_saved_without_its_key_nor_loses_it() {
        let mut bench = Bench::new();
        let gateway = bench.gateway.clone();
        let (before, own) = (bench.shown(), gateway.id());
        let (harness, account) = (Harness::Codex, Account::key("sk-good-4f2a"));
        let id = ProfileId::made_at(1);
        let name = key_name(harness, "4f2a");
        let key = "sk-good-4f2a".to_owned();
        gateway.core().new_secrets.insert(name.clone(), key.clone());
        let profile = Op::Profile {
            id,
            harness,
            account,
        };
        let add = [bench.sign(profile, now_ms())];

        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        gateway.change(own, &add).unwrap_err();
        std::fs::remove_dir(&in_the_way).unwrap();
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        let database = bench.refuse("INSERT ON changes");
        gateway.change(own, &add).unwrap_err();
        allow(&database);
        let other = project(ProjectId::made_at(1), "api");
        gateway.set(other).unwrap();
        assert_eq!(gateway.core().secrets.get(&name), None);

        gateway.change(own, &add).unwrap();
        assert!(gateway.index().state.profiles.contains_key(&id));
        assert_eq!(bench.after_a_restart(), bench.shown());
        let kept = Secrets::open(&gateway.folder().join("secrets.json")).unwrap();
        assert_eq!(kept.get(&name), Some(key));
    }

    #[test]
    fn a_secret_that_couldnt_be_kept_doesnt_turn_up_later() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let id = ProjectId::made_at(1);
        gateway.set(project(id, "api")).unwrap();
        let server = |name: &str| {
            let secrets = vec!["TOKEN".to_owned()];
            let (command, args) = ("docs".to_owned(), vec![]);
            let server = McpServer::Command {
                command,
                args,
                secrets,
            };
            let project = &mut gateway.core().index.state.projects;
            let servers = &mut project.get_mut(&id).unwrap().servers;
            servers.insert(name.to_owned(), server);
        };
        let app = DeviceId::made_at(2);
        let device = Introduction {
            id: app,
            key: DeviceKey::generate().public(),
            name: "laptop".into(),
            kind: DeviceKind::App,
        };
        gateway.set(Op::Device { device }).unwrap();
        server("docs");
        let set = |value| gateway.set_secret(app, id, "TOKEN", value);
        let held = || gateway.core().secrets.get(&secret_name(id, "TOKEN"));
        set("old").unwrap();
        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        set("new").unwrap_err();
        std::fs::remove_dir(&in_the_way).unwrap();
        gateway.settle(&mut gateway.core()).unwrap();
        assert_eq!(held().as_deref(), Some("old"));
    }

    #[test]
    fn a_setting_that_was_saved_isnt_reported_as_failed() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        gateway.core().secrets.set("unused", "old").unwrap();
        let in_the_way = gateway.folder().join("secrets.new");
        std::fs::create_dir(&in_the_way).unwrap();
        gateway.set(project(ProjectId::made_at(1), "api")).unwrap();
        assert_eq!(gateway.index().state.projects.len(), 1);
        std::fs::remove_dir(&in_the_way).unwrap();
        gateway.set(project(ProjectId::made_at(2), "web")).unwrap();
        assert_eq!(gateway.core().secrets.get("unused"), None);
    }

    #[test]
    fn what_a_device_brings_is_taken_in_whole_or_asked_for_again() {
        let bench = Bench::new();
        let (gateway, before) = (&bench.gateway, bench.shown());
        let (own, id) = (gateway.id(), ProfileId::made_at(1));
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let profile = Profile {
            name: "Work".into(),
            harness: Harness::Codex,
            account,
            group: None,
        };
        let (link, _orders) = gateway.link(own);
        let hello = || Report::Hello {
            info: WorkerInfo::default(),
            threads: BTreeMap::new(),
            projects: BTreeMap::new(),
            profiles: [(id, profile.clone())].into(),
        };
        let database = bench.refuse("INSERT ON changes WHEN NEW.slot LIKE '%/name'");
        gateway.report(own, link, vec![hello()]).unwrap_err();
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        gateway.report(own, link, vec![hello()]).unwrap();
        assert_eq!(gateway.index().state.profiles[&id].name, "Work");
        assert_eq!(bench.after_a_restart(), bench.shown());
    }

    #[test]
    fn reading_a_thread_belongs_to_the_trace_of_who_opened_it() {
        let (trace, parent) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let spans = meh_telemetry::testing::spans(false, || {
            catching_up(Some(&format!("00-{trace}-{parent}-01"))).record("meh.events", 667);
        });
        assert_eq!(spans[0].trace.to_string(), trace);
        assert_eq!(spans[0].parent.unwrap().to_string(), parent);
        assert_eq!(spans[0].data["meh.events"], 667);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_slow_database_holds_up_nothing_else() {
        let folder = std::env::temp_dir().join(format!("meh-slow-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let adds = |at| {
            let gateway = gateway.clone();
            async move {
                let account = Account::Subscription {
                    email: None,
                    plan: None,
                };
                let profile = Op::Profile {
                    id: ProfileId::made_at(at),
                    harness: Harness::Codex,
                    account,
                };
                gateway.set(profile).unwrap();
            }
        };
        goes_on_while_locked(&folder.join("gateway.db"), vec![adds(1), adds(2)]).await;
        assert_eq!(gateway.index().state.profiles.len(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
