mod accounts;
mod archiving;
mod artifacts;
mod automations;
mod checkouts;
pub(crate) mod clones;
mod commands;
mod device_info;
mod event_loop;
pub mod events;
mod extension_trials;
pub mod extensions;
mod file_serving;
pub mod file_transfers;
mod folder;
mod folder_guard;
mod folders;
mod found_servers;
mod gateway_requests;
mod hardware;
mod janitor;
mod known_folders;
pub(crate) mod last_used;
mod leased_secrets;
mod leftover_processes;
mod limits;
mod links;
mod load;
mod mismatches;
pub mod models;
mod new_projects;
mod permission_outcomes;
mod port_tunnel;
mod prs;
mod pushes;
mod readiness;
mod remote_lookup;
mod reporting;
mod repos;
pub mod sandbox_host;
mod sandboxes;
mod screen_usage;
mod serving;
mod settings;
mod signing_in;
pub mod skills;
mod spaces;
mod starting;
mod suggestions;
mod tags;
mod usage;
pub mod waits;

pub use crate::mcp_proxy::{ServerSetup, ServerTarget};

use crate::{
    adapter::Catalog,
    artifact_store::WorkerArtifactStore,
    connector_cache::ConnectorCache,
    gateway_client::GatewayClient,
    harness::Described,
    mcp_proxy::McpProxy,
    processes::{self, Environment},
    repository::Toward,
    runner::{Runtime, ServerInventory},
    search_path,
    worker::{Worker, WorkerError},
};
use accounts::Place;
pub use commands::all_wanted as commands_wanted;
use device_info::DeviceInfo;
use extension_trials::ExtensionTrials;
pub use extension_trials::TrialResult;
use extensions::InstalledExtensions;
use folders::Folders;
use hardware::OwnHardware;
pub use janitor::RetryBackoff;
use leased_secrets::{KeyStatus, LentKeys};
use meh_daemon_common::{
    formatting::error_string, home::Home, keyed_lock::KeyedLock, native_agents::uses_adapter,
    update::Updater,
};
use meh_link::{api::gateway_rpc, system_load::SystemLoad};
use meh_proto::{
    compat_serde::PreserveUnknown,
    id::{DeviceId, ParcelId, ProfileId, ThreadId},
    profile::Harness,
};
pub use prs::Opened;
use readiness::GatewayReadiness;
use remote_lookup::PendingQueries;
pub use remote_lookup::ProjectThreads;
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
pub use waits::On;

pub const NO_GATEWAY: &str = "this device has no gateway";
const TRY_AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct LocalDevice(Arc<Inner>);

struct Inner {
    own: DeviceId,
    home: Home,
    user: PathBuf,
    program: Option<PathBuf>,
    mcp_proxy: McpProxy,
    connectors: ConnectorCache,
    worker: Worker,
    catalog: Arc<dyn Catalog>,
    runtime: Arc<dyn Runtime>,
    updates: Updater,
    lent_keys: LentKeys,
    held: Mutex<Held>,
    telemetry_sync: Mutex<()>,
    measured: watch::Sender<load::Measured>,
    measures_from: Mutex<Option<Instant>>,
    github_is_off: watch::Sender<bool>,
    fixes_itself: watch::Sender<Option<bool>>,
    others: watch::Sender<BTreeMap<ThreadId, gateway_rpc::Others>>,
    reporting: Reporting,
    readiness: GatewayReadiness,
    pending_queries: PendingQueries,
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
    trials: ExtensionTrials,
    installed_extensions: InstalledExtensions,
    permission_outcomes: Notify,
    hardware: OwnHardware,
    commands: commands::Commands,
    offered_transfers: Mutex<file_transfers::OfferedTransfers>,
    receiving: Mutex<KeyedLock<(ThreadId, ParcelId)>>,
    starting_below: Mutex<KeyedLock<ThreadId>>,
    recent_looks: folder::RecentLooks,
    spaces: spaces::SpacesHere,
    artifacts: WorkerArtifactStore,
    artifact_orders: tokio::sync::Mutex<()>,
}

pub const SESSION_PLACES: &str = "session_places";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionPlace {
    pub agent: Harness,
    pub folder: PathBuf,
}

