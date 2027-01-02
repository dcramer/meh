pub(crate) mod agent_versions;
pub mod discover;
pub(crate) mod folders;
mod google;
mod npm_packages;
mod sidecar;

use crate::{
    adapter::{Reply, agents::Programs},
    harness::{Source, on_device},
    local_device::NO_GATEWAY,
    log_error,
    runner::ProgramMatch,
    search_path,
    timed_command::answer_within,
};
pub use discover::{AcpIdentityProbe, AgentInstallSpec};
use discover::{BinaryStamp, Discovered};
use folders::{InUse, NothingComes, Turns, comes_whole, is_coming};
use meh_daemon_common::{
    agent_releases::{
        NODE_VERSION, ReleaseError, current_system, declared_program, follows_npm_latest,
        npm_registry::{NpmError, NpmRegistry},
        oldest_supported,
    },
    home::Home,
    private::replaces,
    update::rollback,
};
pub use meh_harness::Program;
use meh_harness::Setup;
use meh_link::{
    api::{
        AgentVersion, NextAgent,
        agents::{AgentFile, AgentMissing, AskForAgent, ProgramSource},
    },
    release::{FetchError, Version, download},
    shared::is_newer_than,
};
use meh_proto::{
    extension::{AtNpm, Installed, NpmPackage},
    profile::Harness,
    system::System,
};
use npm_packages::NpmInstaller;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Mutex, MutexGuard, Notify, watch},
};

const UNPACKS_WITHIN: Duration = Duration::from_mins(10);
const PROGRAM: &str = "program";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

const NODE_SUMS: &str = include_str!("../../../agents/node.sums");

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("{0} doesn't start on this device")]
    Broken(String),
    #[error("MEH_AGENTS decides which one runs on this device")]
    Given,
    #[error("it isn't in the folder MEH_AGENTS points at")]
    NotGiven,
    #[error("MEH_AGENTS points at {has}, and meh needs {needs}")]
    GivenTooOld { has: Version, needs: Version },
    #[error("this device uses its own installed copy")]
    UserOwned,
    #[error("it isn't installed on this device")]
    Missing,
    #[error("it isn't installed on this device; install it from {from}")]
    MissingWithUrl { from: String },
    #[error("the copy on this device is {has}, and meh needs {needs}")]
    DiscoveredTooOld { has: Version, needs: Version },
    #[error("that isn't the program its extension says")]
    AnotherOne,
    #[error("this meh can't install programs")]
    NotHere,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<NpmError> for InstallError {
    fn from(error: NpmError) -> Self {
        Self::Release(error.into())
    }
}

type Result<T> = std::result::Result<T, InstallError>;

fn node_name() -> String {
    format!("node-{NODE_VERSION}")
}

fn node_for(system: &str) -> Option<(String, &'static str)> {
    let archive = format!("node-v{NODE_VERSION}-{system}.tar.gz");
    let mut sums = NODE_SUMS.lines().filter_map(|line| line.split_once("  "));
    let (sum, _) = sums.find(|(_, name)| *name == archive)?;
    Some((archive, sum))
}

fn program_in(of: Harness, folder: &Path) -> Option<PathBuf> {
    match on_device(of).source() {
        Source::Google { .. } => google::program(folder),
        Source::ItsExtension => {
            let named = program_named_in(folder).filter(|_| !npm_packages::lacks_node(folder));
            named.or_else(|| program_in_a_package(of, folder))
        }
    }
}

fn program_in_a_package(of: Harness, folder: &Path) -> Option<PathBuf> {
    let file = declared_program(of)?.npm.as_ref()?.file(System::HERE?)?;
    let file = file.strip_suffix(".br").unwrap_or(file);
    let program = folder.join(file);
    program.is_file().then_some(program)
}

pub fn program_named_in(folder: &Path) -> Option<PathBuf> {
    let named = std::fs::read_to_string(folder.join(PROGRAM)).ok()?;
    let program = folder.join(named.trim());
    program.is_file().then_some(program)
}

pub type Asks = Box<dyn Fn(AskForAgent) -> Reply<'static, AgentFile> + Send + Sync>;

pub fn kept_as(of: Harness) -> String {
    match Harness::IN_MEH.contains(&of) {
        true => of.slug().to_owned(),
        false => format!("with-{}", of.slug().replace(':', ".")),
    }
}

fn copy_name(of: Harness, version: Version) -> String {
    format!("{}-{version}", kept_as(of))
}

fn next_name(of: Harness, version: Version) -> String {
    format!("next-{}", copy_name(of, version))
}

