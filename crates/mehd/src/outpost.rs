mod about;
mod accounts;
mod archiving;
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
mod lending;
mod limits;
mod links;
mod load;
mod mismatches;
pub mod models;
mod new_projects;
mod offers;
mod orders;
mod outgoing;
pub mod parcels;
mod prs;
mod pushes;
mod reporting;
mod repos;
mod sandboxes;
mod serving;
mod settings;
mod signing_in;
pub mod skills;
mod starting;
mod tags;
mod trying;
mod usage;
mod used;
mod waits;

pub use crate::mcp_proxy::ServerTarget;

use crate::{
    adapter::Catalog,
    connector_cache::ConnectorCache,
    formatting::error_string,
    gateway_client::GatewayClient,
    harness::Described,
    home::Home,
    keyed_lock::KeyedLock,
    mcp_proxy::McpProxy,
    native_agents::uses_adapter,
    processes::Environment,
    repository::Toward,
    runner::{Runtime, ServerInventory},
    search_path,
    update::Updater,
    worker::{Worker, WorkerError},
};
use about::About;
use accounts::Place;
pub use commands::all_wanted as commands_wanted;
use elsewhere::Asked;
use extensions::Here;
use folders::Folders;
use hardware::OwnHardware;
pub use janitor::Tried;
use lending::{Keys, Lending};
use meh_link::{api::order, load::Load};
use meh_proto::{
    id::{DeviceId, ParcelId, ProfileId, ThreadId},
    profile::Harness,
    readable::WithLater,
};
pub use prs::Opened;
use reporting::Reporting;
pub use reporting::{Refused, Session};
use repos::{Checkouts, Repos};
use settings::Settings;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};
pub use trying::Heard;
use trying::Trials;
pub use waits::On;

pub const NO_GATEWAY: &str = "this device has no gateway";
const TRY_AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Outpost(Arc<Inner>);

struct Inner {
    own: DeviceId,
    home: Home,
    user: PathBuf,
    mcp_proxy: McpProxy,
    connectors: ConnectorCache,
    worker: Worker,
    catalog: Arc<dyn Catalog>,
    runtime: Arc<dyn Runtime>,
    updates: Updater,
    lending: Lending,
    held: Mutex<Held>,
    measured: watch::Sender<load::Measured>,
    measures_from: Mutex<Option<Instant>>,
    github_is_off: watch::Sender<bool>,
    fixes_itself: watch::Sender<Option<bool>>,
    others: watch::Sender<BTreeMap<ThreadId, order::Others>>,
    reporting: Reporting,
    asked: Asked,
    heard_prs: tokio::sync::Mutex<prs::AllHeard>,
    agents: Notify,
    began_to_use_sandboxes: Notify,
    has_checked: Notify,
    limits_due: limits::Due,
    repos: Repos,
    making: tokio::sync::Mutex<()>,
    forgetting: tokio::sync::Mutex<()>,
    bringing_memory: Mutex<()>,
    gateway_client: Mutex<Option<GatewayClient>>,
    skills: skills::Skills,
    found: mismatches::Found,
    trials: Trials,
    here: Here,
    hardware: OwnHardware,
    commands: commands::Commands,
    offered: Mutex<parcels::Offered>,
    receiving: Mutex<KeyedLock<(ThreadId, ParcelId)>>,
}

struct Held {
    settings: Settings,
    about: About,
    folders: Folders,
    load: Option<Load>,
    checkouts: Checkouts,
    places: WithLater<Vec<Place>>,
    asked: Option<BTreeSet<Harness>>,
    models: Option<models::Models>,
    chosen: WithLater<BTreeMap<Harness, bool>>,
    trouble: Vec<String>,
    keys: Keys,
    signing_in: WithLater<Vec<signing_in::SigningIn>>,
    begun: signing_in::Begun,
    checking: BTreeSet<u64>,
    refused_in_sandboxes: BTreeSet<ProfileId>,
    described: Described,
}