struct Held {
    settings: Settings,
    device_info: DeviceInfo,
    folders: Folders,
    load: Option<SystemLoad>,
    checkouts: Checkouts,
    places: PreserveUnknown<Vec<Place>>,
    asked: Option<BTreeSet<Harness>>,
    models: Option<models::Models>,
    chosen: PreserveUnknown<BTreeMap<Harness, bool>>,
    managed: PreserveUnknown<Vec<Harness>>,
    keys: KeyStatus,
    signing_in: PreserveUnknown<Vec<signing_in::SigningIn>>,
    begun: signing_in::Begun,
    checking: BTreeSet<u64>,
    refused_in_sandboxes: BTreeSet<ProfileId>,
    described: Described,
    session_places: BTreeMap<ProfileId, SessionPlace>,
}

impl LocalDevice {
    pub fn new(
        own: DeviceId,
        home: Home,
        user: PathBuf,
        worker: Worker,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
    ) -> Result<Self, WorkerError> {
        let updates = Updater::new(&home);
        Self::with_updates(own, home, user, worker, catalog, runtime, updates)
    }

    pub(crate) fn with_updates(
        own: DeviceId,
        home: Home,
        user: PathBuf,
        worker: Worker,
        catalog: Arc<dyn Catalog>,
        runtime: Arc<dyn Runtime>,
        updates: Updater,
    ) -> Result<Self, WorkerError> {
        for folder in [
            home.worktrees(),
            home.chats(),
            home.spaces(),
            home.repositories(),
            home.accounts(),
        ] {
            std::fs::create_dir_all(folder)?;
        }
        worker.keep_files_in(home.files());
        let mut places: PreserveUnknown<Vec<Place>> = worker.setting("places")?;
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
        let managed: PreserveUnknown<Vec<Harness>> = worker.setting("managed_agents")?;
        catalog.set_managed_all(managed.iter().copied().collect());
        let clones_to = clones::shown(&repos::clones_folder(&worker, &home)?, &user);
        let installed_extensions = InstalledExtensions::load(&worker)?;
        let (own_hardware, hardware) = OwnHardware::first_look();
        let checkouts = Checkouts::load(&worker)?;
        let artifacts = WorkerArtifactStore::open(home.clone(), own)
            .map_err(|e| WorkerError::Io(std::io::Error::other(e)))?;
        let session_places = worker.setting(SESSION_PLACES)?;
        let held = Mutex::new(Held {
            folders: Folders::new(),
            settings: Settings::load(&worker, &home.0)?,
            device_info: DeviceInfo::initial(
                &home,
                hardware,
                clones_to,
                installed_extensions.there(),
            ),
            load: None,
            checkouts,
            places,
            asked: None,
            models: None,
            chosen: worker.setting("agents")?,
            managed,
            keys: KeyStatus::default(),
            signing_in: worker.setting(signing_in::KEPT)?,
            begun: signing_in::Begun::default(),
            checking: BTreeSet::new(),
            refused_in_sandboxes: BTreeSet::new(),
            described: Described::default(),
            session_places,
        });
        let reporting = Reporting::new(&*runtime);
        let skills = skills::Skills::new(&home, worker.setting(skills::KNOWN)?);
        let trials = ExtensionTrials::new(worker.setting(extension_trials::AGREED)?);
        let spaces = spaces::SpacesHere::load(&worker)?;
        let inner = Inner {
            own,
            home,
            user,
            program: std::env::current_exe().ok(),
            mcp_proxy: McpProxy::default(),
            connectors: ConnectorCache::new(worker.clone()),
            worker,
            catalog,
            runtime,
            updates,
            lent_keys: LentKeys::default(),
            held,
            telemetry_sync: Mutex::default(),
            measured: watch::Sender::default(),
            measures_from: Mutex::default(),
            github_is_off: watch::Sender::default(),
            fixes_itself: watch::Sender::default(),
            others: watch::Sender::default(),
            reporting,
            readiness: GatewayReadiness::starting(),
            pending_queries: PendingQueries::default(),
            heard_prs: tokio::sync::Mutex::default(),
            agents: Notify::new(),
            began_to_use_sandboxes: Notify::new(),
            has_checked: Notify::new(),
            limits_due: limits::Due::default(),
            repos: Repos::default(),
            making: tokio::sync::Mutex::default(),
            forgetting: tokio::sync::Mutex::default(),
            artifact_orders: tokio::sync::Mutex::default(),
            bringing_memory: Mutex::default(),
            gateway_client: Mutex::default(),
            skills,
            found: mismatches::Found::default(),
            trials,
            installed_extensions,
            permission_outcomes: Notify::new(),
            hardware: own_hardware,
            commands: commands::Commands::default(),
            offered_transfers: Mutex::default(),
            receiving: Mutex::default(),
            starting_below: Mutex::default(),
            recent_looks: folder::RecentLooks::default(),
            spaces,
            artifacts,
        };
        let local_device = Self(Arc::new(inner));
        let weak = Arc::downgrade(&local_device.0);
        local_device
            .0
            .worker
            .resolve_mcp_with(Arc::new(move |thread, mcp| {
                let inner = weak.upgrade()?;
                let device = LocalDevice(inner);
                device.0.mcp_proxy.resolve_step_mcp(&device, thread, mcp)
            }));
        let weak = Arc::downgrade(&local_device.0);
        local_device.0.worker.resolve_resource_origin_with(Arc::new(
            move |thread, server, tool, uri| {
                let inner = weak.upgrade()?;
                let device = LocalDevice(inner);
                device
                    .0
                    .mcp_proxy
                    .resolve_resource_origin(&device, thread, server, tool, uri)
            },
        ));
        let weak = Arc::downgrade(&local_device.0);
        local_device
            .worker()
            .prepare_spaces_with(Arc::new(move |space| {
                let inner = weak.upgrade().ok_or("meh is stopping")?;
                LocalDevice(inner).prepare_space(space)
            }));
        local_device.knows_every_branch();
        local_device.knows_whats_newest();
        local_device.knows_every_screen();
        local_device.takes_up_sign_ins();
        {
            let mut held = local_device.0.held.lock().unwrap();
            local_device.remember_session_places(&mut held);
        }
        Ok(local_device)
    }

