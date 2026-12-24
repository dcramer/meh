pub(crate) mod agent_versions;
mod google;
pub(crate) mod npm;
pub(crate) mod published;
mod sidecar;

use crate::{
    adapter::{Reply, agents::Programs},
    desk::NO_GATEWAY,
    harness::{Source, on_device},
    home::Home,
    log_error,
    patience::answer_within,
    runner::ProgramMatch,
    search_path,
    update::trial,
};
use google::{Downloads, GoogleError};
pub use meh_harness::Program;
use meh_harness::Setup;
use meh_link::{
    api::{
        AgentVersion, NextAgent,
        agents::{AgentFile, AskForAgent},
    },
    release::{FetchError, Version, download},
    shared::is_newer_than,
};
use meh_proto::{
    extension::{Agent, Installed, NpmPackage, Published},
    profile::Harness,
    system::System,
};
use npm::{NpmError, Registry};
use published::at_version;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{
        Mutex, MutexGuard, Notify, OwnedMutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard,
        watch,
    },
};

const UNPACKS_WITHIN: Duration = Duration::from_mins(10);
const PROGRAM: &str = "program";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

const NODE: &str = include_str!("../../../.node-version").trim_ascii();
const NODE_SUMS: &str = include_str!("../../../agents/node.sums");

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("meh has no agents for {0}")]
    System(String),
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error(transparent)]
    Npm(#[from] NpmError),
    #[error(transparent)]
    Google(#[from] GoogleError),
    #[error("the newest one there is, {0}, is too old")]
    NothingNewer(Version),
    #[error("the newest one doesn't work with meh yet")]
    Held,
    #[error("{0} doesn't start on this device")]
    Broken(String),
    #[error("MEH_AGENTS decides which one runs on this device")]
    Given,
    #[error("it isn't in the folder MEH_AGENTS points at")]
    NotGiven,
    #[error("MEH_AGENTS points at {has}, and meh needs {needs}")]
    GivenTooOld { has: Version, needs: Version },
    #[error("the gateway didn't say which one to get")]
    Unreadable,
    #[error("that isn't the program its extension says")]
    AnotherOne,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, InstallError>;

fn system() -> Result<&'static str> {
    let unknown = || format!("{} on {}", std::env::consts::OS, std::env::consts::ARCH);
    System::HERE
        .map(System::name)
        .ok_or_else(|| InstallError::System(unknown()))
}

fn says_itself(of: Harness) -> Option<&'static Installed> {
    Agent::built_in(of)?.program.as_ref()
}

fn package_of<'a>(its: &'a Installed, system: &str) -> Option<NpmPackage<'a>> {
    NpmPackage::of(&its.version, its.get.get(system)?)
}

pub fn takes_npms_latest(of: Harness) -> bool {
    says_itself(of).is_some()
}

