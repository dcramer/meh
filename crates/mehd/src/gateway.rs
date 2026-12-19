mod access;
mod adding;
mod agents;
mod ages;
mod apps;
mod base;
#[cfg(test)]
mod bench;
mod builds;
mod challenges;
mod changes;
mod chatgpt;
mod chatgpt_accounts;
mod chats;
mod clicks;
mod commands;
mod components;
mod concerns;
mod connectors;
mod following;
mod for_agents;
mod git;
pub mod github;
mod handing;
pub mod http;
pub mod icons;
mod its_projects;
pub mod kept;
mod lending;
mod links;
mod load;
mod moving;
mod new_projects;
mod notifications;
mod pairing;
mod prs;
mod receipts;
mod reports;
mod repositories;
mod restarting;
mod save;
mod search;
mod sign_in;
mod skills;
mod store;
mod suspending;
mod together;
mod tokens;
mod usage;

pub use builds::folder as builds_folder;
pub use store::{Audited, StoreError};

use crate::{
    arriving::Arriving,
    aside::Aside,
    install::Sources,
    now_ms,
    secrets::{GITHUB, Secrets},
    update::Updates,
    worker::Worker,
};
use ages::Ages;
use base::{Board, Keep, board::Heard};
use builds::Builds;
use challenges::{Challenges, Used};
use following::Watched;
use kept::{Held, Kept};
use links::Links;
use meh_link::{
    answer::{Failure, FailureKind},
    api::{ConnectorKey, Index, Moved, TerminalChunk},
    keys::DeviceKey,
    pairing::{Attempt, DeviceKind, Introduction, PairError},
    release::Version,
    shared::{Op, Refused, Shared},
    tls::GatewayCertificate,
};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProjectId, ThreadId},
    pr::{PrDetail, PrId},
    profile::Harness,
};
use moving::{Expecting, Moving};
use pairing::LetIn;
use receipts::Receipts;
use save::{Components, Step, View};
pub(crate) use sign_in::random;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, MutexGuard, OnceLock, Weak},
    time::Instant,
};
use store::{Gone, Store};
use tokio::sync::{Notify, broadcast, watch};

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
    usage: usage::Book,
    worker: OnceLock<Worker>,
    updates: OnceLock<Updates>,
    arriving: tokio::sync::Mutex<BTreeMap<String, Arriving>>,
    builds_changed: Notify,
    restarted: watch::Sender<()>,
    openai: chatgpt::OpenAi,
    github: github::GitHub,
    prs: prs::Prs,
    repositories: repositories::Repositories,
    skills: skills::Skills,
    newest_agents: agents::Newest,
    packs: skills::Repositories,
    fetching_skills: tokio::sync::RwLock<()>,
    fetching_again: tokio::sync::Mutex<()>,
    listed_skills: skills::Lists,
    skills_wanted: Notify,
    agents_wanted: Notify,
    icons: icons::Icons,
    sign_ins: sign_in::SignIns,
    renewing: tokio::sync::Mutex<()>,
}

struct Core {
    shared: Shared,
    store: Store,
    index: Board,
    parts: Components,
    offer: Option<LetIn>,
    attempts: HashMap<String, Attempt>,
    used_challenges: Used,
    receipts: Receipts,
    ages: Ages,
    tokens: HashMap<String, (DeviceId, Instant)>,
    sessions: HashMap<DeviceId, watch::Sender<()>>,
    links: Links,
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
    brought_by: BTreeMap<ProjectId, DeviceId>,
    secrets: Secrets,
    new_secrets: BTreeMap<String, String>,
    keys: BTreeMap<String, ConnectorKey>,
    new_keys: BTreeMap<String, ConnectorKey>,
    signed_out: BTreeMap<ConnectorId, u64>,
    still_open: connectors::still_open::StillOpen,
    asking_for_tools: connectors::tools::Asking,
    chatgpts: HashMap<DeviceId, chatgpt::Attempt>,
    githubs: HashMap<DeviceId, github::Attempt>,
    signing_in: connectors::SigningIn,
    moving: Moving,
    expecting: Option<Expecting>,
    is_proven: bool,
    offers_release: bool,
    builds: Builds,
    notice: Option<String>,
    most_agents: BTreeMap<Harness, Version>,
    leftover: agents::leftover::Leftover,
    next: u64,
}

fn secret() -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub struct Elsewhere {
    pub openai: String,
    pub github: github::Places,
    pub agents: Sources,
    pub icons: icons::Web,
}

impl Elsewhere {
    fn usual() -> Self {
        Self {
            openai: chatgpt::OpenAi::address(),
            github: github::Places::usual(),
            agents: Sources::default(),
            icons: icons::Web::usual(),
        }
    }
}

impl Core {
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
}

impl Gateway {
    pub fn open(dir: &Path, own: DeviceId, key: DeviceKey, name: &str) -> Result<Self> {
        Self::open_with(dir, own, key, name, Elsewhere::usual())
    }