pub fn programs(home: &Home) -> Programs {
    let given = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let all = home.0.join("agents");
    let node = given("MEH_NODE").unwrap_or_else(|| all.join(node_name()).join("bin/node"));
    let installer = match given("MEH_AGENTS") {
        Some(folder) => Installer::given(folder, node),
        None => Installer::new(all, node),
    };
    Programs {
        openai: std::env::var("MEH_OPENAI_API")
            .unwrap_or_else(|_| "https://api.openai.com/v1".to_owned()),
        installer: Arc::new(installer),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Agents {
    pub installed: BTreeSet<Harness>,
    pub outdated: BTreeSet<Harness>,
    pub are_given: bool,
    pub failed: BTreeMap<Harness, String>,
    pub missing: BTreeMap<Harness, AgentMissing>,
    pub not_installing: BTreeSet<Harness>,
    pub versions: BTreeMap<Harness, AgentVersion>,
    pub stamps: BTreeMap<Harness, String>,
}

type ProbeCacheKey = (Harness, BinaryStamp, Option<AcpIdentityProbe>);

pub struct Installer {
    all: PathBuf,
    node: PathBuf,
    given: bool,
    npm: NpmRegistry,
    asks: OnceLock<Asks>,
    now: watch::Sender<Agents>,
    in_use: Arc<InUse>,
    most: std::sync::Mutex<BTreeMap<Harness, Version>>,
    specs: std::sync::Mutex<BTreeMap<Harness, AgentInstallSpec>>,
    discovered: std::sync::Mutex<BTreeMap<Harness, Discovered>>,
    probe_cache: std::sync::Mutex<BTreeMap<ProbeCacheKey, Version>>,
    managed: std::sync::Mutex<BTreeSet<Harness>>,
    seen_paths: std::sync::Mutex<BTreeMap<Harness, BTreeSet<PathBuf>>>,
    #[cfg(test)]
    search_path_override: std::sync::Mutex<Option<String>>,
    #[cfg(test)]
    home_override: std::sync::Mutex<Option<PathBuf>>,
    updating: std::sync::Mutex<BTreeMap<Harness, Updating>>,
    has_news: Notify,
    sidecar_turn: Mutex<()>,
    turns: Turns<Harness>,
}

#[derive(Clone, Debug, Default)]
struct Updating {
    newest: Option<Version>,
    is_asked: bool,
    fetching: Option<Version>,
    problem: Option<(Version, String)>,
}

impl Installer {
    pub fn where_they_are(&self) -> Vec<PathBuf> {
        vec![self.all.clone(), self.node.clone()]
    }

    pub fn new(all: PathBuf, node: PathBuf) -> Self {
        let installer = Self {
            all,
            node,
            given: false,
            npm: NpmRegistry::default(),
            asks: OnceLock::new(),
            now: watch::Sender::default(),
            in_use: Arc::default(),
            most: std::sync::Mutex::default(),
            specs: std::sync::Mutex::default(),
            discovered: std::sync::Mutex::default(),
            probe_cache: std::sync::Mutex::default(),
            managed: std::sync::Mutex::default(),
            seen_paths: std::sync::Mutex::default(),
            #[cfg(test)]
            search_path_override: std::sync::Mutex::default(),
            #[cfg(test)]
            home_override: std::sync::Mutex::default(),
            updating: std::sync::Mutex::default(),
            has_news: Notify::new(),
            sidecar_turn: Mutex::default(),
            turns: Turns::default(),
        };
        for of in Harness::IN_MEH {
            installer.turns.expects(of);
        }
        installer.settle();
        installer
    }

    pub fn given(folder: PathBuf, node: PathBuf) -> Self {
        let mut installer = Self::new(folder, node);
        installer.given = true;
        installer.settle();
        installer
    }

    pub fn asks(&self, asks: Asks) {
        let _ = self.asks.set(asks);
    }

    async fn ask(&self, of: Harness) -> Result<(Version, AgentFile)> {
        let asked = AskForAgent {
            harness: of,
            system: current_system()?.to_owned(),
            oldest: self.oldest_supported(of).to_string(),
        };
        let asks = self.asks.get();
        let asks = asks.ok_or_else(|| InstallError::Failed(NO_GATEWAY.to_owned()))?;
        let file = asks(asked).await.map_err(InstallError::Failed)?;
        let version = file.version.parse();
        let version = version.map_err(|()| ReleaseError::Unreadable)?;
        if version < self.oldest_supported(of) {
            return Err(ReleaseError::NothingNewer(version).into());
        }
        Ok((version, file))
    }

    pub fn now(&self) -> Agents {
        self.now.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Agents> {
        self.now.subscribe()
    }

    pub fn node(&self) -> &Path {
        &self.node
    }

    fn sidecar_folder(&self) -> PathBuf {
        if self.given {
            self.all.clone()
        } else {
            self.all.join(sidecar::name())
        }
    }

    pub fn sidecar(&self) -> PathBuf {
        self.sidecar_folder().join(sidecar::PROGRAM)
    }

    fn folders(&self, prefix: &str) -> Vec<(Version, String)> {
        let entries = std::fs::read_dir(&self.all).into_iter().flatten().flatten();
        let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
        let version = |name: String| {
            let version = name.strip_prefix(prefix)?.parse().ok()?;
            Some((version, name))
        };
        let mut folders: Vec<_> = names.filter_map(version).collect();
        folders.sort();
        folders
    }

    fn newest_copy(&self, of: Harness) -> Option<(Version, String)> {
        self.folders(&format!("{}-", kept_as(of))).pop()
    }

    fn waiting(&self, of: Harness) -> Vec<(Version, String)> {
        let mut all = self.folders(&format!("next-{}-", kept_as(of)));
        all.retain(|(_, name)| program_in(of, &self.all.join(name)).is_some());
        all
    }

    fn copy(&self, of: Harness) -> Option<Program> {
        let (version, name) = self.newest_copy(of)?;
        let folder = self.all.join(name);
        let in_use = self.in_use.holds(&folder);
        Some(Program {
            path: program_in(of, &folder)?,
            version: Some(version),
            in_use,
        })
    }

    pub fn program_match(&self, of: Harness) -> Option<ProgramMatch> {
        if self.given {
            return self.own(of).map(|own| ProgramMatch::Exact(own.path));
        }
        let managed = ProgramMatch::Prefix(self.all.join(format!("{}-", kept_as(of))));
        let mut seen = self
            .seen_paths
            .lock()
            .unwrap()
            .get(&of)
            .cloned()
            .unwrap_or_default();
        if let Some((program, ProgramSource::User)) = self.own_with_source(of) {
            seen.insert(program.path);
        }
        if seen.is_empty() {
            return Some(managed);
        }
        let mut all = Vec::with_capacity(1 + seen.len());
        all.push(managed);
        all.extend(seen.into_iter().map(ProgramMatch::Exact));
        Some(ProgramMatch::Any(all))
    }

    fn has_discover(&self, of: Harness) -> bool {
        self.specs
            .lock()
            .unwrap()
            .get(&of)
            .is_some_and(AgentInstallSpec::has_discover)
    }

    fn can_install(&self, of: Harness) -> bool {
        let specs = self.specs.lock().unwrap();
        match specs.get(&of) {
            Some(spec) => spec.can_install(),
            None => true,
        }
    }

    pub fn is_managed(&self, of: Harness) -> bool {
        self.managed.lock().unwrap().contains(&of)
    }

    fn effective_managed(&self, of: Harness) -> bool {
        self.is_managed(of) && self.can_install(of)
    }

    pub fn set_managed(&self, of: Harness, is_managed: bool) {
        let changed = {
            let mut managed = self.managed.lock().unwrap();
            match is_managed {
                true => managed.insert(of),
                false => managed.remove(&of),
            }
        };
        if changed {
            self.settle();
            self.has_news.notify_one();
        }
    }

    pub fn set_managed_all(&self, all: BTreeSet<Harness>) {
        let mut managed = self.managed.lock().unwrap();
        if *managed != all {
            *managed = all;
            drop(managed);
            self.settle();
        }
    }

    pub fn managed_agents(&self) -> BTreeSet<Harness> {
        self.managed.lock().unwrap().clone()
    }

    pub fn should_auto_install(&self, of: Harness) -> bool {
        if !self.has_discover(of) {
            return true;
        }
        if !self.can_install(of) {
            return false;
        }
        self.is_managed(of) || self.newest_copy(of).is_some()
    }

    pub fn notify_search_path_changed(&self) {
        self.has_news.notify_one();
    }

    fn active_source(&self, of: Harness) -> Option<ProgramSource> {
        self.ready_with_source(of).map(|(_, source, _)| source)
    }

    fn discovered_ready(&self, of: Harness) -> Option<(Program, BinaryStamp)> {
        let discovered = self.discovered.lock().unwrap().get(&of).cloned()?;
        let Discovered::Ready {
            path,
            stamp,
            version,
        } = discovered
        else {
            return None;
        };
        if discover::stamp_of(&path).as_ref() != Some(&stamp) {
            self.discovered.lock().unwrap().remove(&of);
            self.has_news.notify_one();
            return None;
        }
        Some((
            Program {
                path,
                version: Some(version),
                in_use: Arc::default(),
            },
            stamp,
        ))
    }

    fn own_with_source(&self, of: Harness) -> Option<(Program, ProgramSource)> {
        if self.given {
            return given(&self.all, of).map(|program| (program, ProgramSource::Given));
        }
        if self.has_discover(of)
            && !self.effective_managed(of)
            && let Some((program, _)) = self.discovered_ready(of)
        {
            return Some((program, ProgramSource::User));
        }
        self.copy(of)
            .map(|program| (program, ProgramSource::Managed))
    }

    fn own(&self, of: Harness) -> Option<Program> {
        self.own_with_source(of).map(|(program, _)| program)
    }

    fn ready_with_source(&self, of: Harness) -> Option<(Program, ProgramSource, String)> {
        let (program, source) = self.own_with_source(of)?;
        if self.is_too_old(of, &program).is_some() {
            return None;
        }
        if on_device(of).needs_sidecar() && !self.sidecar().is_file() {
            return None;
        }
        let stamp = match (source, program.version) {
            (ProgramSource::User, Some(version)) => self
                .discovered_ready(of)
                .map(|(_, stamp)| stamp.key(version))
                .unwrap_or_else(|| format!("{version}@{}", program.path.display())),
            (_, Some(version)) => format!("{version}@{}", program.path.display()),
            (_, None) => program.path.display().to_string(),
        };
        Some((program, source, stamp))
    }

    pub fn ready(&self, of: Harness) -> Option<Program> {
        self.ready_with_source(of).map(|(program, _, _)| program)
    }

    fn is_too_old(&self, of: Harness, program: &Program) -> Option<Version> {
        program
            .version
            .filter(|own| *own < self.oldest_supported(of))
    }

    fn too_old(&self, of: Harness) -> Option<Version> {
        if let Some(version) = self
            .own(of)
            .and_then(|program| self.is_too_old(of, &program))
        {
            return Some(version);
        }
        if !self.given && self.has_discover(of) && !self.effective_managed(of) {
            let discovered = self.discovered.lock().unwrap().get(&of).cloned();
            if let Some(Discovered::TooOld {
                path,
                stamp,
                version,
            }) = discovered
                && discover::stamp_of(&path).as_ref() == Some(&stamp)
            {
                return Some(version);
            }
        }
        None
    }

    fn oldest_supported(&self, of: Harness) -> Version {
        let specs = self.specs.lock().unwrap();
        let its = specs.get(&of).and_then(AgentInstallSpec::since);
        its.unwrap_or_else(|| oldest_supported(of))
    }

    pub fn takes_specs(&self, said: BTreeMap<Harness, AgentInstallSpec>) {
        let changed: Vec<Harness> = {
            let mut specs = self.specs.lock().unwrap();
            if *specs == said {
                return;
            }
            let keys: BTreeSet<_> = specs.keys().chain(said.keys()).copied().collect();
            let diff = keys
                .into_iter()
                .filter(|of| specs.get(of) != said.get(of))
                .collect();
            *specs = said;
            diff
        };
        if !changed.is_empty() {
            let mut discovered = self.discovered.lock().unwrap();
            let mut cache = self.probe_cache.lock().unwrap();
            for of in &changed {
                discovered.remove(of);
                cache.retain(|(harness, _, _), _| harness != of);
            }
        }
        self.settle();
        self.has_news.notify_one();
    }

    #[cfg(test)]
    pub fn takes_programs(&self, said: BTreeMap<Harness, Installed>) {
        let specs = said
            .into_iter()
            .map(|(of, program)| (of, AgentInstallSpec::from_installed(program)))
            .collect();
        self.takes_specs(specs);
    }

    fn search_path_value(&self) -> Option<String> {
        #[cfg(test)]
        if let Some(override_path) = self.search_path_override.lock().unwrap().clone() {
            return Some(override_path);
        }
        search_path::latest()
            .map(|(_, value)| value)
            .or_else(|| std::env::var("PATH").ok())
    }

    fn home_dir(&self) -> PathBuf {
        #[cfg(test)]
        if let Some(override_home) = self.home_override.lock().unwrap().clone() {
            return override_home;
        }
        meh_harness::home_folder()
    }

    pub async fn discover_all(self: &Arc<Self>, harnesses: &BTreeSet<Harness>) {
        let mut tasks = tokio::task::JoinSet::new();
        for &of in harnesses {
            let installer = self.clone();
            tasks.spawn(async move { installer.discover(of).await });
        }
        tasks.join_all().await;
    }

    pub async fn discover(&self, of: Harness) {
        if self.given || self.effective_managed(of) {
            return;
        }
        let spec = self.specs.lock().unwrap().get(&of).cloned();
        let Some(spec) = spec else {
            return;
        };
        let Some(discover) = &spec.discover else {
            return;
        };
        self.turns.expects(of);
        let path_env = self.search_path_value();
        let home = self.home_dir();
        let candidates = discover::candidates(discover, path_env.as_deref(), &home, &self.all);
        let oldest = self.oldest_supported(of);
        let mut found = Discovered::Missing;
        let mut first_too_old: Option<Discovered> = None;
        for (candidate, stamp) in candidates {
            let cache_key = (of, stamp.clone(), spec.acp_probe.clone());
            let cached = self.probe_cache.lock().unwrap().get(&cache_key).copied();
            let version = if let Some(version) = cached.filter(|v| *v >= oldest) {
                Some(version)
            } else {
                let version = agent_versions::version(&candidate).await;
                match version {
                    Some(v) if v >= oldest => {
                        let matched = match &spec.acp_probe {
                            Some(probe) => discover::probe_agent_info(&candidate, probe).await,
                            None => true,
                        };
                        if matched {
                            self.probe_cache.lock().unwrap().insert(cache_key, v);
                            Some(v)
                        } else {
                            continue;
                        }
                    }
                    other => other,
                }
            };
            let Some(version) = version else {
                continue;
            };
            if version < oldest {
                if first_too_old.is_none() {
                    first_too_old = Some(Discovered::TooOld {
                        path: candidate,
                        stamp,
                        version,
                    });
                }
                continue;
            }
            {
                let mut seen = self.seen_paths.lock().unwrap();
                let entry = seen.entry(of).or_default();
                entry.insert(candidate.clone());
                entry.insert(stamp.canonical.clone());
            }
            found = Discovered::Ready {
                path: candidate,
                stamp,
                version,
            };
            break;
        }
        if matches!(found, Discovered::Missing)
            && let Some(too_old) = first_too_old
        {
            found = too_old;
        }
        let changed = self.discovered.lock().unwrap().insert(of, found.clone()) != Some(found);
        if changed {
            self.settle();
        }
    }

    fn settle(&self) {
        let ready = self
            .turns
            .known()
            .into_iter()
            .filter_map(|of| Some((of, self.ready_with_source(of)?)));
        let ready: BTreeMap<_, _> = ready.collect();
        let is_pretend = meh_link::dev_overrides::newest_agent().is_some();
        let are_given = self.given && !is_pretend;
        let versions = ready.iter().filter_map(|(of, (program, source, _))| {
            let version = program.version?;
            let effective_source = match *source {
                ProgramSource::Given if is_pretend => ProgramSource::Managed,
                other => other,
            };
            let is_given = effective_source.is_user_owned();
            let about = AgentVersion {
                version: version.to_string(),
                next: match effective_source {
                    ProgramSource::Managed => self.next(*of, version),
                    _ => None,
                },
                is_given,
                source: effective_source,
            };
            Some((*of, about))
        });
        let versions: BTreeMap<_, _> = versions.collect();
        let stamps: BTreeMap<_, _> = ready
            .iter()
            .map(|(of, (_, _, stamp))| (*of, stamp.clone()))
            .collect();
        let outdated = self
            .turns
            .known()
            .into_iter()
            .filter(|of| self.too_old(*of).is_some());
        let outdated: BTreeSet<_> = outdated.collect();
        let specs = self.specs.lock().unwrap().clone();
        let discovered = self.discovered.lock().unwrap().clone();
        let mut missing = BTreeMap::new();
        let mut not_installing = BTreeSet::new();
        for of in self.turns.known() {
            if ready.contains_key(&of) || self.given {
                continue;
            }
            let Some(spec) = specs.get(&of) else {
                continue;
            };
            if !spec.has_discover() || self.should_auto_install(of) {
                continue;
            }
            not_installing.insert(of);
            if matches!(
                discovered.get(&of),
                Some(Discovered::Missing | Discovered::TooOld { .. })
            ) {
                let found_version = self.too_old(of).map(|v| v.to_string());
                missing.insert(
                    of,
                    AgentMissing {
                        can_install: spec.can_install(),
                        found_version,
                        from: spec.from_url(),
                    },
                );
            }
        }
        self.now.send_if_modified(|now| {
            let before = now.clone();
            now.installed = ready.keys().copied().collect();
            now.versions = versions;
            now.stamps = stamps;
            now.outdated = outdated;
            now.missing = missing;
            now.not_installing = not_installing;
            now.are_given = are_given;
            *now != before
        });
    }

    fn next(&self, of: Harness, has: Version) -> Option<NextAgent> {
        let its = self.updating(of);
        let is_newer = |version: &Version| *version > has;
        let waiting = self.may_change_over_to(of);
        if let Some((version, name)) = waiting.filter(|(version, _)| is_newer(version)) {
            return Some(NextAgent {
                version: version.to_string(),
                by_ms: self.changes_over_by_ms(&name),
                ..NextAgent::default()
            });
        }
        if let Some(version) = its.fetching.filter(is_newer) {
            return Some(NextAgent {
                version: version.to_string(),
                is_asked: its.is_asked,
                ..NextAgent::default()
            });
        }
        let (version, problem) = its.problem.filter(|(version, _)| is_newer(version))?;
        Some(NextAgent {
            version: version.to_string(),
            problem: Some(problem),
            ..NextAgent::default()
        })
    }

    fn changes_over_by_ms(&self, name: &str) -> Option<u64> {
        let since = std::fs::metadata(self.all.join(name))
            .ok()?
            .modified()
            .ok()?;
        let since = since.duration_since(std::time::UNIX_EPOCH).ok()?;
        u64::try_from((since + DAY).as_millis()).ok()
    }

    fn updating(&self, of: Harness) -> Updating {
        let updating = self.updating.lock().unwrap();
        updating.get(&of).cloned().unwrap_or_default()
    }

    fn note(&self, of: Harness, note: impl FnOnce(&mut Updating)) {
        note(self.updating.lock().unwrap().entry(of).or_default());
    }

    pub fn hear_newest(&self, newest: &BTreeMap<Harness, Version>) {
        let all = self.turns.known().into_iter().chain(newest.keys().copied());
        for of in all.collect::<BTreeSet<_>>() {
            self.note(of, |its| its.newest = newest.get(&of).copied());
        }
        self.has_news.notify_one();
    }

    pub fn ask_for_newest(&self, of: Harness) -> Result<()> {
        if self.given {
            return Err(InstallError::Given);
        }
        if self.active_source(of) == Some(ProgramSource::User) {
            return Err(InstallError::UserOwned);
        }
        self.note(of, |its| its.is_asked = true);
        self.has_news.notify_one();
        Ok(())
    }

    pub fn tries_again(&self, of: Harness) {
        self.now
            .send_if_modified(|now| now.failed.remove(&of).is_some());
        self.has_news.notify_one();
    }

    pub async fn has_news(&self) {
        self.has_news.notified().await;
    }

    pub fn waits_to_change_over(&self, of: Harness) -> bool {
        !self.given
            && self.active_source(of) != Some(ProgramSource::User)
            && self.may_change_over_to(of).is_some()
    }

    fn may_change_over_to(&self, of: Harness) -> Option<(Version, String)> {
        let most = self.most(of);
        let mut waiting = self.waiting(of).into_iter();
        waiting.rfind(|(version, _)| most.is_none_or(|most| *version <= most))
    }

    pub fn take_at_most(&self, most: BTreeMap<Harness, Version>) {
        *self.most.lock().unwrap() = most;
        self.settle();
    }

    fn most(&self, of: Harness) -> Option<Version> {
        let most = self.most.lock().unwrap().get(&of).copied();
        most.filter(|most| *most >= self.oldest_supported(of))
    }

    pub fn expect(&self, wanted: &BTreeSet<Harness>) {
        let news = wanted.iter().filter(|of| self.turns.expects(**of));
        if news.count() > 0 {
            self.settle();
        }
    }

    pub async fn prepare_install(&self, of: Harness) -> Result<()> {
        if !self.given && self.has_discover(of) && !self.effective_managed(of) {
            self.discover(of).await;
            if self.ready(of).is_some() {
                return Ok(());
            }
            if !self.can_install(of) {
                return Err(self.what_discovery_lacks(of));
            }
            self.set_managed(of, true);
        }
        Ok(())
    }

    pub async fn install(&self, of: Harness) -> Result<Program> {
        self.prepare_install(of).await?;
        self.need(of).await
    }

    pub async fn need(&self, of: Harness) -> Result<Program> {
        let done = match self.ready(of) {
            Some(program) => Ok(program),
            None if self.given => Err(self.what_the_folder_lacks(of)),
            None if self.has_discover(of) && !self.should_auto_install(of) => {
                self.discover(of).await;
                match self.ready(of) {
                    Some(program) => Ok(program),
                    None => Err(self.what_discovery_lacks(of)),
                }
            }
            None if !self.can_install(of) => Err(self.what_discovery_lacks(of)),
            None => {
                self.expect(&[of].into());
                let _turn = self.turns.one(of).await;
                self.bring(of).await
            }
        };
        self.settle();
        self.now.send_if_modified(|now| {
            let is_discovery_missing = matches!(
                done,
                Err(InstallError::Missing
                    | InstallError::MissingWithUrl { .. }
                    | InstallError::DiscoveredTooOld { .. })
            );
            let failed = match &done {
                Err(_) if is_discovery_missing => None,
                Err(error) => Some(error.to_string()),
                Ok(_) => None,
            };
            let before = match failed.clone() {
                Some(why) => now.failed.insert(of, why),
                None => now.failed.remove(&of),
            };
            before != failed
        });
        done
    }

    fn what_discovery_lacks(&self, of: Harness) -> InstallError {
        let needs = self.oldest_supported(of);
        if let Some(has) = self.too_old(of) {
            return InstallError::DiscoveredTooOld { has, needs };
        }
        let from = self
            .specs
            .lock()
            .unwrap()
            .get(&of)
            .and_then(AgentInstallSpec::from_url);
        match from {
            Some(from) => InstallError::MissingWithUrl { from },
            None => InstallError::Missing,
        }
    }

    fn what_the_folder_lacks(&self, of: Harness) -> InstallError {
        let needs = self.oldest_supported(of);
        self.too_old(of)
            .map_or(InstallError::NotGiven, |has| InstallError::GivenTooOld {
                has,
                needs,
            })
    }

    async fn bring(&self, of: Harness) -> Result<Program> {
        if on_device(of).needs_sidecar() {
            self.install_sidecar().await?;
        }
        if let Some(program) = self.ready(of) {
            return Ok(program);
        }
        self.get_newest(of).await?;
        let program = self.ready(of);
        program.ok_or_else(|| InstallError::Broken(of.name().to_owned()))
    }

    async fn get_newest(&self, of: Harness) -> Result<()> {
        if self.changes_over(of).await? {
            return Ok(());
        }
        let (version, file) = self.ask(of).await?;
        self.fetch(of, version, &file, &next_name(of, version))
            .await?;
        match self.changes_over(of).await? {
            true => Ok(()),
            false => Err(ReleaseError::Held.into()),
        }
    }

    async fn changes_over(&self, of: Harness) -> Result<bool> {
        let waiting = self.may_change_over_to(of);
        let waiting = waiting.filter(|(version, _)| *version >= self.oldest_supported(of));
        let Some((version, next)) = waiting else {
            return Ok(false);
        };
        self.takes_over(of, version, &next).await?;
        Ok(true)
    }

    async fn takes_over(&self, of: Harness, version: Version, next: &str) -> Result<()> {
        let (next, copy) = (self.all.join(next), copy_name(of, version));
        let copy = self.all.join(copy);
        for (its, name) in self.folders(&format!("{}-", kept_as(of))) {
            let folder = self.all.join(name);
            if its > version && program_in(of, &folder).is_none() {
                tokio::fs::remove_dir_all(folder).await?;
            }
        }
        match program_in(of, &copy) {
            Some(_) => Ok(tokio::fs::remove_dir_all(next).await?),
            None => Ok(replaces(&next, &copy)?),
        }
    }

    fn is_waiting(&self, of: Harness, version: Version) -> bool {
        self.waiting(of).iter().any(|(its, _)| *its == version)
    }

    async fn fetch(
        &self,
        of: Harness,
        version: Version,
        file: &AgentFile,
        name: &str,
    ) -> Result<()> {
        tracing::info!("gen_ai.agent.name" = of.name(), "installing an agent");
        self.put(name, async |folder| {
            self.unpack(of, version, file, folder).await?;
            let says = match program_in(of, folder) {
                Some(program) => agent_versions::version(&program).await,
                None => None,
            };
            let starts = says == Some(version);
            let broken = || InstallError::Broken(format!("{} {version}", of.name()));
            starts.then_some(()).ok_or_else(broken)
        })
        .await?;
        tracing::info!("gen_ai.agent.name" = of.name(), "installed an agent");
        Ok(())
    }

    async fn unpack(
        &self,
        of: Harness,
        version: Version,
        file: &AgentFile,
        folder: &Path,
    ) -> Result<()> {
        let said = self
            .specs
            .lock()
            .unwrap()
            .get(&of)
            .and_then(|spec| spec.program.clone());
        let said = said.as_ref().or_else(|| declared_program(of));
        let comes = match on_device(of).source() {
            Source::Google { .. } => Comes::Packed {
                folders_around_it: 0,
                program: None,
            },
            Source::ItsExtension => {
                let said = said.ok_or(ReleaseError::Unreadable)?;
                comes_from(said, &self.npm, version, file, follows_npm_latest(of))?
            }
        };
        self.takes_out(comes, version, file, folder).await
    }

    async fn takes_out(
        &self,
        comes: Comes,
        version: Version,
        file: &AgentFile,
        folder: &Path,
    ) -> Result<()> {
        let program = match comes {
            Comes::Packed {
                folders_around_it,
                program,
            } => {
                let archive = folder.join("package.tgz");
                download(&file.url, &file.sum, &archive).await?;
                unpack(&archive, folder, folders_around_it, "unpacking it").await?;
                match program {
                    Some(path) if path.ends_with(".br") => {
                        Some(decompress_brotli_binary(folder, &path).await?)
                    }
                    other => other,
                }
            }
            Comes::WithAllItNeeds(package) => {
                let npm = NpmInstaller {
                    node: self.need_node().await?,
                    folder,
                    registry: &self.npm,
                };
                Some(npm.install(&package, version, &file.sum).await?)
            }
        };
        if let Some(program) = program {
            tokio::fs::write(folder.join(PROGRAM), program).await?;
        }
        Ok(())
    }

    pub async fn installs_a_command(
        &self,
        npm: &AtNpm,
        version: &str,
        folder: &Path,
    ) -> Result<()> {
        let _nothing_goes = self.turns.any().await;
        let version = version.parse().map_err(|()| ReleaseError::Unreadable)?;
        let (package, comes) = how_it_comes(npm)?;
        let file = self.npm.file(&package, version).await?;
        self.takes_out(comes, version, &file, folder).await?;
        let program = program_named_in(folder);
        let broken = || InstallError::Broken(format!("{} {version}", package.name));
        program.map(drop).ok_or_else(broken)
    }

    pub async fn renews_node_of_a_command(self: &Arc<Self>, folder: &Path) -> Result<()> {
        if npm_packages::has_current_node(folder, &self.node).await {
            return Ok(());
        }
        if npm_packages::lacks_node(folder) {
            let _nothing_goes = self.turns.any().await;
            return npm_packages::update_node(folder, self.need_node().await?).await;
        }
        if self.node.is_file() {
            let renewed = npm_packages::update_node(folder, &self.node).await;
            log_error("couldn't renew the Node of a command", renewed);
            return Ok(());
        }
        let its = self.clone();
        tokio::spawn(async move {
            if let Ok(_turn) = its.sidecar_turn.try_lock() {
                log_error("couldn't get Node for a command", its.install_node().await);
            }
        });
        Ok(())
    }

    pub async fn need_node(&self) -> Result<&Path> {
        let _turn = self.sidecar_turn.lock().await;
        self.install_node().await?;
        Ok(&self.node)
    }

    async fn install_node(&self) -> Result<()> {
        if let Some(all) = goes_in(&self.node).filter(|_| !self.node.is_file()) {
            let fill = async |folder: &Path| unpack_node(folder).await;
            comes_whole(&all.join(node_name()), fill).await?;
        }
        match self.given {
            true => Ok(()),
            false => self.renews_node_beside_agents().await,
        }
    }

    async fn renews_node_beside_agents(&self) -> Result<()> {
        for copy in std::fs::read_dir(&self.all)?.flatten() {
            if !is_coming(&copy.path()) {
                let renewed = npm_packages::update_node(&copy.path(), &self.node).await;
                log_error("couldn't renew the Node of an agent", renewed);
            }
        }
        Ok(())
    }

    async fn install_sidecar(&self) -> Result<()> {
        let _turn = self.sidecar_turn.lock().await;
        self.install_node().await?;
        if self.sidecar().is_file() {
            return Ok(());
        }
        let node = self.node.clone();
        self.put(&sidecar::name(), async |folder| {
            sidecar::install(folder, &node).await
        })
        .await
    }

    async fn put(&self, name: &str, fill: impl AsyncFnOnce(&Path) -> Result<()>) -> Result<()> {
        comes_whole(&self.all.join(name), fill).await
    }

    pub async fn update(
        &self,
        of: Harness,
        is_automatic: bool,
        is_idle: impl Fn() -> bool,
    ) -> Result<()> {
        if self.active_source(of) != Some(ProgramSource::Managed) {
            return Ok(());
        }
        let _turn = self.turns.one(of).await;
        let has = self.newest_copy(of).map(|(version, _)| version);
        let Some(has) = has.filter(|has| !self.given && *has >= self.oldest_supported(of)) else {
            return Ok(());
        };
        let updating = self.updating(of);
        let fetched = match updating.newest {
            Some(newest) if newest > has && (is_automatic || updating.is_asked) => {
                self.fetch_next(of, has, newest).await
            }
            _ => Ok(()),
        };
        let is_asked = self.stop_asking(of);
        for (version, next) in self.waiting(of) {
            if self.most(of).is_some_and(|most| version > most) {
                continue;
            }
            let since = std::fs::metadata(self.all.join(&next)).and_then(|about| about.modified());
            let waited = since.ok().and_then(|since| since.elapsed().ok());
            if is_idle() || is_asked || waited.is_some_and(|waited| waited >= DAY) {
                self.takes_over(of, version, &next).await?;
            }
        }
        self.settle();
        fetched
    }

    fn stop_asking(&self, of: Harness) -> bool {
        let mut updating = self.updating.lock().unwrap();
        let its = updating.get_mut(&of);
        its.is_some_and(|its| std::mem::take(&mut its.is_asked))
    }

    async fn fetch_next(&self, of: Harness, has: Version, newest: Version) -> Result<()> {
        if self.is_waiting(of, newest) {
            return Ok(());
        }
        self.note(of, |its| {
            (its.fetching, its.problem) = (Some(newest), None);
        });
        self.settle();
        let fetched = self.fetch_newer(of, has).await;
        let failed = fetched.as_ref().err();
        let problem = failed.map(|error| (newest, error.to_string()));
        self.note(of, |its| (its.fetching, its.problem) = (None, problem));
        self.settle();
        fetched
    }

    async fn fetch_newer(&self, of: Harness, has: Version) -> Result<()> {
        let (version, file) = self.ask(of).await?;
        if version <= has || self.is_waiting(of, version) {
            return Ok(());
        }
        self.fetch(of, version, &file, &next_name(of, version))
            .await
    }

    fn nobody_is_installing(&self) -> Option<(MutexGuard<'_, ()>, NothingComes)> {
        let sidecar = self.sidecar_turn.try_lock().ok()?;
        Some((sidecar, self.turns.nobodys()?))
    }

    pub async fn keep_only(
        &self,
        used: &BTreeSet<Harness>,
        needs_node: bool,
        in_use_paths: &[PathBuf],
    ) {
        self.now.send_if_modified(|now| {
            let before = now.failed.len();
            now.failed.retain(|of, _| used.contains(of));
            now.failed.len() != before
        });
        if self.given {
            return;
        }
        let Some(_turns) = self.nobody_is_installing() else {
            return;
        };
        let mut names = self.all.parent().map(rollback::agents).unwrap_or_default();
        names.extend(needs_node.then(node_name));
        for path in in_use_paths {
            if let Ok(rest) = path.strip_prefix(&self.all)
                && let Some(first) = rest.components().next()
            {
                names.insert(first.as_os_str().to_string_lossy().into_owned());
            }
        }
        for of in used {
            let copies = self.newest_copy(*of).into_iter().chain(self.waiting(*of));
            names.extend(copies.map(|(_, name)| name));
            if on_device(*of).needs_sidecar() {
                names.extend([sidecar::name(), node_name()]);
            }
        }
        let Ok(entries) = std::fs::read_dir(&self.all) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !names.contains(&name) {
                let in_use = self.in_use.clone();
                let removed = meh_telemetry::blocking(move || in_use.removes(&entry.path()));
                let _ = removed.await;
            }
        }
        self.settle();
    }
}

fn goes_in(node: &Path) -> Option<&Path> {
    let its = node.ancestors().nth(2)?;
    let is_mehs = its.file_name()? == &*node_name();
    is_mehs.then(|| its.parent())?
}

#[derive(Debug, PartialEq)]
enum Comes {
    Packed {
        folders_around_it: u8,
        program: Option<String>,
    },
    WithAllItNeeds(NpmPackage),
}

fn comes_from(
    said: &Installed,
    registry: &NpmRegistry,
    version: Version,
    file: &AgentFile,
    is_any_version: bool,
) -> Result<Comes> {
    let is_said = said.since == version.to_string();
    let is_newer = is_newer_than(&version.to_string(), &said.since);
    if !(is_said || is_newer || is_any_version) {
        return Err(InstallError::AnotherOne);
    }
    let npm = said.npm.as_ref().ok_or(ReleaseError::Unreadable)?;
    let (package, comes) = how_it_comes(npm)?;
    registry.verify_file(&package, version, file)?;
    Ok(comes)
}

fn how_it_comes(npm: &AtNpm) -> Result<(NpmPackage, Comes)> {
    let system = current_system()?;
    let unknown = || ReleaseError::System(system.to_owned());
    let here = System::HERE.ok_or_else(unknown)?;
    let package = npm.package(here).ok_or_else(unknown)?;
    let comes = match npm.file(here) {
        Some(program) => Comes::Packed {
            folders_around_it: 1,
            program: Some(program.to_owned()),
        },
        None => Comes::WithAllItNeeds(package.clone()),
    };
    Ok((package, comes))
}

fn given(folder: &Path, of: Harness) -> Option<Program> {
    let Some(its) = on_device(of).among_packages() else {
        let folder = folder.join(of.slug());
        let version = std::fs::read_to_string(folder.join("version")).unwrap_or_default();
        return Some(Program {
            path: program_in(of, &folder)?,
            version: version.trim().parse().ok(),
            in_use: Arc::default(),
        });
    };
    let modules = folder.join("node_modules");
    let Setup {
        scope,
        about,
        version,
    } = its;
    let scope = modules.join(scope);
    let packages = std::fs::read_dir(&scope).ok()?.flatten();
    let packages = packages.map(|entry| entry.path());
    let mut packages = packages.filter(|path| !path.to_string_lossy().ends_with("-musl"));
    let path = packages.find_map(|package| program_in_a_package(of, &package))?;
    let about = std::fs::read(scope.join(about)).unwrap_or_default();
    let about: Value = serde_json::from_slice(&about).unwrap_or_default();
    Some(Program {
        path,
        version: about[version].as_str().and_then(|text| text.parse().ok()),
        in_use: Arc::default(),
    })
}

async fn unpack_node(node: &Path) -> Result<()> {
    let system = current_system()?;
    let (name, sum) = node_for(system).ok_or_else(|| ReleaseError::System(system.to_owned()))?;
    let archive = node.join("node.tar.gz");
    let url = format!("https://nodejs.org/dist/v{NODE_VERSION}/{name}");
    download(&url, sum, &archive).await?;
    unpack(&archive, node, 1, "unpacking Node").await?;
    let _ = tokio::fs::remove_dir_all(node.join("include")).await;
    Ok(())
}

async fn unpack(archive: &Path, folder: &Path, above: u8, doing: &str) -> Result<()> {
    let mut tar = Command::from(search_path::command("tar"));
    tar.arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(folder)
        .arg(format!("--strip-components={above}"));
    finish(tar, doing, last_line).await?;
    Ok(tokio::fs::remove_file(archive).await?)
}

const MAX_BROTLI_BYTES: u64 = 512 * 1024 * 1024;
static NEXT_BROTLI_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn decompress_brotli_binary(folder: &Path, relative: &str) -> Result<String> {
    let unpacked = relative
        .strip_suffix(".br")
        .ok_or_else(|| InstallError::Failed(format!("{relative} isn't a .br file")))?
        .to_owned();
    let src = folder.join(relative);
    let dst = folder.join(&unpacked);
    meh_telemetry::blocking(move || -> io::Result<()> {
        use std::io::{Read as _, Write as _};
        if dst.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "decompressed binary target already exists",
            ));
        }
        let parent = dst.parent().unwrap_or(Path::new("."));
        let name = dst
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "binary".to_owned());
        let temp = parent.join(format!(
            ".{name}.{}.{}.tmp",
            std::process::id(),
            NEXT_BROTLI_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let write = (|| -> io::Result<()> {
            let input = std::fs::File::open(&src)?;
            let mut decoder = brotli_decompressor::Decompressor::new(input, 64 * 1024);
            let mut limited = decoder.by_ref().take(MAX_BROTLI_BYTES.saturating_add(1));
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            let written = io::copy(&mut limited, &mut output)?;
            output.flush()?;
            drop(output);
            if written > MAX_BROTLI_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "decompressed binary exceeds size limit",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))?;
            }
            std::fs::hard_link(&temp, &dst)?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&temp);
        write?;
        if let Err(error) = std::fs::remove_file(&src) {
            let _ = std::fs::remove_file(&dst);
            return Err(error);
        }
        Ok(())
    })
    .await
    .map_err(|error| InstallError::Failed(error.to_string()))??;
    Ok(unpacked)
}

