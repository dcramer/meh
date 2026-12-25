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
mod signing_in;
pub mod skills;
mod starting;
mod tags;
mod trying;
mod usage;
mod used;
mod waits;

pub use crate::proxy::At;

use crate::{
    adapter::Catalog,
    connectors::Connectors,
    harness::{Described, has_an_adapter},
    home::Home,
    log_error, machine,
    one_at_a_time::OneAtATime,
    pc,
    processes::Environment,
    proxy::Proxy,
    repository::{self, Toward},
    runner::{Runtime, ServerInventory},
    search_path, service,
    update::Updates,
    way::Way,
    words::say,
    worker::{Worker, WorkerError},
};
use accounts::Place;
pub use commands::all_wanted as commands_wanted;
use elsewhere::Asked;
use extensions::Here;
use folders::Folders;
use hardware::OwnHardware;
pub use janitor::Tried;
use lending::{Keys, Lending};
use meh_link::{
    api::{
        KnownProject, ProjectsThere, Report, ThreadsThere, UpdateThere, WorkerInfo,
        agents::AgentsThere, extensions::ExtensionsThere, order,
    },
    habitat::{HabitatsThere, Sandboxes},
    load::Load,
    shared::{Profile, State},
};
use meh_proto::{
    id::{DeviceId, ParcelId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
    readable::WithLater,
};
pub use prs::Opened;
use reporting::Reporting;
pub use reporting::{Refused, Session};
use repos::{Checkouts, Repos};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};
use trying::Trials;
pub use waits::On;

pub const NO_GATEWAY: &str = "this device has no gateway";
const KNOWN_PROFILES: &str = "profiles";
const TRY_AGAIN: Duration = Duration::from_secs(60);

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
    way: Mutex<Option<Way>>,
    skills: skills::Skills,
    found: mismatches::Found,
    trials: Trials,
    here: Here,
    hardware: OwnHardware,
    commands: commands::Commands,
    offered: Mutex<parcels::Offered>,
    receiving: Mutex<OneAtATime<(ThreadId, ParcelId)>>,
}

struct Held {
    state: State,
    has_heard_the_state: bool,
    info: WorkerInfo,
    folders: Folders,
    load: Option<Load>,
    checkouts: Checkouts,
    known: BTreeMap<ProjectId, KnownProject>,
    known_profiles: WithLater<BTreeMap<ProfileId, Profile>>,
    listed_profiles: BTreeSet<ProfileId>,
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

impl Held {
    fn knows(&self, project: ProjectId) -> Option<KnownProject> {
        self.known.get(&project).cloned().or_else(|| {
            let path = self.checkouts.of(project)?;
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
        let (own_hardware, hardware) = OwnHardware::first_look();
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
                starts_in_others: true,
                tells_of_each: true,
                ..ThreadsThere::default()
            },
            ..WorkerInfo::default()
        };
        let (state, checkouts) = (State::default(), Checkouts::load(&worker)?);
        let held = Mutex::new(Held {
            folders: Folders::new(),
            state,
            has_heard_the_state: false,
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
            keys: Keys::default(),
            signing_in: worker.setting(signing_in::KEPT)?,
            begun: signing_in::Begun::default(),
            checking: BTreeSet::new(),
            refused_in_sandboxes: BTreeSet::new(),
            described: Described::default(),
        });
        let reporting = Reporting::new(&*runtime);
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
            way: Mutex::default(),
            skills,
            found: mismatches::Found::default(),
            trials,
            here,
            hardware: own_hardware,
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
            || own.lending.is_broken()
            || own.asked.is_broken()
            || own.reporting.is_broken()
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

    pub fn heard_state(&self) -> Option<State> {
        let held = self.0.held.lock().unwrap();
        held.has_heard_the_state.then(|| held.state.clone())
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
            held.checkouts.go_with(id, to, &self.0.worker)?;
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
            .filter(|(id, _)| held.checkouts.of(**id).is_none())
            .filter_map(|(id, project)| Some((*id, project.remote.clone()?)))
            .collect();
        drop(held);
        log_error(
            "couldn't say where threads went",
            self.show_moved(&moved.unwrap_or_default()),
        );
        self.forgets_removed_servers();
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

    pub fn proxy(&self) -> &Proxy {
        &self.0.proxy
    }

    pub fn needs_node(&self) -> bool {
        let tried = self.0.trials.all_serving();
        let runs_an_adapter = || self.used_agents().into_iter().any(has_an_adapter);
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
    use crate::no_agents;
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
}