    pub fn own(&self) -> DeviceId {
        self.0.own
    }

    pub(crate) async fn lock_below(&self, parent: ThreadId) -> tokio::sync::OwnedMutexGuard<()> {
        let its_turn = self.0.starting_below.lock().unwrap().get(parent);
        its_turn.lock_owned().await
    }

    pub(in crate::local_device) fn program(&self) -> Result<PathBuf, String> {
        match &self.0.program {
            Some(path) => Ok(path.clone()),
            None => std::env::current_exe()
                .map_err(|error| format!("couldn't find mehd binary: {error}")),
        }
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
            || own.lent_keys.is_broken()
            || own.pending_queries.is_broken()
            || own.reporting.is_broken()
            || own.skills.is_broken()
            || own.spaces.is_broken()
            || own.artifacts.is_broken()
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
        let mut environment = processes::environment(thread, port);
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

    pub(super) async fn with_a_thread(
        local_device: &LocalDevice,
        folder: &meh_testing::TestDir,
    ) -> ThreadId {
        with_thread(local_device, folder, ThreadId::made_at(1), None).await
    }

    pub(super) async fn with_a_subthread(
        local_device: &LocalDevice,
        folder: &meh_testing::TestDir,
        parent: ThreadId,
    ) -> ThreadId {
        with_thread(local_device, folder, ThreadId::made_at(2), Some(parent)).await
    }

    async fn with_thread(
        local_device: &LocalDevice,
        folder: &meh_testing::TestDir,
        thread: ThreadId,
        parent: Option<ThreadId>,
    ) -> ThreadId {
        let new = crate::worker::NewThread {
            sandbox: None,
            id: thread,
            title: Some("Fix race".into()),
            target: ProjectId::made_at(1).into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: folder.repository("repo"),
            is_chat: false,
            opens: None,
            root: local_device.0.home.0.clone(),
            from: "HEAD".into(),
            parent,
            sender: None,
            artifact: None,
            message: None,
            content: vec![Block::text("Fix the race")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: None,
        };
        local_device.worker().hold_turns();
        local_device.worker().create(new).await.unwrap();
        thread
    }
}