    pub fn open_with(
        dir: &Path,
        own: DeviceId,
        key: DeviceKey,
        name: &str,
        elsewhere: Elsewhere,
    ) -> Result<Self> {
        let Elsewhere {
            openai,
            github,
            agents,
            icons,
        } = elsewhere;
        let store = Store::open(&dir.join("gateway.db"))?;
        let usage = usage::Book::open(&dir.join("gateway.db"))?;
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
        let held_icons = store.kept_or_dropped(icons::KIND)?;
        let rows = notifications::Rows::open(&store)?;
        let parts = together::start::load(&store.begin(Keep::Soon)?)?;
        let index = Index {
            state: shared.state().clone(),
            newest: shared.newest(),
            threads: store.threads()?,
            workers,
            quotas: store.quotas()?,
            sign_ins: BTreeMap::new(),
            keys: BTreeMap::new(),
            signed_out: BTreeSet::new(),
            may_still_be_let_in: BTreeSet::new(),
            apps,
            loads: BTreeMap::new(),
            prs,
            github: github.account(session.as_ref()),
            skills: BTreeMap::new(),
            handouts: Some(BTreeMap::new()),
            notifications: rows.shown(&store, now_ms())?,
            newest_agents: BTreeMap::new(),
            icons: BTreeMap::new(),
            models: BTreeMap::new(),
            connector_tools: BTreeMap::new(),
        };
        let newest_skills = store.kept("skills")?;
        let made_on = store.kept(new_projects::MADE_ON)?;
        let brought_by = store.kept(adding::BROUGHT_BY)?;
        let keys = store.kept_or_dropped(connectors::keys::KIND)?;
        let signed_out = store.kept_or_dropped(connectors::signed_out::KIND)?;
        let still_open = store.kept_or_dropped(connectors::still_open::KIND)?;
        let skills = skills::InUse::open(&store)?;
        let packs =
            skills::Repositories::on(github.clone(), dir.join("skills/packs"), &newest_skills);
        let leftover = store.kept_or_dropped(agents::leftover::KIND)?;
        let builds = Builds::open(dir, &store)?;
        let receipts = Receipts::open(&store)?;
        let ages = Ages::open(&store, &Version::own(), now_ms())?;
        let core = Core {
            shared,
            store,
            index: Board::new(index),
            parts,
            offer: None,
            clicks: clicks::Clicks::default(),
            attempts: HashMap::new(),
            used_challenges: Used::default(),
            receipts,
            ages,
            tokens: HashMap::new(),
            sessions: HashMap::new(),
            links: Links::default(),
            open_apps: HashMap::new(),
            watches: HashMap::new(),
            terminals: HashMap::new(),
            used: HashMap::new(),
            rows,
            skills,
            placed: HashMap::new(),
            adding: HashMap::new(),
            made_on,
            brought_by,
            secrets,
            new_secrets: BTreeMap::new(),
            keys,
            new_keys: BTreeMap::new(),
            signed_out,
            still_open,
            asking_for_tools: connectors::tools::Asking::default(),
            chatgpts: HashMap::new(),
            githubs: HashMap::new(),
            signing_in: connectors::SigningIn::default(),
            moving: Moving::No,
            expecting: None,
            is_proven: false,
            offers_release: false,
            builds,
            notice: None,
            most_agents: BTreeMap::new(),
            leftover,
            next: 0,
        };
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
            usage,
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
            fetching_again: Default::default(),
            listed_skills: skills::Lists::default(),
            skills_wanted: Notify::new(),
            agents_wanted: Notify::new(),
            icons: icons::Icons::new(icons, held_icons, gateway),
            github,
            sign_ins: sign_in::SignIns::default(),
            renewing: Default::default(),
        });
        let gateway = Self(inner);
        together::start::show(&mut gateway.core().view());
        gateway.settle_skills(&mut gateway.core());
        gateway.make_room_for_chats(&mut gateway.core())?;
        gateway.show_sign_ins(&mut gateway.core());
        gateway.show_icons(&mut gateway.core());
        Ok(gateway)
    }

    pub fn is_broken(&self) -> bool {
        self.0.core.is_poisoned()
            || self.0.prs.is_broken()
            || self.0.github.is_broken()
            || self.0.repositories.is_broken()
            || self.0.skills.is_broken()
            || self.0.listed_skills.is_broken()
            || self.0.newest_agents.is_broken()
            || self.0.icons.is_broken()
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

    pub fn has_worker(&self, worker: Worker) {
        let _ = self.0.worker.set(worker);
    }

    pub fn worker(&self) -> Option<&Worker> {
        self.0.worker.get()
    }

    pub fn index(&self) -> Index {
        self.core().index.clone()
    }

    fn news(&self) -> (Index, broadcast::Receiver<Heard>) {
        self.core().index.follow()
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

    fn worker_of(&self, thread: ThreadId) -> Result<DeviceId> {
        let core = self.core();
        Ok(core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