impl Outpost {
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
        let clones_to = clones::shown(&repos::clones_folder(&worker, &home)?, &user);
        let here = Here::load(&worker)?;
        let (own_hardware, hardware) = OwnHardware::first_look();
        let checkouts = Checkouts::load(&worker)?;
        let held = Mutex::new(Held {
            folders: Folders::new(),
            settings: Settings::load(&worker)?,
            about: About::first(&home, hardware, clones_to, here.there()),
            load: None,
            checkouts,
            places,
            asked: None,
            models: None,
            chosen: worker.setting("agents")?,
            trouble: vec![],
            keys: Keys::default(),
            signing_in: worker.setting(signing_in::KEPT)?,
            begun: signing_in::Begun::default(),
            checking: BTreeSet::new(),
            refused_in_sandboxes: BTreeSet::new(),
            described: Described::default(),
        });
        let reporting = Reporting::new(&*runtime);
        let updates = Updater::new(&home);
        let skills = skills::Skills::new(&home, worker.setting(skills::KNOWN)?);
        let trials = Trials::new(worker.setting(trying::AGREED)?);
        let inner = Inner {
            own,
            home,
            user,
            mcp_proxy: McpProxy::default(),
            connectors: ConnectorCache::new(worker.clone()),
            worker,
            catalog,
            runtime,
            updates,
            lending: Lending::default(),
            held,
            measured: watch::Sender::default(),
            measures_from: Mutex::default(),
            github_is_off: watch::Sender::default(),
            fixes_itself: watch::Sender::default(),
            others: watch::Sender::default(),
            reporting,
            asked: Asked::default(),
            heard_prs: tokio::sync::Mutex::default(),
            agents: Notify::new(),
            began_to_use_sandboxes: Notify::new(),
            has_checked: Notify::new(),
            limits_due: limits::Due::default(),
            repos: Repos::default(),
            making: tokio::sync::Mutex::default(),
            forgetting: tokio::sync::Mutex::default(),
            bringing_memory: Mutex::default(),
            gateway_client: Mutex::default(),
            skills,
            found: mismatches::Found::default(),
            trials,
            here,
            hardware: own_hardware,
            commands: commands::Commands::default(),
            offered: Mutex::default(),
            receiving: Mutex::default(),
        };
        let outpost = Self(Arc::new(inner));
        outpost.knows_every_branch();
        outpost.knows_whats_newest();
        outpost.knows_every_screen();
        outpost.takes_up_sign_ins();
        Ok(outpost)
    }

    pub fn own(&self) -> DeviceId {
        self.0.own
    }

    pub fn home(&self) -> &Home {
        &self.0.home
    }

    pub fn user(&self) -> &std::path::Path {
        &self.0.user
    }

    pub fn is_broken(&self) -> bool {
        let own = &self.0;
        own.worker.is_broken()
            || own.held.is_poisoned()
            || own.lending.is_broken()
            || own.asked.is_broken()
            || own.reporting.is_broken()
            || own.skills.is_broken()
    }

    pub fn worker(&self) -> &Worker {
        &self.0.worker
    }

    pub fn updates(&self) -> &Updater {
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
        self.0.mcp_proxy.attach(servers);
    }

    pub fn mcp_proxy(&self) -> &McpProxy {
        &self.0.mcp_proxy
    }

    pub fn needs_node(&self) -> bool {
        let tried = self.0.trials.all_serving();
        let runs_an_adapter = || self.used_agents().into_iter().any(uses_adapter);
        !tried.is_empty()
            || !self.extensions(&self.state()).is_empty()
            || runs_an_adapter()
            || self.has_commands_that_need_node()
    }

    pub fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        let mut environment = self.0.catalog.environment(thread, port);
        environment.extend(search_path::latest());
        environment
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        content::Block,
        event::ModelChoice,
        id::{ProfileId, ProjectId},
    };

    pub(super) async fn with_a_thread(outpost: &Outpost, folder: &meh_testing::Folder) -> ThreadId {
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
            root: outpost.0.home.0.clone(),
            from: "HEAD".into(),
            parent: None,
            sender: None,
            message: None,
            content: vec![Block::text("Fix the race")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
        };
        outpost.worker().hold_turns();
        outpost.worker().create(new).await.unwrap();
        thread
    }
}