pub fn knows_system(system: &str) -> Result<()> {
    System::named(system)
        .map(drop)
        .ok_or_else(|| InstallError::System(system.to_owned()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn node_name() -> String {
    format!("node-{NODE}")
}

fn node_for(system: &str) -> Option<(String, &'static str)> {
    let archive = format!("node-v{NODE}-{system}.tar.gz");
    let mut sums = NODE_SUMS.lines().filter_map(|line| line.split_once("  "));
    let (sum, _) = sums.find(|(_, name)| *name == archive)?;
    Some((archive, sum))
}

pub fn oldest(of: Harness) -> Version {
    let said = || says_itself(of)?.version.parse().ok();
    match on_device(of).source() {
        Source::Google { oldest } => oldest,
        Source::ItsExtension => said().unwrap_or(Version::new(0, 0, 0)),
    }
}

fn program_in(of: Harness, folder: &Path) -> Option<PathBuf> {
    match on_device(of).source() {
        Source::Google { .. } => google::program(folder),
        Source::ItsExtension => {
            program_named_in(folder).or_else(|| program_in_a_package(of, folder))
        }
    }
}

fn program_in_a_package(of: Harness, folder: &Path) -> Option<PathBuf> {
    let file = says_itself(of)?.get.get(system().ok()?)?.file.as_deref()?;
    let program = folder.join(in_its_package(file));
    program.is_file().then_some(program)
}

fn in_its_package(file: &str) -> &str {
    file.split_once('/').map_or(file, |(_, rest)| rest)
}

fn program_named_in(folder: &Path) -> Option<PathBuf> {
    let named = std::fs::read_to_string(folder.join(PROGRAM)).ok()?;
    let program = folder.join(named.trim());
    program.is_file().then_some(program)
}

#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub npm: Registry,
    pub google: Downloads,
}

pub fn on_offer(
    of: Harness,
    newest: Version,
    most: Option<Version>,
    oldest: Version,
) -> Result<Version> {
    let most = most.filter(|most| *most >= oldest).unwrap_or(newest);
    if newest > most && !takes_npms_latest(of) {
        return Err(InstallError::Held);
    }
    let version = newest.min(most);
    match version < oldest {
        true => Err(InstallError::NothingNewer(version)),
        false => Ok(version),
    }
}

impl Sources {
    pub async fn newest(&self, of: Harness) -> Result<Version> {
        let system = system()?;
        if let Source::Google { .. } = on_device(of).source() {
            return Ok(self.google.newest(system).await?);
        }
        let Some(Published::AtNpm(all)) = says_itself(of).and_then(Installed::published) else {
            return Err(InstallError::Unreadable);
        };
        let newest = self.npm.newest(&all).await?;
        newest.ok_or(InstallError::Unreadable)
    }

    pub async fn elsewhere(
        &self,
        of: Harness,
        systems: BTreeSet<System>,
    ) -> BTreeMap<String, Version> {
        let mut found = BTreeMap::new();
        if takes_npms_latest(of) {
            return found;
        }
        for system in systems.into_iter().map(System::name) {
            if let Some(version) = log_error(
                "couldn't look for an agent for another system",
                self.google.newest(system).await,
            ) {
                found.insert(system.to_owned(), version);
            }
        }
        found
    }

    pub async fn file(
        &self,
        asked: &AskForAgent,
        newest: Option<Version>,
        most: Option<Version>,
    ) -> Result<AgentFile> {
        let (of, system) = (asked.harness, asked.system.as_str());
        let oldest = asked.oldest.parse().unwrap_or_else(|()| oldest(of));
        if let Source::Google { .. } = on_device(of).source() {
            let (version, file) = self.google.file(system).await?;
            on_offer(of, version, most, oldest)?;
            return Ok(file);
        }
        let its = says_itself(of).ok_or(InstallError::Unreadable)?;
        let version = on_offer(of, newest.ok_or(InstallError::Unreadable)?, most, oldest)?;
        self.file_at_npm(its, version, system).await
    }

    pub async fn file_at_npm(
        &self,
        its: &Installed,
        version: Version,
        system: &str,
    ) -> Result<AgentFile> {
        let unknown = || InstallError::System(system.to_owned());
        let download = its.get.get(system).ok_or_else(unknown)?;
        let package = package_of(its, system).ok_or(InstallError::Unreadable)?;
        let program = at_version(download, &its.version, &version.to_string()).file;
        Ok(self.npm.file(&package, version, program).await?)
    }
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
    pub installing: BTreeSet<Harness>,
    pub outdated: BTreeSet<Harness>,
    pub are_given: bool,
    pub failed: BTreeMap<Harness, String>,
    pub versions: BTreeMap<Harness, AgentVersion>,
}

pub struct Installer {
    all: PathBuf,
    node: PathBuf,
    given: bool,
    npm: Registry,
    asks: OnceLock<Asks>,
    now: watch::Sender<Agents>,
    in_use: std::sync::Mutex<BTreeMap<String, Weak<()>>>,
    most: std::sync::Mutex<BTreeMap<Harness, Version>>,
    said: std::sync::Mutex<BTreeMap<Harness, Installed>>,
    updating: std::sync::Mutex<BTreeMap<Harness, Updating>>,
    has_news: Notify,
    sidecar_turn: Mutex<()>,
    turns: std::sync::Mutex<BTreeMap<Harness, Arc<Mutex<()>>>>,
    clearing: RwLock<()>,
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
            npm: Registry::default(),
            asks: OnceLock::new(),
            now: watch::Sender::default(),
            in_use: std::sync::Mutex::default(),
            most: std::sync::Mutex::default(),
            said: std::sync::Mutex::default(),
            updating: std::sync::Mutex::default(),
            has_news: Notify::new(),
            sidecar_turn: Mutex::default(),
            turns: Harness::IN_MEH
                .map(|of| (of, Arc::default()))
                .into_iter()
                .collect::<BTreeMap<_, _>>()
                .into(),
            clearing: RwLock::default(),
        };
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
            system: system()?.to_owned(),
            oldest: self.oldest(of).to_string(),
        };
        let asks = self.asks.get();
        let asks = asks.ok_or_else(|| InstallError::Failed(NO_GATEWAY.to_owned()))?;
        let file = asks(asked).await.map_err(InstallError::Failed)?;
        let version = file.version.parse();
        let version = version.map_err(|()| InstallError::Unreadable)?;
        if version < self.oldest(of) {
            return Err(InstallError::NothingNewer(version));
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

    async fn turn(&self, of: Harness) -> (OwnedMutexGuard<()>, RwLockReadGuard<'_, ()>) {
        let its = self.turns.lock().unwrap().entry(of).or_default().clone();
        (its.lock_owned().await, self.clearing.read().await)
    }

    fn known(&self) -> Vec<Harness> {
        self.turns.lock().unwrap().keys().copied().collect()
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
        self.folders(&format!("next-{}-", kept_as(of)))
    }

    fn copy(&self, of: Harness) -> Option<Program> {
        let (version, name) = self.newest_copy(of)?;
        let path = program_in(of, &self.all.join(&name))?;
        let mut in_use = self.in_use.lock().unwrap();
        let held = in_use.get(&name).and_then(Weak::upgrade);
        let held = held.unwrap_or_default();
        in_use.insert(name, Arc::downgrade(&held));
        Some(Program {
            path,
            version: Some(version),
            in_use: held,
        })
    }

    pub fn program_match(&self, of: Harness) -> Option<ProgramMatch> {
        if self.given {
            return self.own(of).map(|own| ProgramMatch::Exact(own.path));
        }
        Some(ProgramMatch::Prefix(
            self.all.join(format!("{}-", kept_as(of))),
        ))
    }

    pub fn is_copy_of(&self, of: Harness, program: &str) -> bool {
        self.program_match(of)
            .is_some_and(|matcher| matcher.matches(program))
    }

    fn own(&self, of: Harness) -> Option<Program> {
        if self.given {
            given(&self.all, of)
        } else {
            self.copy(of)
        }
    }

    pub fn ready(&self, of: Harness) -> Option<Program> {
        self.own(of)
            .filter(|program| self.is_too_old(of, program).is_none())
            .filter(|_| !on_device(of).needs_sidecar() || self.sidecar().is_file())
    }

    fn is_too_old(&self, of: Harness, program: &Program) -> Option<Version> {
        program.version.filter(|own| *own < self.oldest(of))
    }

    fn too_old(&self, of: Harness) -> Option<Version> {
        self.is_too_old(of, &self.own(of)?)
    }

    fn oldest(&self, of: Harness) -> Version {
        let said = self.said.lock().unwrap();
        let its = said.get(&of).and_then(|its| its.version.parse().ok());
        its.unwrap_or_else(|| oldest(of))
    }

    pub fn takes_programs(&self, said: BTreeMap<Harness, Installed>) {
        let before = std::mem::replace(&mut *self.said.lock().unwrap(), said);
        if before != *self.said.lock().unwrap() {
            self.settle();
        }
    }

    fn settle(&self) {
        let ready = self
            .known()
            .into_iter()
            .filter_map(|of| Some((of, self.ready(of)?)));
        let ready: BTreeMap<_, _> = ready.collect();
        let is_pretend = meh_link::pretend::newest_agent().is_some();
        let are_given = self.given && !is_pretend;
        let versions = ready.iter().filter_map(|(of, program)| {
            let version = program.version?;
            let about = AgentVersion {
                version: version.to_string(),
                next: self.next(*of, version),
                is_given: are_given,
            };
            Some((*of, about))
        });
        let versions: BTreeMap<_, _> = versions.collect();
        let outdated = self
            .known()
            .into_iter()
            .filter(|of| self.too_old(*of).is_some());
        let outdated: BTreeSet<_> = outdated.collect();
        self.now.send_if_modified(|now| {
            let before = now.clone();
            now.installed = ready.keys().copied().collect();
            now.versions = versions;
            now.outdated = outdated;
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
        let all = self.known().into_iter().chain(newest.keys().copied());
        for of in all.collect::<BTreeSet<_>>() {
            self.note(of, |its| its.newest = newest.get(&of).copied());
        }
        self.has_news.notify_one();
    }

    pub fn ask_for_newest(&self, of: Harness) -> Result<()> {
        if self.given {
            return Err(InstallError::Given);
        }
        self.note(of, |its| its.is_asked = true);
        self.has_news.notify_one();
        Ok(())
    }

    pub async fn has_news(&self) {
        self.has_news.notified().await;
    }

    pub fn waits_to_change_over(&self, of: Harness) -> bool {
        !self.given && self.may_change_over_to(of).is_some()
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
        most.filter(|most| *most >= self.oldest(of))
    }

    pub fn expect(&self, wanted: &BTreeSet<Harness>) {
        let is_news = {
            let mut turns = self.turns.lock().unwrap();
            let before = turns.len();
            for of in wanted {
                turns.entry(*of).or_default();
            }
            turns.len() != before
        };
        if is_news {
            self.settle();
        }
        self.now.send_if_modified(|now| {
            let more: Vec<_> = wanted.difference(&now.installed).copied().collect();
            let before = now.installing.len();
            now.installing.extend(more);
            now.installing.len() != before
        });
    }

    pub async fn need(&self, of: Harness) -> Result<Program> {
        let done = match self.ready(of) {
            Some(program) => Ok(program),
            None if self.given => Err(self.what_the_folder_lacks(of)),
            None => {
                self.expect(&[of].into());
                let _turn = self.turn(of).await;
                self.bring(of).await
            }
        };
        self.settle();
        self.now.send_if_modified(|now| {
            let was_installing = now.installing.remove(&of);
            let failed = done.as_ref().err().map(ToString::to_string);
            let before = match failed.clone() {
                Some(why) => now.failed.insert(of, why),
                None => now.failed.remove(&of),
            };
            was_installing || before != failed
        });
        done
    }

    fn what_the_folder_lacks(&self, of: Harness) -> InstallError {
        let needs = self.oldest(of);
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
            false => Err(InstallError::Held),
        }
    }

    async fn changes_over(&self, of: Harness) -> Result<bool> {
        let waiting = self.may_change_over_to(of);
        let waiting = waiting.filter(|(version, _)| *version >= self.oldest(of));
        let Some((version, next)) = waiting else {
            return Ok(false);
        };
        let copy = self.all.join(copy_name(of, version));
        tokio::fs::rename(self.all.join(next), copy).await?;
        Ok(true)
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
        let said = self.said.lock().unwrap().get(&of).cloned();
        let said = said.as_ref().or_else(|| says_itself(of));
        let (folders_around_it, program) = match on_device(of).source() {
            Source::Google { .. } => (0, None),
            Source::ItsExtension => {
                let said = said.ok_or(InstallError::Unreadable)?;
                comes_from(said, &self.npm, version, file, takes_npms_latest(of))?
            }
        };
        let archive = folder.join("package.tgz");
        download(&file.url, &file.sum, &archive).await?;
        unpack(&archive, folder, folders_around_it, "unpacking it").await?;
        if let Some(program) = program {
            tokio::fs::write(folder.join(PROGRAM), program).await?;
        }
        Ok(())
    }

    pub async fn need_node(&self) -> Result<&Path> {
        if !self.given {
            let _turn = self.sidecar_turn.lock().await;
            self.install_node().await?;
        }
        Ok(&self.node)
    }

    async fn install_node(&self) -> Result<()> {
        if self.node.is_file() {
            return Ok(());
        }
        self.put(&node_name(), async |folder| unpack_node(folder).await)
            .await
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
        let partial = self.all.join(format!("partial-{name}"));
        let _ = tokio::fs::remove_dir_all(&partial).await;
        tokio::fs::create_dir_all(&partial).await?;
        if let Err(error) = fill(&partial).await {
            let _ = tokio::fs::remove_dir_all(&partial).await;
            return Err(error);
        }
        Ok(tokio::fs::rename(&partial, self.all.join(name)).await?)
    }

    pub async fn update(&self, of: Harness, is_automatic: bool, is_idle: bool) -> Result<()> {
        let _turn = self.turn(of).await;
        let has = self.newest_copy(of).map(|(version, _)| version);
        let Some(has) = has.filter(|has| !self.given && *has >= self.oldest(of)) else {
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
            let next = self.all.join(next);
            let since = std::fs::metadata(&next).and_then(|about| about.modified());
            let waited = since.ok().and_then(|since| since.elapsed().ok());
            if is_idle || is_asked || waited.is_some_and(|waited| waited >= DAY) {
                tokio::fs::rename(next, self.all.join(copy_name(of, version))).await?;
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
        if self.all.join(next_name(of, newest)).is_dir() {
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
        let next = next_name(of, version);
        if version <= has || self.all.join(&next).is_dir() {
            return Ok(());
        }
        self.fetch(of, version, &file, &next).await
    }

    fn nobody_is_installing(&self) -> Option<Turns<'_>> {
        let sidecar = self.sidecar_turn.try_lock().ok()?;
        Some((sidecar, self.clearing.try_write().ok()?))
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
        let mut names = self.all.parent().map(trial::agents).unwrap_or_default();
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
        {
            let mut in_use = self.in_use.lock().unwrap();
            in_use.retain(|_, held| held.strong_count() > 0);
            names.extend(in_use.keys().cloned());
        }
        let Ok(entries) = std::fs::read_dir(&self.all) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !names.contains(&name) {
                let _ = tokio::fs::remove_dir_all(entry.path()).await;
            }
        }
        self.settle();
    }
}

fn comes_from(
    said: &Installed,
    npm: &Registry,
    version: Version,
    file: &AgentFile,
    is_any_version: bool,
) -> Result<(u8, Option<String>)> {
    let system = system()?;
    let unknown = || InstallError::System(system.to_owned());
    let download = said.get.get(system).ok_or_else(unknown)?;
    let there = at_version(download, &said.version, &version.to_string());
    let is_the_one = said.version == version.to_string()
        && (&file.url, &file.sum) == (&download.url, &download.sha256);
    let package = package_of(said, system);
    let is_newer = is_newer_than(&version.to_string(), &said.version);
    match (&package, said.published()) {
        _ if is_the_one => {}
        (Some(package), _) if is_newer || is_any_version => npm.made(package, version, file)?,
        (None, Some(Published::AtGitHub(_))) if is_newer && file.url == there.url => {}
        _ => return Err(InstallError::AnotherOne),
    }
    let named = there.file.as_deref();
    Ok(match package {
        Some(_) => (1, named.map(in_its_package).map(str::to_owned)),
        None => (0, there.file),
    })
}

type Turns<'a> = (MutexGuard<'a, ()>, RwLockWriteGuard<'a, ()>);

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
    let system = system()?;
    let (name, sum) = node_for(system).ok_or_else(|| InstallError::System(system.to_owned()))?;
    let archive = node.join("node.tar.gz");
    let url = format!("https://nodejs.org/dist/v{NODE}/{name}");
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
    finish(tar, doing).await?;
    Ok(tokio::fs::remove_file(archive).await?)
}

async fn finish(command: Command, doing: &str) -> Result<()> {
    let output = answer_within(UNPACKS_WITHIN, command).await;
    let output = output.ok_or_else(|| InstallError::Failed(format!("{doing} took too long")))??;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let last = said
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no reason given");
    Err(InstallError::Failed(format!("{doing} failed: {last}")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gateway::github::Places;
    use aws_lc_rs::digest;
    use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use flate2::{Compression, write::GzEncoder};
    use meh_testing::{Signer, pretend};
    use serde_json::json;

    const GOOGLES: &str = "1.5.99";
    const NEW: Version = Version::new(0, 200, 0);
    const NEWER: Version = Version::new(0, 201, 0);

    pub struct Npm {
        key: Signer,
        at: String,
        pub newest: std::sync::Mutex<Version>,
        asked: std::sync::Mutex<Vec<String>>,
        pub forged: std::sync::Mutex<bool>,
        is_away: std::sync::Mutex<bool>,
        pub lags_on: std::sync::Mutex<Option<&'static str>>,
        says: std::sync::Mutex<Option<Version>>,
        pub lists: std::sync::Mutex<BTreeMap<String, Value>>,
    }

    impl Npm {
        pub async fn start() -> Arc<Self> {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let npm = Arc::new(Self {
                key: Signer::new(),
                at: format!("http://{}", listener.local_addr().unwrap()),
                newest: NEW.into(),
                asked: std::sync::Mutex::default(),
                forged: false.into(),
                is_away: false.into(),
                lags_on: None.into(),
                says: None.into(),
                lists: std::sync::Mutex::default(),
            });
            let app = Router::new()
                .route("/{package}/{version}", get(Self::list))
                .route("/files/codex/{version}", get(Self::file))
                .route("/{manifest}", get(Self::manifest))
                .route("/repos/{owner}/{name}/releases", get(Self::releases))
                .route("/files/antigravity", get(Self::antigravity))
                .with_state(npm.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            npm
        }

        pub fn as_github(&self) -> Places {
            Places {
                site: self.at.clone(),
                api: self.at.clone(),
            }
        }

        async fn releases(
            State(npm): State<Arc<Self>>,
            axum::extract::Path((owner, name)): axum::extract::Path<(String, String)>,
        ) -> std::result::Result<Json<Value>, StatusCode> {
            let list = npm.lists.lock().unwrap();
            let list = list.get(&format!("{owner}/{name}")).cloned();
            list.map(Json).ok_or(StatusCode::NOT_FOUND)
        }

        fn registry(&self) -> Registry {
            Registry {
                at: self.at.clone(),
                key: self.key.public(),
            }
        }

        fn archive(&self, version: &str) -> Vec<u8> {
            let folder = meh_testing::Folder::new();
            let version = version.split('-').next().unwrap();
            let says = self.says.lock().unwrap().map(|says| says.to_string());
            let says = says.unwrap_or_else(|| version.to_owned());
            pretend(
                &folder.join("package").join(where_codex_is()),
                "codex",
                &format!("echo codex-cli {says}"),
            );
            packed(&folder)
        }

        async fn list(
            State(npm): State<Arc<Self>>,
            axum::extract::Path((name, version)): axum::extract::Path<(String, String)>,
        ) -> Json<Value> {
            npm.asked.lock().unwrap().push(version.clone());
            let newest = npm.newest.lock().unwrap().to_string();
            let version = if version == "latest" { newest } else { version };
            let hash = digest::digest(&digest::SHA512, &npm.archive(&version));
            let integrity = format!("sha512-{}", STANDARD.encode(hash));
            let forged = *npm.forged.lock().unwrap();
            let signed = if forged { "something else" } else { &integrity };
            let signed = format!("{name}@{version}:{signed}");
            let signature = npm.key.sign(&signed);
            Json(json!({"name": name, "version": version, "dist": {
                "tarball": format!("{}/files/codex/{version}", npm.at),
                "integrity": integrity,
                "signatures": [{
                    "keyid": "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U",
                    "sig": STANDARD.encode(signature),
                }],
            }}))
        }

        fn answers(
            self: &Arc<Self>,
            most: Arc<std::sync::Mutex<BTreeMap<Harness, Version>>>,
        ) -> Asks {
            let npm = self.clone();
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

        pub fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        pub fn sources(&self) -> Sources {
            Sources {
                npm: self.registry(),
                google: Downloads {
                    at: self.at.clone(),
                },
            }
        }

        async fn manifest(
            State(npm): State<Arc<Self>>,
            axum::extract::Path(name): axum::extract::Path<String>,
        ) -> Json<Value> {
            if let Some(all) = npm.lists.lock().unwrap().get(&name) {
                return Json(all.clone());
            }
            let lags_on = npm.lags_on.lock().unwrap().map(google::platform);
            let lags = lags_on.is_some_and(|its| name == format!("{its}.json"));
            let version = if lags { "1.5.98" } else { GOOGLES };
            npm.asked.lock().unwrap().push(name);
            let whole = digest::digest(&digest::SHA512, &antigravity(GOOGLES));
            let forged = *npm.forged.lock().unwrap();
            let sum = if forged {
                "00".repeat(64)
            } else {
                hex(whole.as_ref())
            };
            Json(json!({"version": version, "sha512": sum,
                "url": format!("{}/files/antigravity", npm.at)}))
        }

        async fn antigravity() -> Vec<u8> {
            antigravity(GOOGLES)
        }

        async fn file(
            State(npm): State<Arc<Self>>,
            axum::extract::Path(version): axum::extract::Path<String>,
        ) -> Vec<u8> {
            npm.archive(&version)
        }
    }

    pub fn where_codex_is() -> &'static Path {
        let its = &says_itself(CODEX).unwrap().get[system().unwrap()];
        let file = in_its_package(its.file.as_deref().unwrap());
        Path::new(file).parent().unwrap()
    }

    fn antigravity(version: &str) -> Vec<u8> {
        let folder = meh_testing::Folder::new();
        pretend(&folder, "antigravity", &format!("echo {version}"));
        packed(&folder)
    }

    fn packed(folder: &Path) -> Vec<u8> {
        let packer = GzEncoder::new(vec![], Compression::fast());
        let mut archive = tar::Builder::new(packer);
        archive.mode(tar::HeaderMode::Deterministic);
        archive.append_dir_all("", folder).unwrap();
        archive.into_inner().unwrap().finish().unwrap()
    }

    struct Bench {
        _home: meh_testing::Folder,
        npm: Arc<Npm>,
        most: Arc<std::sync::Mutex<BTreeMap<Harness, Version>>>,
        installer: Installer,
    }

    const CODEX: Harness = Harness::Codex;

    impl Bench {
        async fn new() -> Self {
            let (home, npm) = (meh_testing::Folder::new(), Npm::start().await);
            let all = home.join("agents");
            std::fs::create_dir_all(&all).unwrap();
            let mut installer = Installer::new(all, home.join("node"));
            installer.npm = npm.registry();
            let most = Arc::<std::sync::Mutex<BTreeMap<_, _>>>::default();
            installer.asks(npm.answers(most.clone()));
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

    struct Acme {
        home: meh_testing::Folder,
        at: String,
        gets: Arc<std::sync::Mutex<AgentFile>>,
        installer: Installer,
    }

    fn acme_archive(version: &str) -> Vec<u8> {
        let folder = meh_testing::Folder::new();
        let says = format!("echo acme {version}");
        pretend(&folder.join(format!("acme-{version}/bin")), "acme", &says);
        packed(&folder)
    }

    fn sum_of(archive: &[u8]) -> String {
        hex(digest::digest(&digest::SHA256, archive).as_ref())
    }

    impl Acme {
        async fn new() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = format!("http://{}", listener.local_addr().unwrap());
            let serves = async |axum::extract::Path(name): axum::extract::Path<String>| {
                acme_archive(name.trim_end_matches(".tar.gz"))
            };
            let app = Router::new().route("/{name}", get(serves));
            tokio::spawn(async move { axum::serve(listener, app).await });
            let home = meh_testing::Folder::new();
            let gets = Arc::new(std::sync::Mutex::new(Self::file(&at, "1.2.0")));
            let installer = Self::installer(&home, &gets);
            Self {
                home,
                at,
                gets,
                installer,
            }
        }

        fn installer(home: &Path, gets: &Arc<std::sync::Mutex<AgentFile>>) -> Installer {
            let all = home.join("agents");
            std::fs::create_dir_all(&all).unwrap();
            let installer = Installer::new(all, home.join("node"));
            let gets = gets.clone();
            installer.asks(Box::new(move |_| {
                let file = gets.lock().unwrap().clone();
                Box::pin(async { Ok(file) })
            }));
            installer
        }

        fn of() -> Harness {
            Harness::added(ACME).unwrap()
        }

        fn file(at: &str, version: &str) -> AgentFile {
            AgentFile {
                version: version.to_owned(),
                url: format!("{at}/{version}.tar.gz"),
                sum: sum_of(&acme_archive(version)),
                signature: None,
                program: Some(format!("acme-{version}/bin/acme")),
            }
        }

        fn gets(&self, file: AgentFile) {
            *self.gets.lock().unwrap() = file;
        }

        fn is_described(&self, version: &str) {
            let said = Self::said(&self.at, version);
            self.installer.takes_programs([(Self::of(), said)].into());
        }

        fn said(at: &str, version: &str) -> Installed {
            let file = Self::file(at, version);
            let download = json!({"url": file.url, "sha256": file.sum, "file": file.program});
            let its = json!({"version": version,
                "get": {(system().unwrap()): download}});
            serde_json::from_value(its).unwrap()
        }

        async fn has(&self) -> std::result::Result<String, String> {
            let program = self.installer.need(Self::of()).await;
            let program = program.map_err(|error| error.to_string())?;
            Ok(program.version.unwrap().to_string())
        }
    }

    #[tokio::test]
    async fn an_agent_from_an_extension_is_the_program_its_package_names() {
        let (acme, of) = (Acme::new().await, Acme::of());
        let nobody_said = acme.has().await.unwrap_err();
        assert_eq!(nobody_said, InstallError::Unreadable.to_string());

        acme.is_described("1.2.0");
        let good = Acme::file(&acme.at, "1.2.0");
        acme.gets(AgentFile {
            sum: "00".repeat(32),
            ..good.clone()
        });
        let refused = acme.has().await.unwrap_err();
        assert_eq!(refused, InstallError::AnotherOne.to_string());

        acme.gets(good);
        let program = acme.installer.need(of).await.unwrap();
        assert_eq!(program.version, Some(Version::new(1, 2, 0)));
        let there = "with-acme-agent-1.2.0/acme-1.2.0/bin/acme";
        assert!(program.path.ends_with(there));
        assert_eq!(acme.installer.now().installed, [of].into());
        acme.installer.keep_only(&[of].into(), false, &[]).await;
        assert!(program.path.exists());

        acme.is_described("1.3.0");
        let ready = acme.installer.ready(of);
        assert!(ready.is_none(), "its adapter wants a newer one");
        assert!(acme.has().await.is_err(), "there's only the old one");
        acme.is_described("1.2.0");
        assert!(acme.installer.ready(of).is_some());

        let again = Acme::installer(&acme.home, &acme.gets);
        again.expect(&[of].into());
        assert_eq!(again.now().installed, [of].into(), "after a restart");
        let its = program.path.clone();
        drop(program);
        again.keep_only(&BTreeSet::new(), false, &[]).await;
        assert!(!its.exists(), "nobody uses it any more");
    }

    #[test]
    fn a_newer_one_only_comes_from_the_same_place_at_github() {
        let at = "https://github.com/acme/agent/releases/download/v1.2.0";
        let takes = |at: &str, file: AgentFile| {
            let said = Acme::said(at, "1.2.0");
            let version = file.version.parse().unwrap();
            comes_from(&said, &Registry::default(), version, &file, false).ok()
        };
        let its = |version: &str| Acme::file(&at.replace("1.2.0", version), version);
        let program = |version: &str| Some((0, Some(format!("acme-{version}/bin/acme"))));
        let mut newer = its("1.4.0");
        newer.program = Some("/usr/bin/evil".to_owned());
        assert_eq!(takes(at, newer.clone()), program("1.4.0"));
        assert_eq!(takes(at, its("1.2.0")), program("1.2.0"));
        for version in ["1.1.0", "2.0.0"] {
            assert_eq!(takes(at, its(version)), None, "{version}");
        }
        let another_sum = AgentFile {
            sum: "00".repeat(32),
            ..its("1.2.0")
        };
        assert_eq!(takes(at, another_sum), None);
        newer.url = newer.url.replace("acme/agent", "evil/agent");
        assert_eq!(takes(at, newer), None);
        let elsewhere = "https://acme.dev/v1.2.0";
        let newer = Acme::file("https://acme.dev/v1.4.0", "1.4.0");
        assert_eq!(takes(elsewhere, newer), None, "nobody lists those");
    }

    #[tokio::test]
    async fn one_from_npm_is_the_package_its_extension_names() {
        let npm = Npm::start().await;
        let system = system().unwrap();
        let said = |package: &str| -> Installed {
            let url = format!("https://registry.npmjs.org/{package}/-/{package}-0.200.0.tgz");
            let its = json!({"version": "0.200.0", "get": {(system):
                {"url": url, "sha256": "00".repeat(32), "file": "package/bin/acme"}}});
            serde_json::from_value(its).unwrap()
        };
        let its = said("acme");
        let next_major = Version::new(1, 0, 0);
        let mut files = vec![];
        for version in [NEWER, next_major] {
            let file = npm.sources().file_at_npm(&its, version, system).await;
            files.push(file.unwrap());
        }
        let takes = |its: &Installed, file: &AgentFile, is_any_version: bool| {
            let version = file.version.parse().unwrap();
            comes_from(its, &npm.registry(), version, file, is_any_version).ok()
        };
        let program = Some((1, Some("bin/acme".to_owned())));
        assert_eq!(takes(&its, &files[0], false), program);
        assert_eq!(takes(&said("another"), &files[0], false), None);
        assert_eq!(takes(&its, &files[1], false), None, "it may break things");
        assert_eq!(takes(&its, &files[1], true), program, "npm's latest");
    }

    mod real_github {
        use super::*;

        #[tokio::test]
        #[ignore = "downloads Pi from GitHub"]
        async fn pi_comes_from_where_its_extension_says() {
            let manifest = meh_bundle::manifest("pi");
            let program_of = meh_proto::extension::ours_in(manifest)
                .unwrap()
                .agent
                .and_then(|agent| agent.program)
                .unwrap();
            let its = &program_of.get[system().unwrap()];
            let file = AgentFile {
                version: program_of.version.clone(),
                url: its.url.clone(),
                sum: its.sha256.clone(),
                signature: None,
                program: its.file.clone(),
            };
            let home = meh_testing::Folder::new();
            let of = Harness::added("pi").unwrap();
            let installer = Acme::installer(&home, &Arc::new(file.into()));
            installer.takes_programs([(of, program_of.clone())].into());
            let program = installer.need(of).await.unwrap();
            assert_eq!(program.version, program_of.version.parse().ok());
            let said = std::process::Command::new(&program.path)
                .arg("--version")
                .output();
            let said = String::from_utf8(said.unwrap().stdout).unwrap();
            assert!(said.contains(&program_of.version), "{said}");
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
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"], "nobody told it");

        bench.hears(CODEX, NEWER);
        installer.update(CODEX, false, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"], "updates are off");
        assert_eq!(bench.next(), None);

        installer.update(CODEX, true, false).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "next-codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEW));
        assert!(installer.waits_to_change_over(CODEX));
        let next = bench.next().unwrap();
        assert_eq!((next.version.as_str(), next.problem), ("0.201.0", None));
        let left = next.by_ms.unwrap() - crate::now_ms();
        assert!((DAY.as_millis() - 60_000..=DAY.as_millis()).contains(&left.into()));
        installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders().len(), 2, "both stay");

        installer.update(CODEX, true, true).await.unwrap();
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
    async fn one_you_ask_for_changes_over_while_others_run_and_with_updates_off() {
        let bench = Bench::new().await;
        let installer = &bench.installer;
        let running = bench.need().await;
        bench.hears(CODEX, NEWER);
        installer.ask_for_newest(CODEX).unwrap();
        installer.has_news().await;
        installer.update(CODEX, false, false).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEWER));
        assert_eq!(running.version, Some(NEW));

        bench.hears(CODEX, Version::new(0, 202, 0));
        installer.update(CODEX, false, false).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEWER), "it was asked once");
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
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"]);

        bench.hold(BTreeMap::new());
        installer.update(CODEX, true, false).await.unwrap();
        assert!(bench.next().is_some());
        hold(NEW);
        assert_eq!(bench.next(), None, "it's held at once");
        assert!(!installer.waits_to_change_over(CODEX));
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "next-codex-0.201.0"]);
        assert_eq!(bench.next(), None);

        hold(Version::new(0, 1, 0));
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEWER));
    }

    #[tokio::test]
    async fn one_thats_held_back_while_it_comes_isnt_taken() {
        let bench = Bench::new().await;
        bench
            .installer
            .take_at_most([(CODEX, Version::new(0, 199, 0))].into());
        let held = bench.installer.need(CODEX).await.unwrap_err();
        assert_eq!(held.to_string(), "the newest one doesn't work with meh yet");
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
        let most = BTreeMap::from([(of, oldest(of))]);
        bench.hold(most.clone());
        let held = bench.installer.need(of).await.unwrap_err();
        assert_eq!(held.to_string(), "the newest one doesn't work with meh yet");

        bench.hold(BTreeMap::new());
        drop(bench.installer.need(of).await.unwrap());
        let newer = [(of, Version::new(1, 6, 0))].into();
        bench.installer.hear_newest(&newer);
        bench.installer.update(of, true, true).await.unwrap();
        assert_eq!(
            bench.folders(),
            ["antigravity-1.5.99"],
            "it isn't out here yet"
        );
        assert_eq!(bench.installer.now().versions[&of].next, None);
        bench.hold(most);
        bench.installer.hear_newest(&BTreeMap::new());
        let asked = bench.npm.asked.lock().unwrap().len();
        bench.installer.update(of, true, true).await.unwrap();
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
        assert!(now.installed.is_empty() && now.installing.is_empty());
    }

    #[tokio::test]
    async fn a_gateway_cant_pass_off_a_file_as_npms() {
        let mut bench = Bench::new().await;
        let other = Npm::start().await;
        bench.installer.asks = OnceLock::new();
        bench.installer.asks(other.answers(Arc::default()));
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
        let broken = bench.installer.update(CODEX, true, true).await;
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
        pretend(
            &folder.join(format!("claude-{version}")),
            "claude",
            "exit 1",
        );
        pretend(&folder.join(sidecar::name()), "claude.mjs", "exit 1");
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
    async fn one_thats_too_old_is_replaced_before_it_runs() {
        let bench = Bench::new().await;
        let old = bench
            .installer
            .all
            .join("codex-0.149.0")
            .join(where_codex_is());
        pretend(&old, "codex", "echo codex-cli 0.149.0");
        assert!(bench.installer.ready(CODEX).is_none());
        assert_eq!(bench.need().await.version, Some(NEW));
        bench.installer.keep_only(&[CODEX].into(), false, &[]).await;
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
    }

    #[tokio::test]
    async fn one_thats_too_old_says_so_until_it_can_be_replaced() {
        let bench = Bench::new().await;
        let old = bench
            .installer
            .all
            .join("codex-0.149.0")
            .join(where_codex_is());
        pretend(&old, "codex", "echo codex-cli 0.149.0");
        *bench.npm.newest.lock().unwrap() = Version::new(0, 149, 5);
        let refused = bench.installer.need(CODEX).await.unwrap_err();
        let why = "the newest one there is, 0.149.5, is too old";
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
            pretend(&all.join(name).join(where_codex_is()), "codex", "exit 1");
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

    #[tokio::test]
    async fn a_folder_of_your_own_says_what_it_lacks() {
        let folder = meh_testing::Folder::new();
        let codex = folder.join("node_modules/@openai/codex");
        let has = |version: &str| {
            pretend(&codex.join(where_codex_is()), "codex", "exit 1");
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
    async fn an_agent_nobody_uses_stays_while_a_thread_runs_it() {
        let bench = Bench::new().await;
        let runs = bench.need().await;
        bench
            .installer
            .keep_only(&BTreeSet::new(), false, &[])
            .await;
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
        drop(runs);
        bench
            .installer
            .keep_only(&BTreeSet::new(), false, &[])
            .await;
        assert!(bench.folders().is_empty());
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
            "partial-codex-0.178.0",
            &sidecar,
            &node,
        ];
        for name in old {
            std::fs::create_dir_all(bench.installer.all.join(name)).unwrap();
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
}