fn last_line(said: &str) -> Option<&str> {
    said.lines().rev().find(|line| !line.trim().is_empty())
}

async fn finish(command: Command, doing: &str, reason: fn(&str) -> Option<&str>) -> Result<()> {
    let output = answer_within(UNPACKS_WITHIN, command).await;
    let output = output.ok_or_else(|| InstallError::Failed(format!("{doing} took too long")))??;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let why = reason(&said).or_else(|| last_line(&said));
    let why = why.unwrap_or("no reason given");
    Err(InstallError::Failed(format!("{doing} failed: {why}")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aws_lc_rs::digest;
    use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use meh_daemon_common::agent_releases::{
        ReleaseSources,
        google::GoogleManifests,
        npm_registry,
        tests::{GOOGLES, NEW, NEWER, Npm, packed, where_codex_is},
    };
    use meh_testing::{Signer, write_stub_script};
    use serde_json::json;

    fn answers(npm: &Arc<Npm>, most: Arc<std::sync::Mutex<BTreeMap<Harness, Version>>>) -> Asks {
        let npm = npm.clone();
        Box::new(move |asked| {
            let (npm, most) = (npm.clone(), most.clone());
            Box::pin(async move {
                if *npm.is_away.lock().unwrap() {
                    return Err("couldn't reach npm".to_owned());
                }
                let sources = npm.sources();
                let of = asked.harness;
                let newest = sources
                    .newest(of)
                    .await
                    .map_err(|error| error.to_string())?;
                let most = most.lock().unwrap().get(&of).copied();
                let file = sources.file(&asked, Some(newest), most).await;
                file.map_err(|error| error.to_string())
            })
        })
    }

    struct Bench {
        _home: meh_testing::TestDir,
        npm: Arc<Npm>,
        most: Arc<std::sync::Mutex<BTreeMap<Harness, Version>>>,
        installer: Installer,
    }

    const CODEX: Harness = Harness::Codex;

    impl Bench {
        async fn new() -> Self {
            let (home, npm) = (meh_testing::TestDir::new(), Npm::start().await);
            let all = home.join("agents");
            std::fs::create_dir_all(&all).unwrap();
            let mut installer = Installer::new(all, home.join("node"));
            installer.npm = npm.registry();
            let most = Arc::<std::sync::Mutex<BTreeMap<_, _>>>::default();
            installer.asks(answers(&npm, most.clone()));
            Self {
                most,
                _home: home,
                npm,
                installer,
            }
        }

        fn folders(&self) -> Vec<String> {
            let entries = std::fs::read_dir(&self.installer.all).unwrap();
            let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.collect();
            names.sort();
            names
        }

        async fn need(&self) -> Program {
            self.installer.need(CODEX).await.unwrap()
        }
    }

    const ACME: &str = "acme-agent";
    const HELPER: &str = "acme-helper";
    const LONG_AGO: &str = "2024-01-01T00:00:00Z";
    const ITS_DAY: &str = "2026-12-01T10:00:00Z";
    const A_DAY_LATER: &str = "2026-12-02T10:00:00Z";

    #[derive(Clone, Copy, PartialEq)]
    pub enum SignedBy {
        Npm,
        NpmLongAgo,
        SomebodyElse,
    }

    struct Release {
        name: &'static str,
        version: &'static str,
        published: &'static str,
        by: SignedBy,
    }

    pub struct Shop {
        at: String,
        keys: [Signer; 3],
        releases: std::sync::Mutex<Vec<Release>>,
    }

    impl Shop {
        pub async fn opens() -> Arc<Self> {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = |name, version, published, by| Release {
                name,
                version,
                published,
                by,
            };
            let shop = Arc::new(Self {
                at: format!("http://{}", listener.local_addr().unwrap()),
                keys: [Signer::new(), Signer::new(), Signer::new()],
                releases: std::sync::Mutex::new(vec![
                    at(ACME, "1.2.0", ITS_DAY, SignedBy::Npm),
                    at(ACME, "1.3.0", A_DAY_LATER, SignedBy::Npm),
                    at(HELPER, "1.0.0", LONG_AGO, SignedBy::NpmLongAgo),
                    at(HELPER, "1.1.0", A_DAY_LATER, SignedBy::Npm),
                ]),
            });
            let app = Router::new()
                .route("/{name}", get(Self::lists))
                .route("/{name}/{version}", get(Self::says))
                .route("/files/{name}/{version}", get(Self::hands_out))
                .with_state(shop.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            shop
        }

        pub fn installer(&self, agents: PathBuf) -> Installer {
            std::fs::create_dir_all(&agents).unwrap();
            let mut installer = Installer::new(agents, node_with_npm());
            installer.npm = self.registry();
            installer
        }

        fn registry(&self) -> NpmRegistry {
            NpmRegistry {
                url: self.at.clone(),
                key: self.keys[0].public(),
                retired_key: self.keys[1].public(),
            }
        }

        fn archive(name: &str, version: &str) -> Vec<u8> {
            let folder = meh_testing::TestDir::new();
            let package = folder.join("package");
            std::fs::create_dir_all(&package).unwrap();
            let is_acme = name == ACME;
            let about = json!({"name": name, "version": version, "main": "it.js",
                "bin": is_acme.then_some("it.js"),
                "scripts": {"postinstall": "touch it-ran"},
                "dependencies": Self::needs(name)});
            let its = match is_acme {
                true => format!(
                    "#!/usr/bin/env node\nconsole.log('acme {version} with ' + require('{HELPER}'));\n"
                ),
                false => format!("module.exports = 'helper {version}';\n"),
            };
            std::fs::write(package.join("package.json"), about.to_string()).unwrap();
            std::fs::write(package.join("it.js"), its).unwrap();
            packed(&folder)
        }

        fn needs(name: &str) -> Value {
            match name {
                ACME => json!({HELPER: "^1.0.0"}),
                _ => json!({}),
            }
        }

        fn about(&self, its: &Release) -> Value {
            let Release { name, version, .. } = its;
            let hash = digest::digest(&digest::SHA512, &Self::archive(name, version));
            let integrity = format!("sha512-{}", STANDARD.encode(hash));
            let (key, keyid) = match its.by {
                SignedBy::Npm => (0, npm_registry::KEY_ID),
                SignedBy::NpmLongAgo => (1, npm_registry::RETIRED_KEY_ID),
                SignedBy::SomebodyElse => (2, npm_registry::KEY_ID),
            };
            let signature = self.keys[key].sign(format!("{name}@{version}:{integrity}"));
            json!({"name": name, "version": version, "dependencies": Self::needs(name), "dist": {
                "tarball": format!("{}/files/{name}/{version}", self.at),
                "integrity": integrity,
                "signatures": [{"keyid": keyid, "sig": STANDARD.encode(signature)}],
            }})
        }

        pub fn signs(&self, name: &str, by: SignedBy) {
            let mut releases = self.releases.lock().unwrap();
            let its = releases.iter_mut().filter(|its| its.name == name);
            its.for_each(|its| its.by = by);
        }

        async fn lists(
            State(shop): State<Arc<Self>>,
            axum::extract::Path(name): axum::extract::Path<String>,
        ) -> Json<Value> {
            let releases = shop.releases.lock().unwrap();
            let its = || releases.iter().filter(|its| its.name == name);
            let versions: BTreeMap<_, _> = its().map(|it| (it.version, shop.about(it))).collect();
            let time: BTreeMap<_, _> = its().map(|it| (it.version, it.published)).collect();
            let latest = its().next_back().map(|it| it.version);
            Json(json!({"name": name, "versions": versions, "time": time,
                "dist-tags": {"latest": latest}}))
        }

        async fn says(
            State(shop): State<Arc<Self>>,
            axum::extract::Path((name, version)): axum::extract::Path<(String, String)>,
        ) -> std::result::Result<Json<Value>, StatusCode> {
            let releases = shop.releases.lock().unwrap();
            let mut all = releases.iter();
            let its = all.find(|its| its.name == name && its.version == version);
            its.map(|its| Json(shop.about(its)))
                .ok_or(StatusCode::NOT_FOUND)
        }

        async fn hands_out(
            axum::extract::Path((name, version)): axum::extract::Path<(String, String)>,
        ) -> Vec<u8> {
            Self::archive(&name, &version)
        }
    }

    struct Acme {
        home: meh_testing::TestDir,
        shop: Arc<Shop>,
        gets: Arc<std::sync::Mutex<Version>>,
        installer: Installer,
    }

    fn node_with_npm() -> PathBuf {
        let path = std::env::var_os("PATH").unwrap();
        let mut all = std::env::split_paths(&path);
        let has_npm = |bin: &PathBuf| {
            bin.join("node").is_file() && bin.join("../lib/node_modules/npm").is_dir()
        };
        all.find(has_npm).unwrap().join("node")
    }

    fn acme_from_npm(since: &str) -> Installed {
        serde_json::from_value(json!({"npm": ACME, "since": since})).unwrap()
    }

    impl Acme {
        async fn new() -> Self {
            let (home, shop) = (meh_testing::TestDir::new(), Shop::opens().await);
            let gets = Arc::new(std::sync::Mutex::new(Version::new(1, 2, 0)));
            let installer = Self::installer(&home, &shop, &gets);
            Self {
                home,
                shop,
                gets,
                installer,
            }
        }

        fn installer(
            home: &Path,
            shop: &Arc<Shop>,
            gets: &Arc<std::sync::Mutex<Version>>,
        ) -> Installer {
            let installer = shop.installer(home.join("agents"));
            let (sources, gets) = (shop.registry(), gets.clone());
            installer.asks(Box::new(move |asked| {
                let (npm, version) = (sources.clone(), *gets.lock().unwrap());
                Box::pin(async move {
                    let google = GoogleManifests::default();
                    let sources = ReleaseSources { npm, google };
                    let its = acme_from_npm("1.2.0");
                    let file = sources.npm_file(&its, version, &asked.system).await;
                    file.map_err(|error| error.to_string())
                })
            }));
            installer
        }

        fn of() -> Harness {
            Harness::added(ACME).unwrap()
        }

        fn is_described(&self, since: &str) {
            let said = acme_from_npm(since);
            self.installer.takes_programs([(Self::of(), said)].into());
        }

        async fn has(&self) -> std::result::Result<String, String> {
            let program = self.installer.need(Self::of()).await;
            let program = program.map_err(|error| error.to_string())?;
            let mut asks = tokio::process::Command::new(&program.path);
            let said = meh_testing::run_command(&mut asks).await;
            Ok(String::from_utf8(said.stdout).unwrap())
        }
    }

    #[tokio::test]
    async fn an_agent_from_an_extension_comes_from_npm_with_all_it_needs() {
        let (acme, of) = (Acme::new().await, Acme::of());
        let nobody_said = acme.has().await.unwrap_err();
        assert_eq!(nobody_said, ReleaseError::Unreadable.to_string());

        acme.is_described("1.2.0");
        let said = acme.has().await.unwrap();
        assert_eq!(said, "acme 1.2.0 with helper 1.0.0\n", "as on its day");
        let program = acme.installer.need(of).await.unwrap();
        let folder = program.path.parent().unwrap();
        assert!(folder.ends_with("with-acme-agent-1.2.0"));
        for package in [ACME, HELPER] {
            let its = folder.join("node_modules").join(package);
            assert!(its.is_dir() && !its.join("it-ran").exists(), "{package}");
        }
        assert!(!folder.join("cache").exists());

        assert_eq!(acme.installer.now().installed, [of].into());
        acme.installer.keep_only(&[of].into(), false, &[]).await;
        assert_eq!(acme.has().await.unwrap(), said, "it has a Node of its own");

        acme.is_described("1.3.0");
        let ready = acme.installer.ready(of);
        assert!(ready.is_none(), "its adapter wants a newer one");
        assert!(acme.has().await.is_err(), "there's only the old one");
        *acme.gets.lock().unwrap() = Version::new(1, 3, 0);
        let said = acme.has().await.unwrap();
        assert_eq!(said, "acme 1.3.0 with helper 1.1.0\n");

        let again = Acme::installer(&acme.home, &acme.shop, &acme.gets);
        again.expect(&[of].into());
        assert_eq!(again.now().installed, [of].into(), "after a restart");
        let its = program.path.clone();
        drop(program);
        again.keep_only(&BTreeSet::new(), false, &[]).await;
        assert!(!its.exists(), "nobody uses it anymore");
    }

    #[tokio::test]
    async fn nothing_it_needs_is_installed_unless_npm_signed_it() {
        let acme = Acme::new().await;
        acme.is_described("1.2.0");
        acme.shop.signs(HELPER, SignedBy::SomebodyElse);
        let refused = acme.has().await.unwrap_err();
        assert!(refused.contains("acme-helper isn't signed"), "{refused}");
        let left = std::fs::read_dir(acme.home.join("agents")).unwrap().count();
        assert_eq!(left, 0);
        acme.shop.signs(HELPER, SignedBy::NpmLongAgo);
        acme.shop.signs(ACME, SignedBy::NpmLongAgo);
        let refused = acme.has().await.unwrap_err();
        assert!(refused.contains("acme-agent isn't signed"), "{refused}");
    }

    #[tokio::test]
    async fn one_beside_an_agent_is_the_node_that_meh_has_now() {
        use std::os::unix::fs::MetadataExt;
        let acme = Acme::new().await;
        acme.is_described("1.2.0");
        let program = acme.installer.need(Acme::of()).await.unwrap();
        let beside = program.path.with_file_name("node");
        let which = program.path.with_file_name("which-node");
        std::fs::remove_file(&beside).unwrap();
        std::fs::write(&beside, "an older one").unwrap();
        acme.installer.need_node().await.unwrap();
        assert_eq!(std::fs::read(&beside).unwrap(), b"an older one");
        std::fs::write(&which, "/older/node").unwrap();
        acme.installer.need_node().await.unwrap();
        let [is, meant] = [&*beside, acme.installer.node()].map(|its| its.metadata().unwrap());
        assert_eq!(is.size(), meant.size());
        assert!(acme.has().await.unwrap().starts_with("acme 1.2.0"));
    }

    #[tokio::test]
    async fn one_from_npm_is_the_package_its_extension_names() {
        let npm = Npm::start().await;
        let system = current_system().unwrap();
        let said = |package: &str| -> Installed {
            let named = format!("{package}-${{SYSTEM}}");
            let its = json!({"npm": named, "since": "0.200.0", "file": "bin/acme"});
            serde_json::from_value(its).unwrap()
        };
        let its = said("acme");
        let next_major = Version::new(1, 0, 0);
        let mut files = vec![];
        for version in [NEW, NEWER, next_major] {
            let file = npm.sources().npm_file(&its, version, system).await;
            files.push(file.unwrap());
        }
        let takes = |its: &Installed, file: &AgentFile, is_any_version: bool| {
            let version = file.version.parse().unwrap();
            comes_from(its, &npm.registry(), version, file, is_any_version).ok()
        };
        let packed = Some(Comes::Packed {
            folders_around_it: 1,
            program: Some("bin/acme".to_owned()),
        });
        assert_eq!(takes(&its, &files[0], false), packed);
        assert_eq!(takes(&its, &files[1], false), packed);
        assert_eq!(takes(&said("another"), &files[1], false), None);
        assert_eq!(takes(&its, &files[2], false), None, "it may break things");
        assert_eq!(takes(&its, &files[2], true), packed, "npm's latest");
    }

    mod real_npm {
        use super::*;

        #[tokio::test]
        #[ignore = "downloads Pi from npm"]
        async fn pi_comes_with_all_it_needs() {
            let said = meh_proto::extension::ours_in(meh_bundle::manifest("pi"));
            let said = said.unwrap().agent.unwrap().program.unwrap();
            let (home, of) = (meh_testing::TestDir::new(), Harness::added("pi").unwrap());
            let installer = Installer::new(home.join("agents"), node_with_npm());
            std::fs::create_dir_all(home.join("agents")).unwrap();
            let its = said.clone();
            installer.asks(Box::new(move |asked| {
                let its = its.clone();
                Box::pin(async move {
                    let version = its.since.parse().unwrap();
                    let sources = ReleaseSources::default();
                    let file = sources.npm_file(&its, version, &asked.system).await;
                    file.map_err(|error| error.to_string())
                })
            }));
            installer.takes_programs([(of, said.clone())].into());
            let program = installer.need(of).await.unwrap();
            assert_eq!(program.version, said.since.parse().ok());
        }
    }

    #[test]
    fn every_system_has_a_checksum_for_the_node_it_gets() {
        for system in System::ALL.map(System::name) {
            let (_, sum) = node_for(system).expect("run: node scripts/node.mjs");
            assert_eq!(sum.len(), 64, "{system}");
        }
    }

    #[tokio::test]
    async fn a_missing_one_is_installed_and_stays() {
        let bench = Bench::new().await;
        assert_eq!(bench.need().await.version, Some(NEW));
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
        assert_eq!(bench.installer.now().installed, [CODEX].into());

        let asked = bench.npm.asked.lock().unwrap().len();
        drop(bench.need().await);
        assert_eq!(bench.npm.asked.lock().unwrap().len(), asked);
        bench.installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
    }

    impl Bench {
        fn hears(&self, of: Harness, newest: Version) {
            *self.npm.newest.lock().unwrap() = newest;
            self.installer.hear_newest(&[(of, newest)].into());
        }

        fn hold(&self, most: BTreeMap<Harness, Version>) {
            *self.most.lock().unwrap() = most.clone();
            self.installer.take_at_most(most);
        }

        fn next(&self) -> Option<NextAgent> {
            self.installer.now().versions[&CODEX].next.clone()
        }
    }

    #[tokio::test]
    async fn it_is_updated_once_nothing_runs_on_it() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let running = bench.need().await;
        *bench.npm.newest.lock().unwrap() = NEWER;
        installer.update(CODEX, true, || true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"], "nobody told it");

        bench.hears(CODEX, NEWER);
        installer.update(CODEX, false, || true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"], "updates are off");
        assert_eq!(bench.next(), None);

        installer.update(CODEX, true, || false).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "next-codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEW));
        assert!(installer.waits_to_change_over(CODEX));
        let next = bench.next().unwrap();
        assert_eq!((next.version.as_str(), next.problem), ("0.201.0", None));
        let left = next.by_ms.unwrap() - crate::now_ms();
        assert!((DAY.as_millis() - 60_000..=DAY.as_millis()).contains(&left.into()));
        installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders().len(), 2, "both stay");

        installer.update(CODEX, true, || true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEWER));
        assert_eq!(bench.next(), None);
        assert!(!installer.waits_to_change_over(CODEX));
        installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders().len(), 2, "a running thread keeps its own");
        drop(running);
        installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders(), ["codex-0.201.0"]);
    }

    #[tokio::test]
    async fn a_damaged_one_is_replaced() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let breaks = |name: &str| {
            let folder = bench.installer.all.join(name);
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(folder.join("left")).unwrap();
            std::fs::write(folder.join(PROGRAM), "gone").unwrap();
        };
        let has = |name: &str| program_in(CODEX, &bench.installer.all.join(name)).is_some();
        breaks("codex-0.200.0");
        breaks("next-codex-0.200.0");
        assert_eq!(bench.need().await.version, Some(NEW));
        assert!(has("codex-0.200.0"));

        bench.hears(CODEX, NEWER);
        *bench.npm.newest.lock().unwrap() = NEWER;
        breaks("next-codex-0.201.0");
        installer.update(CODEX, true, || false).await.unwrap();
        assert!(has("next-codex-0.201.0"));
        assert_eq!(bench.need().await.version, Some(NEW));

        installer.update(CODEX, true, || true).await.unwrap();
        breaks("codex-0.201.0");
        assert_eq!(bench.need().await.version, Some(NEWER));
        assert!(has("codex-0.201.0"));

        breaks("codex-0.201.0");
        installer.take_at_most([(CODEX, NEW)].into());
        *bench.npm.newest.lock().unwrap() = NEW;
        assert_eq!(bench.need().await.version, Some(NEW), "a notice holds it");
    }

    #[tokio::test]
    async fn one_that_began_a_turn_while_the_new_one_came_isnt_changed_over() {
        let bench = Bench::new().await;
        drop(bench.need().await);
        bench.hears(CODEX, NEWER);
        let came = || !bench.installer.waits_to_change_over(CODEX);
        bench.installer.update(CODEX, true, came).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEW));
    }

    #[tokio::test]
    async fn one_you_ask_for_changes_over_while_others_run_and_with_updates_off() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let running = bench.need().await;
        bench.hears(CODEX, NEWER);
        installer.ask_for_newest(CODEX).unwrap();
        installer.has_news().await;
        installer.update(CODEX, false, || false).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEWER));
        assert_eq!(running.version, Some(NEW));

        bench.hears(CODEX, Version::new(0, 202, 0));
        installer.update(CODEX, false, || false).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEWER), "it was asked once");
    }

    #[tokio::test]
    async fn only_someone_who_tries_again_clears_why_it_failed() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let has_failed = || installer.now().failed.contains_key(&CODEX);
        *bench.npm.forged.lock().unwrap() = true;
        assert!(installer.need(CODEX).await.is_err());
        assert!(has_failed());
        installer.expect(&[CODEX].into());
        assert!(has_failed(), "its own next try says nothing new");
        installer.tries_again(CODEX);
        assert!(!has_failed());
        installer.has_news().await;
        installer.keep_only(&BTreeSet::new(), false, &[]).await;
        assert!(bench.folders().is_empty(), "it was removed meanwhile");
    }

    #[tokio::test]
    async fn one_that_doesnt_work_with_meh_isnt_taken() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let hold = |most: Version| bench.hold([(CODEX, most)].into());
        *bench.npm.newest.lock().unwrap() = NEWER;

        hold(NEW);
        assert_eq!(bench.need().await.version, Some(NEW));
        bench.hears(CODEX, NEWER);
        installer.update(CODEX, true, || true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"]);

        bench.hold(BTreeMap::new());
        installer.update(CODEX, true, || false).await.unwrap();
        assert!(bench.next().is_some());
        hold(NEW);
        assert_eq!(bench.next(), None, "it's held at once");
        assert!(!installer.waits_to_change_over(CODEX));
        installer.update(CODEX, true, || true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "next-codex-0.201.0"]);
        assert_eq!(bench.next(), None);

        hold(Version::new(0, 1, 0));
        installer.update(CODEX, true, || true).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEWER));
    }

    #[tokio::test]
    async fn one_thats_held_back_while_it_comes_isnt_taken() {
        let bench = Bench::new().await;
        bench
            .installer
            .take_at_most([(CODEX, Version::new(0, 199, 0))].into());
        let held = bench.installer.need(CODEX).await.unwrap_err();
        assert_eq!(
            held.to_string(),
            "the latest version isn't supported by meh yet"
        );
        assert_eq!(bench.folders(), ["next-codex-0.200.0"]);
        assert!(bench.installer.ready(CODEX).is_none());
        bench.installer.take_at_most(BTreeMap::new());
        assert_eq!(bench.need().await.version, Some(NEW));
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
    }

    #[tokio::test]
    async fn antigravity_can_only_wait_for_a_newer_one() {
        let bench = Bench::new().await;
        let of = Harness::Antigravity;
        let most = BTreeMap::from([(of, oldest_supported(of))]);
        bench.hold(most.clone());
        let held = bench.installer.need(of).await.unwrap_err();
        assert_eq!(
            held.to_string(),
            "the latest version isn't supported by meh yet"
        );

        bench.hold(BTreeMap::new());
        drop(bench.installer.need(of).await.unwrap());
        let newer = [(of, Version::new(1, 6, 0))].into();
        bench.installer.hear_newest(&newer);
        bench.installer.update(of, true, || true).await.unwrap();
        assert_eq!(
            bench.folders(),
            ["antigravity-1.5.99"],
            "it isn't out here yet"
        );
        assert_eq!(bench.installer.now().versions[&of].next, None);
        bench.hold(most);
        bench.installer.hear_newest(&BTreeMap::new());
        let asked = bench.npm.asked.lock().unwrap().len();
        bench.installer.update(of, true, || true).await.unwrap();
        assert_eq!(bench.npm.asked.lock().unwrap().len(), asked);
        assert_eq!(bench.folders(), ["antigravity-1.5.99"]);
    }

    #[tokio::test]
    async fn only_what_npm_signed_is_used() {
        let bench = Bench::new().await;
        *bench.npm.forged.lock().unwrap() = true;
        let refused = bench.installer.need(CODEX).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            "@openai/codex isn't signed with npm's key, so it wasn't used"
        );
        assert!(bench.folders().is_empty());
        let now = bench.installer.now();
        assert_eq!(now.failed.len(), 1);
        assert!(now.installed.is_empty());
    }

    #[tokio::test]
    async fn a_gateway_cant_pass_off_a_file_as_npms() {
        let mut bench = Bench::new().await;
        let other = Npm::start().await;
        bench.installer.asks = OnceLock::new();
        bench.installer.asks(answers(&other, Arc::default()));
        let refused = bench.installer.need(CODEX).await.unwrap_err();
        assert!(refused.to_string().contains("isn't signed with npm's key"));
        assert!(bench.folders().is_empty());
    }

    #[tokio::test]
    async fn antigravity_comes_from_google_and_only_as_google_made_it() {
        let bench = Bench::new().await;
        let of = Harness::Antigravity;
        *bench.npm.forged.lock().unwrap() = true;
        let refused = bench.installer.need(of).await.unwrap_err();
        assert!(refused.to_string().contains("doesn't match its checksum"));
        assert!(bench.folders().is_empty());

        *bench.npm.forged.lock().unwrap() = false;
        let program = bench.installer.need(of).await.unwrap();
        assert_eq!(bench.folders(), ["antigravity-1.5.99"]);
        assert_eq!(program.version, GOOGLES.parse().ok());
        assert!(program.path.ends_with("antigravity-1.5.99/antigravity"));
        let asked = bench.npm.asked.lock().unwrap().clone();
        assert!(
            asked.iter().all(|name| name.ends_with(".json")),
            "{asked:?}"
        );
    }

    #[tokio::test]
    async fn one_that_doesnt_start_never_replaces_one_that_does() {
        let bench = Bench::new().await;
        drop(bench.need().await);
        bench.hears(CODEX, NEWER);
        *bench.npm.says.lock().unwrap() = Some(NEW);
        let broken = bench.installer.update(CODEX, true, || true).await;
        assert_eq!(
            broken.unwrap_err().to_string(),
            "Codex 0.201.0 doesn't start on this device"
        );
        let next = NextAgent {
            version: "0.201.0".to_owned(),
            problem: Some("Codex 0.201.0 doesn't start on this device".to_owned()),
            ..NextAgent::default()
        };
        assert_eq!(bench.next(), Some(next));
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
        assert_eq!(bench.need().await.version, Some(NEW));
    }

    fn with_claude(folder: &Path, version: &str) {
        write_stub_script(
            &folder.join(format!("claude-{version}")),
            "claude",
            "exit 1",
        );
        write_stub_script(&folder.join(sidecar::name()), "claude.mjs", "exit 1");
    }

    #[tokio::test]
    async fn claude_code_only_runs_from_the_version_that_does_all_meh_needs() {
        let bench = Bench::new().await;
        let (all, claude) = (bench.installer.all.clone(), Harness::ClaudeCode);
        with_claude(&all, "2.1.333");
        assert!(bench.installer.ready(claude).is_none());
        with_claude(&all, "2.1.334");
        assert!(bench.installer.ready(claude).is_some());
    }

    #[tokio::test]
    async fn one_thats_too_old_says_so_until_it_can_be_replaced() {
        let bench = Bench::new().await;
        let old = bench
            .installer
            .all
            .join("codex-0.149.0")
            .join(where_codex_is());
        write_stub_script(&old, "codex", "echo codex-cli 0.149.0");
        *bench.npm.newest.lock().unwrap() = Version::new(0, 149, 5);
        let refused = bench.installer.need(CODEX).await.unwrap_err();
        let why = "the latest version, 0.149.5, is too old";
        assert_eq!(refused.to_string(), why);
        let now = bench.installer.now();
        assert_eq!(now.failed, [(CODEX, why.to_owned())].into());
        assert_eq!(now.outdated, [CODEX].into());
        bench.installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders(), ["codex-0.149.0"], "nothing took its place");

        *bench.npm.newest.lock().unwrap() = NEW;
        drop(bench.need().await);
        let now = bench.installer.now();
        assert!(now.failed.is_empty() && now.outdated.is_empty(), "{now:?}");
    }

    #[tokio::test]
    async fn one_thats_waiting_replaces_one_thats_too_old_without_the_internet() {
        let bench = Bench::new().await;
        let all = bench.installer.all.clone();
        for name in ["codex-0.149.0", "next-codex-0.149.5", "next-codex-0.200.0"] {
            write_stub_script(&all.join(name).join(where_codex_is()), "codex", "exit 1");
        }
        *bench.npm.is_away.lock().unwrap() = true;
        bench
            .installer
            .take_at_most([(CODEX, Version::new(0, 199, 0))].into());
        let held = bench.installer.need(CODEX).await.unwrap_err();
        assert_eq!(held.to_string(), "couldn't reach npm");
        bench.installer.take_at_most(BTreeMap::new());
        assert_eq!(bench.need().await.version, Some(NEW));
    }

    #[test]
    fn meh_only_gets_a_node_for_where_its_own_would_be() {
        let its = format!("/home/dana/.meh/agents/{}/bin/node", node_name());
        let own = goes_in(Path::new(&its));
        assert_eq!(own, Some(Path::new("/home/dana/.meh/agents")));
        assert_eq!(goes_in(Path::new("/opt/node/bin/node")), None);
    }

    #[tokio::test]
    async fn a_folder_of_your_own_says_what_it_lacks() {
        let folder = meh_testing::TestDir::new();
        let codex = folder.join("node_modules/@openai/codex");
        let has = |version: &str| {
            write_stub_script(&codex.join(where_codex_is()), "codex", "exit 1");
            let about = json!({ "version": version }).to_string();
            std::fs::write(codex.join("package.json"), about).unwrap();
        };
        let installer = Installer::given(folder.to_path_buf(), folder.join("node"));
        let needs = async || installer.need(CODEX).await.map(drop);
        let said = needs().await.unwrap_err().to_string();
        assert_eq!(said, "it isn't in the folder MEH_AGENTS points at");
        has("0.149.0");
        let said = needs().await.unwrap_err().to_string();
        assert_eq!(said, "MEH_AGENTS points at 0.149.0, and meh needs 0.150.0");
        let asked = installer.ask_for_newest(CODEX).unwrap_err().to_string();
        assert_eq!(asked, "MEH_AGENTS decides which one runs on this device");
        assert_eq!(installer.now().failed, [(CODEX, said)].into());
        has("0.150.0");
        needs().await.unwrap();
        assert!(installer.now().failed.is_empty());
    }

    #[tokio::test]
    async fn only_agents_in_use_stay() {
        let bench = Bench::new().await;
        let [sidecar, node] = [sidecar::name(), node_name()];
        let old = [
            "claude-2.1.340",
            "claude-2.1.347",
            "claude-ee0c02644cb4",
            "codex-0.177.4",
            ".partial-codex-0.178.0",
            &sidecar,
            &node,
        ];
        for name in old {
            let folder = bench.installer.all.join(name);
            std::fs::create_dir_all(folder).unwrap();
        }
        bench
            .installer
            .keep_only(&[Harness::ClaudeCode].into(), false, &[])
            .await;
        assert_eq!(bench.folders(), ["claude-2.1.347", &sidecar, &node]);
        bench
            .installer
            .keep_only(&BTreeSet::new(), false, &[])
            .await;
        assert!(bench.folders().is_empty());
    }

    #[tokio::test]
    async fn decompress_brotli_binary_unpacks_sets_executable_and_cleans_up_on_error() {
        const VALID_BR: &[u8] = &[
            139, 8, 128, 35, 33, 47, 98, 105, 110, 47, 115, 104, 10, 101, 99, 104, 111, 32, 111,
            107, 10, 3,
        ];
        let dir = meh_testing::TestDir::new();
        let bin_dir = dir.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("acme.br"), VALID_BR).unwrap();

        let unpacked = decompress_brotli_binary(&dir, "bin/acme.br").await.unwrap();
        assert_eq!(unpacked, "bin/acme");
        assert!(!bin_dir.join("acme.br").exists());
        let body = std::fs::read_to_string(bin_dir.join("acme")).unwrap();
        assert_eq!(body, "#!/bin/sh\necho ok\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(bin_dir.join("acme"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }

        std::fs::write(bin_dir.join("bad.br"), b"not valid brotli").unwrap();
        assert!(decompress_brotli_binary(&dir, "bin/bad.br").await.is_err());
        assert!(!bin_dir.join("bad").exists());

        std::fs::write(bin_dir.join("existing"), b"keep me").unwrap();
        std::fs::write(bin_dir.join("existing.br"), VALID_BR).unwrap();
        assert!(
            decompress_brotli_binary(&dir, "bin/existing.br")
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(bin_dir.join("existing")).unwrap(), b"keep me");
    }

    fn acme_discover_spec(
        since: &str,
        with_program: bool,
        agent_info_name: Option<&str>,
    ) -> AgentInstallSpec {
        let discover: meh_proto::extension::Discover = serde_json::from_value(json!({
            "programs": ["acme-cli"],
            "extra_paths": ["~/.acme/bin"],
            "from": "https://acme.dev/install",
            "since": since,
        }))
        .unwrap();
        let program = with_program.then(|| acme_from_npm(since));
        let acp_probe = agent_info_name.map(|name| AcpIdentityProbe {
            args: vec!["--acp".into()],
            env: BTreeMap::new(),
            clear_env: vec!["ACME_KEY".into()],
            home_env: Some("ACME_HOME".into()),
            seed_files: BTreeMap::new(),
            agent_info_name: Some(name.into()),
        });
        AgentInstallSpec {
            program,
            discover: Some(discover),
            acp_probe,
        }
    }

    #[tokio::test]
    async fn discover_prefers_compatible_user_copy_on_path_and_extra_paths_and_caches_probe() {
        let acme = Acme::new().await;
        let of = Acme::of();
        let path_dir = acme.home.join("user-bin");
        let extra_home = acme.home.join("user-home");
        let extra_bin = extra_home.join(".acme/bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        std::fs::create_dir_all(&extra_bin).unwrap();
        *acme.installer.search_path_override.lock().unwrap() =
            Some(path_dir.to_string_lossy().into_owned());
        *acme.installer.home_override.lock().unwrap() = Some(extra_home.clone());

        let count_file = acme.home.join("probe-count");
        let write_cli = |dir: &Path, version: &str, agent_name: &str| {
            let script = format!(
                r#"if [ "$1" = "--version" ]; then
  echo "acme-cli {version}"
  exit 0
fi
echo x >> "{}"
read line
echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1,"agentInfo":{{"name":"{agent_name}","version":"{version}"}}}}}}'
"#,
                count_file.display()
            );
            write_stub_script(dir, "acme-cli", &script);
        };

        acme.installer
            .takes_specs([(of, acme_discover_spec("1.2.0", true, Some("Acme")))].into());
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());
        assert!(!acme.installer.should_auto_install(of));
        let missing = acme.installer.now().missing.get(&of).cloned().unwrap();
        assert!(missing.can_install);
        assert_eq!(missing.found_version, None);
        assert_eq!(missing.from.as_deref(), Some("https://acme.dev/install"));
        assert!(matches!(
            acme.installer.need(of).await,
            Err(InstallError::MissingWithUrl { .. })
        ));
        assert!(acme.installer.now().failed.is_empty());

        write_cli(&path_dir, "1.1.0", "Acme");
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());
        assert_eq!(
            acme.installer.now().missing[&of].found_version.as_deref(),
            Some("1.1.0")
        );
        assert!(matches!(
            acme.installer.need(of).await,
            Err(InstallError::DiscoveredTooOld { .. })
        ));

        write_cli(&path_dir, "1.3.0", "Impostor");
        write_cli(&extra_bin, "1.2.5", "Acme");
        acme.installer.discover(of).await;
        let ready = acme.installer.ready(of).unwrap();
        assert_eq!(ready.path, extra_bin.join("acme-cli"));
        assert_eq!(ready.version, Some(Version::new(1, 2, 5)));
        let now = acme.installer.now();
        assert!(now.installed.contains(&of));
        assert!(!now.missing.contains_key(&of));
        let ver = &now.versions[&of];
        assert_eq!(ver.source, ProgramSource::User);
        assert!(ver.is_given);

        write_cli(&path_dir, "1.4.0", "Acme");
        acme.installer.discover(of).await;
        let ready = acme.installer.ready(of).unwrap();
        assert_eq!(ready.path, path_dir.join("acme-cli"));
        assert_eq!(ready.version, Some(Version::new(1, 4, 0)));

        let probes_after_first = std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count();
        acme.installer.discover(of).await;
        let probes_after_second = std::fs::read_to_string(&count_file)
            .unwrap()
            .lines()
            .count();
        assert_eq!(probes_after_first, probes_after_second);
    }

    #[tokio::test]
    async fn user_copy_is_read_only_and_handles_disappearance_and_managed_switch() {
        let acme = Acme::new().await;
        let of = Acme::of();
        let path_dir = acme.home.join("user-bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        *acme.installer.search_path_override.lock().unwrap() =
            Some(path_dir.to_string_lossy().into_owned());
        *acme.installer.home_override.lock().unwrap() = Some(acme.home.join("empty-home"));

        write_stub_script(&path_dir, "acme-cli", "echo acme-cli v1.2.0");
        let user_bin = path_dir.join("acme-cli");
        acme.installer
            .takes_specs([(of, acme_discover_spec("1.2.0", true, None))].into());
        acme.installer.discover(of).await;
        assert_eq!(acme.installer.ready(of).unwrap().path, user_bin);

        acme.installer
            .hear_newest(&[(of, Version::new(9, 0, 0))].into());
        acme.installer.update(of, true, || true).await.unwrap();
        assert_eq!(acme.installer.ready(of).unwrap().path, user_bin);
        assert!(matches!(
            acme.installer.ask_for_newest(of),
            Err(InstallError::UserOwned)
        ));
        acme.installer.keep_only(&BTreeSet::new(), false, &[]).await;
        assert!(user_bin.is_file());

        acme.installer.set_managed(of, true);
        assert!(acme.installer.should_auto_install(of));
        let managed_program = acme.installer.need(of).await.unwrap();
        assert!(managed_program.path.starts_with(&acme.installer.all));
        assert_eq!(
            acme.installer.now().versions[&of].source,
            ProgramSource::Managed
        );
        assert!(!acme.installer.now().versions[&of].is_given);

        let matcher = acme.installer.program_match(of).unwrap();
        assert!(matcher.matches(&user_bin.to_string_lossy()));
        assert!(matcher.matches(&managed_program.path.to_string_lossy()));

        acme.installer.set_managed(of, false);
        assert_eq!(acme.installer.ready(of).unwrap().path, user_bin);

        std::fs::remove_file(&user_bin).unwrap();
        assert_eq!(acme.installer.ready(of).unwrap().path, managed_program.path);

        drop(managed_program);
        acme.installer.keep_only(&BTreeSet::new(), false, &[]).await;
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());
        assert!(matches!(
            acme.installer.need(of).await,
            Err(InstallError::MissingWithUrl { .. })
        ));
        assert!(acme.installer.now().missing.contains_key(&of));

        let installed = acme.installer.install(of).await.unwrap();
        assert!(installed.path.starts_with(&acme.installer.all));
        assert!(acme.installer.is_managed(of));
        assert_eq!(
            acme.installer.now().versions[&of].source,
            ProgramSource::Managed
        );
    }

    #[tokio::test]
    async fn discovery_only_agent_without_program_cannot_be_auto_or_manually_installed() {
        let acme = Acme::new().await;
        let of = Acme::of();
        let path_dir = acme.home.join("empty-bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        *acme.installer.search_path_override.lock().unwrap() =
            Some(path_dir.to_string_lossy().into_owned());
        *acme.installer.home_override.lock().unwrap() = Some(acme.home.join("empty-home"));

        acme.installer
            .takes_specs([(of, acme_discover_spec("1.0.0", false, None))].into());
        acme.installer.discover(of).await;
        assert!(!acme.installer.should_auto_install(of));
        let missing = &acme.installer.now().missing[&of];
        assert!(!missing.can_install);
        assert!(matches!(
            acme.installer.install(of).await,
            Err(InstallError::MissingWithUrl { .. })
        ));
        assert!(!acme.installer.is_managed(of));

        write_stub_script(&path_dir, "acme-cli", "echo invalid-output");
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());

        write_stub_script(&path_dir, "acme-cli", "echo 1.5.0");
        acme.installer.discover(of).await;
        let ready = acme.installer.ready(of).unwrap();
        assert_eq!(ready.version, Some(Version::new(1, 5, 0)));
        assert_eq!(
            acme.installer.now().versions[&of].source,
            ProgramSource::User
        );
    }

    #[tokio::test]
    async fn discovery_never_caches_failures_invalidates_on_spec_change_and_handles_upgrades() {
        let acme = Acme::new().await;
        let of = Acme::of();
        let path_dir = acme.home.join("user-bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        *acme.installer.search_path_override.lock().unwrap() =
            Some(path_dir.to_string_lossy().into_owned());
        *acme.installer.home_override.lock().unwrap() = Some(acme.home.join("empty-home"));

        acme.installer
            .takes_specs([(of, acme_discover_spec("1.2.0", true, Some("Acme")))].into());
        acme.installer.expect(&[of].into());
        assert!(!acme.installer.now().missing.contains_key(&of));
        assert!(acme.installer.now().not_installing.contains(&of));

        let gate = acme.home.join("version-ok");
        let name_file = acme.home.join("agent-name");
        std::fs::write(&name_file, "Acme").unwrap();
        let script = format!(
            r#"if [ "$1" = "--version" ]; then
  if [ ! -f "{}" ]; then exit 1; fi
  echo "acme-cli 1.2.0"
  exit 0
fi
read line
NAME=$(cat "{}")
echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1,"agentInfo":{{"name":"'"$NAME"'","version":"1.2.0"}}}}}}'
"#,
            gate.display(),
            name_file.display()
        );
        write_stub_script(&path_dir, "acme-cli", &script);

        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());
        assert!(acme.installer.now().missing.contains_key(&of));

        std::fs::write(&gate, "ok").unwrap();
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_some());

        acme.installer
            .takes_specs([(of, acme_discover_spec("1.2.0", true, Some("Other")))].into());
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());

        std::fs::write(&name_file, "Impostor").unwrap();
        acme.installer
            .takes_specs([(of, acme_discover_spec("1.5.0", true, Some("Acme")))].into());
        acme.installer.discover(of).await;
        assert_eq!(
            acme.installer.now().missing[&of].found_version.as_deref(),
            Some("1.2.0")
        );
        acme.installer
            .takes_specs([(of, acme_discover_spec("1.0.0", true, Some("Acme")))].into());
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_none());

        acme.installer.set_managed(of, true);
        std::fs::write(&name_file, "Acme").unwrap();
        acme.installer
            .takes_specs([(of, acme_discover_spec("1.0.0", false, Some("Acme")))].into());
        acme.installer.discover(of).await;
        assert!(acme.installer.ready(of).is_some());
        assert_eq!(
            acme.installer.now().versions[&of].source,
            ProgramSource::User
        );

        let notified = acme.installer.has_news.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        write_stub_script(&path_dir, "acme-cli", "echo acme-cli 1.9.0 && true");
        assert!(acme.installer.ready(of).is_none());
        notified.await;
    }

    #[tokio::test]
    async fn existing_managed_agent_gaining_discover_keeps_updating_automatically() {
        let acme = Acme::new().await;
        let of = Acme::of();
        let path_dir = acme.home.join("empty-bin");
        std::fs::create_dir_all(&path_dir).unwrap();
        *acme.installer.search_path_override.lock().unwrap() =
            Some(path_dir.to_string_lossy().into_owned());
        *acme.installer.home_override.lock().unwrap() = Some(acme.home.join("empty-home"));

        acme.is_described("1.2.0");
        assert_eq!(
            acme.installer.need(of).await.unwrap().version,
            Some(Version::new(1, 2, 0))
        );

        *acme.gets.lock().unwrap() = Version::new(1, 3, 0);
        acme.installer
            .takes_specs([(of, acme_discover_spec("1.3.0", true, None))].into());
        acme.installer.discover(of).await;
        assert!(acme.installer.should_auto_install(of));
        assert!(!acme.installer.now().missing.contains_key(&of));
        let upgraded = acme.installer.need(of).await.unwrap();
        assert_eq!(upgraded.version, Some(Version::new(1, 3, 0)));
    }
}
