pub(crate) mod agent_versions;
mod google;
mod npm;

use crate::{adapter::agents::Programs, home::Home, search_path, update::trial};
use agent_versions::oldest;
use google::{Downloads, GoogleError};
use meh_link::{
    api::{AgentVersion, NextAgent},
    release::{FetchError, Version, download},
};
use meh_proto::profile::Harness;
use npm::{NpmError, Registry};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Mutex, MutexGuard, Notify, watch},
};

const PACKAGE: &str = include_str!("../../../agents/package.json");
const LOCK: &str = include_str!("../../../agents/package-lock.json");
const SIDECAR: &str = include_str!("../../../agents/claude.mjs");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

const NODE: &str = "26.15.0";
const NODE_SUMS: [(&str, &str); 4] = [
    (
        "darwin-arm64",
        "6de622de10ad1bd66a25d6d5d9cef09aafc9b9985a79e83dfa0d52f0c93be406",
    ),
    (
        "darwin-x64",
        "4cb7bb2d4757f21159359588d340a77df31c6055af4948e0891de910474f7f06",
    ),
    (
        "linux-arm64",
        "7fee839b2ac4e5f1ed4cf56c2e484b317e9ca8e06b7829fa10ba465a98251e67",
    ),
    (
        "linux-x64",
        "a531f5c08156828506cb0db029ef0ed4c4411482a2961763bcb1408ff2dbc0c0",
    ),
];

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
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, InstallError>;

fn system() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("darwin-arm64"),
        ("macos", "x86_64") => Ok("darwin-x64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        ("linux", "x86_64") => Ok("linux-x64"),
        (os, arch) => Err(InstallError::System(format!("{os} on {arch}"))),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sidecar_packages() -> (String, String) {
    let is_codex = |name: &str| name.starts_with("@openai/");
    let without_codex = |list: &mut Value| {
        if let Some(list) = list.as_object_mut() {
            list.retain(|name, _| !is_codex(name.trim_start_matches("node_modules/")));
        }
    };
    let read = |text| serde_json::from_str::<Value>(text).unwrap_or_default();
    let (mut package, mut lock) = (read(PACKAGE), read(LOCK));
    without_codex(&mut package["dependencies"]);
    without_codex(&mut lock["packages"][""]["dependencies"]);
    without_codex(&mut lock["packages"]);
    (package.to_string(), lock.to_string())
}

fn sidecar_name() -> String {
    let (package, lock) = sidecar_packages();
    let mut hash = Sha256::new();
    for part in [NODE, &package, &lock, SIDECAR] {
        hash.update(part);
        hash.update([0]);
    }
    format!("claude-sdk-{}", &hex(&hash.finalize())[..12])
}

fn node_name() -> String {
    format!("node-{NODE}")
}

fn short_name(of: Harness) -> &'static str {
    match of {
        Harness::ClaudeCode => "claude",
        Harness::Codex => "codex",
        Harness::Antigravity => "antigravity",
    }
}

fn on_npm(of: Harness) -> Option<npm::Agent> {
    match of {
        Harness::ClaudeCode => Some(npm::Agent::Claude),
        Harness::Codex => Some(npm::Agent::Codex),
        Harness::Antigravity => None,
    }
}

fn program_in(of: Harness, folder: &Path) -> Option<PathBuf> {
    match on_npm(of) {
        Some(agent) => npm::program(agent, folder),
        None => google::program(folder),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub npm: Registry,
    pub google: Downloads,
}

impl Sources {
    pub async fn newest(&self, of: Harness) -> Result<Version> {
        Ok(match on_npm(of) {
            Some(agent) => self.npm.newest(agent).await?,
            None => self.google.newest(system()?).await?,
        })
    }

    async fn unpack(&self, of: Harness, version: Version, folder: &Path) -> Result<()> {
        let (system, archive) = (system()?, folder.join("package.tgz"));
        let folders_around_it = match on_npm(of) {
            Some(agent) => {
                self.npm.get(agent, version, system, &archive).await?;
                1
            }
            None => {
                self.google.get(version, system, &archive).await?;
                0
            }
        };
        unpack(&archive, folder, folders_around_it, "unpacking it").await
    }
}

fn copy_name(of: Harness, version: Version) -> String {
    format!("{}-{version}", short_name(of))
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
        None => Installer::new(all, node, Sources::default()),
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
    pub failed: BTreeMap<Harness, String>,
    pub versions: BTreeMap<Harness, AgentVersion>,
}

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub path: PathBuf,
    pub version: Option<Version>,
    _in_use: Arc<()>,
}

impl Program {
    fn too_old_for_meh(&self, of: Harness) -> Option<Version> {
        self.version.filter(|own| *own < oldest(of))
    }
}

#[derive(Debug)]
pub struct Installer {
    all: PathBuf,
    node: PathBuf,
    given: bool,
    sources: Sources,
    now: watch::Sender<Agents>,
    in_use: std::sync::Mutex<BTreeMap<String, Weak<()>>>,
    most: std::sync::Mutex<BTreeMap<Harness, Version>>,
    updating: std::sync::Mutex<BTreeMap<Harness, Updating>>,
    has_news: Notify,
    sidecar_turn: Mutex<()>,
    claude_turn: Mutex<()>,
    codex_turn: Mutex<()>,
    antigravity_turn: Mutex<()>,
}

#[derive(Clone, Debug, Default)]
struct Updating {
    newest: Option<Version>,
    is_asked: bool,
    fetching: Option<Version>,
    problem: Option<(Version, String)>,
}

impl Installer {
    pub fn new(all: PathBuf, node: PathBuf, sources: Sources) -> Self {
        let installer = Self {
            all,
            node,
            given: false,
            sources,
            now: watch::Sender::default(),
            in_use: std::sync::Mutex::default(),
            most: std::sync::Mutex::default(),
            updating: std::sync::Mutex::default(),
            has_news: Notify::new(),
            sidecar_turn: Mutex::default(),
            claude_turn: Mutex::default(),
            codex_turn: Mutex::default(),
            antigravity_turn: Mutex::default(),
        };
        installer.settle();
        installer
    }

    pub fn given(folder: PathBuf, node: PathBuf) -> Self {
        let mut installer = Self::new(folder, node, Sources::default());
        installer.given = true;
        installer.settle();
        installer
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
            self.all.join(sidecar_name())
        }
    }

    pub fn sidecar(&self) -> PathBuf {
        self.sidecar_folder().join("claude.mjs")
    }

    fn turn(&self, of: Harness) -> &Mutex<()> {
        match of {
            Harness::ClaudeCode => &self.claude_turn,
            Harness::Codex => &self.codex_turn,
            Harness::Antigravity => &self.antigravity_turn,
        }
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
        self.folders(&format!("{}-", short_name(of))).pop()
    }

    fn waiting(&self, of: Harness) -> Vec<(Version, String)> {
        self.folders(&format!("next-{}-", short_name(of)))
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
            _in_use: held,
        })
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
            .filter(|program| program.too_old_for_meh(of).is_none())
            .filter(|_| of != Harness::ClaudeCode || self.sidecar().is_file())
    }

    fn too_old(&self, of: Harness) -> Option<Version> {
        self.own(of)?.too_old_for_meh(of)
    }

    fn settle(&self) {
        let ready = Harness::ALL
            .into_iter()
            .filter_map(|of| Some((of, self.ready(of)?)));
        let ready: BTreeMap<_, _> = ready.collect();
        let is_pretend = meh_link::pretend::newest_agent().is_some();
        let versions = ready.iter().filter_map(|(of, program)| {
            let version = program.version?;
            let about = AgentVersion {
                version: version.to_string(),
                next: self.next(*of, version),
                is_given: self.given && !is_pretend,
            };
            Some((*of, about))
        });
        let versions: BTreeMap<_, _> = versions.collect();
        let outdated = Harness::ALL
            .into_iter()
            .filter(|of| self.too_old(*of).is_some());
        let outdated: BTreeSet<_> = outdated.collect();
        self.now.send_if_modified(|now| {
            let before = now.clone();
            now.installed = ready.keys().copied().collect();
            now.versions = versions;
            now.outdated = outdated;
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
                problem: None,
            });
        }
        if let Some(version) = its.fetching.filter(is_newer) {
            return Some(NextAgent {
                version: version.to_string(),
                ..NextAgent::default()
            });
        }
        let (version, problem) = its.problem.filter(|(version, _)| is_newer(version))?;
        Some(NextAgent {
            version: version.to_string(),
            by_ms: None,
            problem: Some(problem),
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
        for (of, version) in newest {
            self.note(*of, |its| its.newest = Some(*version));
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
    }

    fn most(&self, of: Harness) -> Option<Version> {
        let most = self.most.lock().unwrap().get(&of).copied();
        most.filter(|most| *most >= oldest(of))
    }

    async fn newest(&self, of: Harness) -> Result<Version> {
        let newest = self.sources.newest(of).await?;
        let most = self.most(of).unwrap_or(newest);
        if newest > most && on_npm(of).is_none() {
            return Err(InstallError::Held);
        }
        Ok(newest.min(most))
    }

    pub fn expect(&self, wanted: &BTreeSet<Harness>) {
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
                let _turn = self.turn(of).lock().await;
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
        let needs = oldest(of);
        self.too_old(of)
            .map_or(InstallError::NotGiven, |has| InstallError::GivenTooOld {
                has,
                needs,
            })
    }

    async fn bring(&self, of: Harness) -> Result<Program> {
        if of == Harness::ClaudeCode {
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
        let waiting = self.may_change_over_to(of);
        if let Some((version, next)) = waiting.filter(|(version, _)| *version >= oldest(of)) {
            let copy = self.all.join(copy_name(of, version));
            return Ok(tokio::fs::rename(self.all.join(next), copy).await?);
        }
        let newest = self.newest(of).await?;
        if newest < oldest(of) {
            return Err(InstallError::NothingNewer(newest));
        }
        self.fetch(of, newest, &copy_name(of, newest)).await
    }

    async fn fetch(&self, of: Harness, version: Version, name: &str) -> Result<()> {
        tracing::info!("gen_ai.agent.name" = of.name(), "installing an agent");
        self.put(name, async |folder| {
            self.sources.unpack(of, version, folder).await?;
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
        self.put(&sidecar_name(), async |folder| {
            packages(folder, &node).await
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
        let _turn = self.turn(of).lock().await;
        let Some((has, _)) = self.newest_copy(of).filter(|_| !self.given) else {
            return Ok(());
        };
        let fetched = match self.newest_told(of) {
            Some(newest) if newest > has && (is_automatic || self.updating(of).is_asked) => {
                self.fetch_next(of, newest).await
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

    fn newest_told(&self, of: Harness) -> Option<Version> {
        let newest = self.updating(of).newest?;
        match self.most(of) {
            Some(most) if newest > most => on_npm(of).map(|_| most),
            _ => Some(newest),
        }
    }

    async fn fetch_next(&self, of: Harness, newest: Version) -> Result<()> {
        let next = next_name(of, newest);
        if self.all.join(&next).is_dir() {
            return Ok(());
        }
        self.note(of, |its| {
            (its.fetching, its.problem) = (Some(newest), None);
        });
        self.settle();
        let fetched = self.fetch(of, newest, &next).await;
        let is_newer_still = matches!(fetched, Err(InstallError::Google(GoogleError::Moved)));
        let failed = fetched.as_ref().err().filter(|_| !is_newer_still);
        let problem = failed.map(|error| (newest, error.to_string()));
        self.note(of, |its| (its.fetching, its.problem) = (None, problem));
        self.settle();
        fetched
    }

    fn nobody_is_installing(&self) -> Option<Turns<'_>> {
        let sidecar = self.sidecar_turn.try_lock().ok()?;
        let mut agents = vec![];
        for of in Harness::ALL {
            agents.push(self.turn(of).try_lock().ok()?);
        }
        Some((sidecar, agents))
    }

    pub async fn keep_only(&self, used: &BTreeSet<Harness>, needs_node: bool) {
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
        for of in used {
            let copies = self.newest_copy(*of).into_iter().chain(self.waiting(*of));
            names.extend(copies.map(|(_, name)| name));
            if *of == Harness::ClaudeCode {
                names.extend([sidecar_name(), node_name()]);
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

type Turns<'a> = (MutexGuard<'a, ()>, Vec<MutexGuard<'a, ()>>);

fn given(folder: &Path, of: Harness) -> Option<Program> {
    let Some(agent) = on_npm(of) else {
        let folder = folder.join(short_name(of));
        let version = std::fs::read_to_string(folder.join("version")).unwrap_or_default();
        return Some(Program {
            path: program_in(of, &folder)?,
            version: version.trim().parse().ok(),
            _in_use: Arc::default(),
        });
    };
    let modules = folder.join("node_modules");
    let (scope, about, field) = match agent {
        npm::Agent::Claude => (
            "@anthropic-ai",
            "claude-agent-sdk/package.json",
            "claudeCodeVersion",
        ),
        npm::Agent::Codex => ("@openai", "codex/package.json", "version"),
    };
    let scope = modules.join(scope);
    let packages = std::fs::read_dir(&scope).ok()?.flatten();
    let packages = packages.map(|entry| entry.path());
    let mut packages = packages.filter(|path| !path.to_string_lossy().ends_with("-musl"));
    let path = packages.find_map(|package| npm::program(agent, &package))?;
    let about = std::fs::read(scope.join(about)).unwrap_or_default();
    let about: Value = serde_json::from_slice(&about).unwrap_or_default();
    Some(Program {
        path,
        version: about[field].as_str().and_then(|text| text.parse().ok()),
        _in_use: Arc::default(),
    })
}

fn folder_from(variable: &str, usual: &str) -> PathBuf {
    let own = std::env::var_os(variable).map(PathBuf::from);
    own.unwrap_or_else(|| crate::home::home_folder().join(usual))
}

pub fn settings_folder(of: Harness) -> PathBuf {
    match of {
        Harness::ClaudeCode => folder_from("CLAUDE_CONFIG_DIR", ".claude"),
        Harness::Codex => folder_from("CODEX_HOME", ".codex"),
        Harness::Antigravity => crate::home::home_folder().join(".gemini"),
    }
}

const OTHER_WAYS_INTO_CLAUDE: [&str; 12] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_FEDERATION_RULE_ID",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_GATEWAY",
];

const OTHER_WAYS_INTO_CODEX: [&str; 2] = ["model_provider", "cli_auth_credentials_store"];

pub fn seems_signed_in(of: Harness) -> bool {
    let folder = settings_folder(of);
    match of {
        Harness::ClaudeCode => {
            let kept = if cfg!(target_os = "macos") {
                folder_from("CLAUDE_CONFIG_DIR", "").join(".claude.json")
            } else {
                folder.join(".credentials.json")
            };
            let settings = std::fs::read(folder.join("settings.json")).unwrap_or_default();
            kept.is_file()
                || has_another_way_into_claude(&settings, |name| std::env::var(name).ok())
        }
        Harness::Codex => {
            let config = std::fs::read_to_string(folder.join("config.toml")).unwrap_or_default();
            folder.join("auth.json").is_file() || has_another_way_into_codex(&config)
        }
        Harness::Antigravity => folder.join("antigravity-cli").is_dir(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignOfASignIn {
    is_kept: bool,
    account: Option<String>,
}

pub fn sign_of_a_sign_in(of: Harness, own: Option<&Path>) -> SignOfASignIn {
    let folder = own.map_or_else(|| settings_folder(of), Path::to_owned);
    match of {
        Harness::ClaudeCode => {
            let about = own.map_or_else(|| folder_from("CLAUDE_CONFIG_DIR", ""), Path::to_owned);
            let about = std::fs::read(about.join(".claude.json")).unwrap_or_default();
            let about: Value = serde_json::from_slice(&about).unwrap_or_default();
            let account = about["oauthAccount"]["accountUuid"].as_str();
            SignOfASignIn {
                is_kept: folder.join(".credentials.json").is_file(),
                account: account.map(str::to_owned),
            }
        }
        Harness::Codex => SignOfASignIn {
            is_kept: folder.join("auth.json").is_file(),
            account: None,
        },
        Harness::Antigravity => SignOfASignIn::default(),
    }
}

fn has_another_way_into_claude(settings: &[u8], shell: impl Fn(&str) -> Option<String>) -> bool {
    let settings: Value = serde_json::from_slice(settings).unwrap_or_default();
    let is_set = |name: &str| {
        let in_settings = settings["env"][name].as_str().map(str::to_owned);
        in_settings
            .or_else(|| shell(name))
            .is_some_and(|value| !["", "0", "false"].contains(&value.as_str()))
    };
    settings["apiKeyHelper"].is_string() || OTHER_WAYS_INTO_CLAUDE.iter().any(|name| is_set(name))
}

fn has_another_way_into_codex(config: &str) -> bool {
    let top = config.lines().take_while(|line| !line.starts_with('['));
    let mut names = top.filter_map(|line| Some(line.split_once('=')?.0.trim()));
    names.any(|name| OTHER_WAYS_INTO_CODEX.contains(&name))
}

async fn unpack_node(node: &Path) -> Result<()> {
    let system = system()?;
    let sum = NODE_SUMS
        .iter()
        .find(|(name, _)| *name == system)
        .map(|(_, sum)| *sum);
    let name = format!("node-v{NODE}-{system}");
    let archive = node.join("node.tar.gz");
    let url = format!("https://nodejs.org/dist/v{NODE}/{name}.tar.gz");
    download(&url, sum.unwrap_or_default(), &archive).await?;
    unpack(&archive, node, 1, "unpacking Node").await?;
    let _ = tokio::fs::remove_dir_all(node.join("include")).await;
    Ok(())
}

async fn unpack(archive: &Path, folder: &Path, above: u8, doing: &str) -> Result<()> {
    let mut tar = Command::new("tar");
    tar.envs(search_path::latest())
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(folder)
        .arg(format!("--strip-components={above}"));
    finish(tar, doing).await?;
    Ok(tokio::fs::remove_file(archive).await?)
}

async fn packages(folder: &Path, node: &Path) -> Result<()> {
    let (package, lock) = sidecar_packages();
    for (name, text) in [
        ("package.json", &*package),
        ("package-lock.json", &*lock),
        ("claude.mjs", SIDECAR),
    ] {
        tokio::fs::write(folder.join(name), text).await?;
    }
    let bin = node.parent().unwrap_or(node);
    let npm = bin.join("../lib/node_modules/npm/bin/npm-cli.js");
    let path = search_path::latest().map(|(_, path)| path);
    let path = path.or_else(|| std::env::var("PATH").ok());
    let path = path.unwrap_or_default();
    let mut command = Command::new(node);
    command
        .arg(npm)
        .args([
            "ci",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--omit=dev",
            "--omit=optional",
        ])
        .arg("--cache")
        .arg(folder.join("cache"))
        .current_dir(folder)
        .env("PATH", format!("{}:{path}", bin.display()));
    finish(command, "installing its packages").await?;
    Ok(tokio::fs::remove_dir_all(folder.join("cache")).await?)
}

async fn finish(mut command: Command, doing: &str) -> Result<()> {
    let output = command.kill_on_drop(true).output().await?;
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
    use crate::install::agent_versions::tests::pretend;
    use aws_lc_rs::{
        digest,
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
    };
    use axum::{Json, Router, extract::State, routing::get};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;

    #[test]
    fn the_lockfile_checks_every_download() {
        let lock: Value = serde_json::from_str(LOCK).unwrap();
        for (path, package) in lock["packages"].as_object().unwrap() {
            assert!(
                path.is_empty() || package["integrity"].is_string(),
                "{path} has no checksum"
            );
        }
    }

    #[test]
    fn the_way_to_claude_comes_with_all_it_needs() {
        let (package, lock) = sidecar_packages();
        let [package, lock] = [package, lock].map(|t| serde_json::from_str::<Value>(&t).unwrap());
        let packages = lock["packages"].as_object().unwrap();
        assert_eq!(package["dependencies"], packages[""]["dependencies"]);
        assert!(packages.keys().all(|path| !path.contains("@openai/")));
        for (path, about) in packages {
            let needs = about["dependencies"].as_object().into_iter().flatten();
            for (name, _) in needs {
                let mut under = path.as_str();
                let found = loop {
                    let slash = if under.is_empty() { "" } else { "/" };
                    if packages.contains_key(&format!("{under}{slash}node_modules/{name}")) {
                        break true;
                    }
                    match under.rfind("node_modules/") {
                        Some(at) => under = under[..at].trim_end_matches('/'),
                        None => break false,
                    }
                };
                assert!(found, "{path} needs {name}");
            }
        }
    }

    #[test]
    fn an_agent_thats_set_up_without_its_own_sign_in_is_noticed() {
        let claude = |settings: &str, shell: Option<(&str, &str)>| {
            has_another_way_into_claude(settings.as_bytes(), |name| {
                shell
                    .filter(|(set, _)| *set == name)
                    .map(|(_, value)| value.to_owned())
            })
        };
        assert!(claude(r#"{"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}"#, None));
        assert!(claude(r#"{"apiKeyHelper": "vault read claude"}"#, None));
        assert!(claude("", Some(("CLAUDE_CODE_USE_VERTEX", "1"))));
        assert!(!claude("", Some(("CLAUDE_CODE_USE_VERTEX", "0"))));
        assert!(!claude(r#"{"env": {"EDITOR": "vim"}}"#, None));

        let codex = has_another_way_into_codex;
        assert!(codex("model = \"gpt\"\nmodel_provider = \"azure\"\n"));
        assert!(codex("cli_auth_credentials_store = \"keyring\"\n"));
        assert!(!codex(
            "model = \"gpt\"\n[profiles.work]\nmodel_provider = \"azure\"\n"
        ));
        assert!(!codex(""));
    }

    const GOOGLES: &str = "1.5.99";
    const NEW: Version = Version::new(0, 200, 0);
    const NEWER: Version = Version::new(0, 201, 0);

    pub struct Npm {
        key: EcdsaKeyPair,
        at: String,
        pub newest: std::sync::Mutex<Version>,
        asked: std::sync::Mutex<Vec<String>>,
        pub forged: std::sync::Mutex<bool>,
        says: std::sync::Mutex<Option<Version>>,
    }

    impl Npm {
        pub async fn start() -> Arc<Self> {
            let random = SystemRandom::new();
            let kind = &ECDSA_P256_SHA256_ASN1_SIGNING;
            let key = EcdsaKeyPair::generate_pkcs8(kind, &random).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let npm = Arc::new(Self {
                key: EcdsaKeyPair::from_pkcs8(kind, key.as_ref()).unwrap(),
                at: format!("http://{}", listener.local_addr().unwrap()),
                newest: NEW.into(),
                asked: std::sync::Mutex::default(),
                forged: false.into(),
                says: None.into(),
            });
            let app = Router::new()
                .route("/{package}/{version}", get(Self::list))
                .route("/files/codex/{version}", get(Self::file))
                .route("/{manifest}", get(Self::manifest))
                .route("/files/antigravity", get(Self::antigravity))
                .with_state(npm.clone());
            tokio::spawn(async move { axum::serve(listener, app).await });
            npm
        }

        fn registry(&self) -> Registry {
            Registry {
                at: self.at.clone(),
                key: STANDARD.encode(self.key.public_key().as_ref()),
            }
        }

        fn archive(&self, version: &str) -> Vec<u8> {
            let folder = scratch("npm");
            let version = version.split('-').next().unwrap();
            let says = self.says.lock().unwrap().map(|says| says.to_string());
            let says = says.unwrap_or_else(|| version.to_owned());
            pretend(
                &folder.join("package/vendor/here/bin"),
                "codex",
                &format!("echo codex-cli {says}"),
            );
            let made = std::process::Command::new("tar")
                .args(["-czf", "it.tgz", "--mtime=2026-01-01", "package"])
                .env("GZIP", "-n")
                .current_dir(&folder)
                .status();
            assert!(made.unwrap().success());
            let archive = std::fs::read(folder.join("it.tgz")).unwrap();
            std::fs::remove_dir_all(folder).unwrap();
            archive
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
            let signature = npm.key.sign(&SystemRandom::new(), signed.as_bytes());
            Json(json!({"name": name, "version": version, "dist": {
                "tarball": format!("{}/files/codex/{version}", npm.at),
                "integrity": integrity,
                "signatures": [{
                    "keyid": "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U",
                    "sig": STANDARD.encode(signature.unwrap()),
                }],
            }}))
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
            npm.asked.lock().unwrap().push(name);
            let whole = digest::digest(&digest::SHA512, &antigravity(GOOGLES));
            let forged = *npm.forged.lock().unwrap();
            let sum = if forged {
                "00".repeat(64)
            } else {
                hex(whole.as_ref())
            };
            Json(json!({"version": GOOGLES, "sha512": sum,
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

    fn antigravity(version: &str) -> Vec<u8> {
        let folder = scratch("google");
        pretend(&folder, "antigravity", &format!("echo {version}"));
        let made = std::process::Command::new("tar")
            .args(["-czf", "it.tgz", "--mtime=2026-01-01", "antigravity"])
            .env("GZIP", "-n")
            .current_dir(&folder)
            .status();
        assert!(made.unwrap().success());
        let archive = std::fs::read(folder.join("it.tgz")).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        archive
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = format!("meh-{name}-{:x}", rand::random::<u64>());
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    struct Bench {
        home: PathBuf,
        npm: Arc<Npm>,
        installer: Installer,
    }

    const CODEX: Harness = Harness::Codex;

    impl Bench {
        async fn new() -> Self {
            let (home, npm) = (scratch("installer"), Npm::start().await);
            let all = home.join("agents");
            std::fs::create_dir_all(&all).unwrap();
            let sources = npm.sources();
            let installer = Installer::new(all, home.join("node"), sources);
            Self {
                home,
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

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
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
        bench.installer.keep_only(&[CODEX].into(), false).await;
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
    }

    impl Bench {
        fn hears(&self, of: Harness, newest: Version) {
            *self.npm.newest.lock().unwrap() = newest;
            self.installer.hear_newest(&[(of, newest)].into());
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
        installer.keep_only(&[CODEX].into(), false).await;
        assert_eq!(bench.folders().len(), 2, "both stay");

        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "codex-0.201.0"]);
        assert_eq!(bench.need().await.version, Some(NEWER));
        assert_eq!(bench.next(), None);
        assert!(!installer.waits_to_change_over(CODEX));
        installer.keep_only(&[CODEX].into(), false).await;
        assert_eq!(bench.folders().len(), 2, "a running thread keeps its own");
        drop(running);
        installer.keep_only(&[CODEX].into(), false).await;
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
        let hold = |most: Version| installer.take_at_most([(CODEX, most)].into());
        *bench.npm.newest.lock().unwrap() = NEWER;

        hold(NEW);
        assert_eq!(bench.need().await.version, Some(NEW));
        bench.hears(CODEX, NEWER);
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0"]);

        installer.take_at_most(BTreeMap::new());
        installer.update(CODEX, true, false).await.unwrap();
        hold(NEW);
        assert!(!installer.waits_to_change_over(CODEX));
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.folders(), ["codex-0.200.0", "next-codex-0.201.0"]);
        assert_eq!(bench.next(), None);

        hold(Version::new(0, 1, 0));
        installer.update(CODEX, true, true).await.unwrap();
        assert_eq!(bench.need().await.version, Some(NEWER));
    }

    #[tokio::test]
    async fn antigravity_can_only_wait_for_a_newer_one() {
        let bench = Bench::new().await;
        let of = Harness::Antigravity;
        let most = BTreeMap::from([(of, oldest(of))]);
        bench.installer.take_at_most(most.clone());
        let held = bench.installer.need(of).await.unwrap_err();
        assert_eq!(held.to_string(), "the newest one doesn't work with meh yet");

        bench.installer.take_at_most(BTreeMap::new());
        drop(bench.installer.need(of).await.unwrap());
        bench.installer.take_at_most(most);
        let newer = [(of, Version::new(1, 6, 0))].into();
        bench.installer.hear_newest(&newer);
        bench.installer.update(of, true, true).await.unwrap();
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
            by_ms: None,
            problem: Some("Codex 0.201.0 doesn't start on this device".to_owned()),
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
        pretend(&folder.join(sidecar_name()), "claude.mjs", "exit 1");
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
        let old = bench.installer.all.join("codex-0.149.0/vendor/here/bin");
        pretend(&old, "codex", "echo codex-cli 0.149.0");
        assert!(bench.installer.ready(CODEX).is_none());
        assert_eq!(bench.need().await.version, Some(NEW));
        bench.installer.keep_only(&[CODEX].into(), false).await;
        assert_eq!(bench.folders(), ["codex-0.200.0"]);
    }

    #[tokio::test]
    async fn one_thats_too_old_says_so_until_it_can_be_replaced() {
        let bench = Bench::new().await;
        let old = bench.installer.all.join("codex-0.149.0/vendor/here/bin");
        pretend(&old, "codex", "echo codex-cli 0.149.0");
        *bench.npm.newest.lock().unwrap() = Version::new(0, 149, 5);
        let refused = bench.installer.need(CODEX).await.unwrap_err();
        let why = "the newest one there is, 0.149.5, is too old";
        assert_eq!(refused.to_string(), why);
        let now = bench.installer.now();
        assert_eq!(now.failed, [(CODEX, why.to_owned())].into());
        assert_eq!(now.outdated, [CODEX].into());
        bench.installer.keep_only(&[CODEX].into(), false).await;
        assert_eq!(bench.folders(), ["codex-0.149.0"], "nothing took its place");

        *bench.npm.newest.lock().unwrap() = NEW;
        drop(bench.need().await);
        let now = bench.installer.now();
        assert!(now.failed.is_empty() && now.outdated.is_empty(), "{now:?}");
    }

    #[tokio::test]
    async fn one_thats_waiting_replaces_one_thats_too_old_without_the_internet() {
        let mut bench = Bench::new().await;
        let all = bench.installer.all.clone();
        for name in ["codex-0.149.0", "next-codex-0.149.5", "next-codex-0.200.0"] {
            pretend(&all.join(name).join("vendor/here/bin"), "codex", "exit 1");
        }
        bench.installer.sources.npm.at = "http://127.0.0.1:1".to_owned();
        bench
            .installer
            .take_at_most([(CODEX, Version::new(0, 199, 0))].into());
        let held = bench.installer.need(CODEX).await.unwrap_err();
        assert_eq!(held.to_string(), "couldn't reach 127.0.0.1");
        bench.installer.take_at_most(BTreeMap::new());
        assert_eq!(bench.need().await.version, Some(NEW));
    }

    #[tokio::test]
    async fn a_folder_of_your_own_says_what_it_lacks() {
        let folder = scratch("given");
        let codex = folder.join("node_modules/@openai/codex");
        let has = |version: &str| {
            pretend(&codex.join("vendor/here/bin"), "codex", "exit 1");
            let about = json!({ "version": version }).to_string();
            std::fs::write(codex.join("package.json"), about).unwrap();
        };
        let installer = Installer::given(folder.clone(), folder.join("node"));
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
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[tokio::test]
    async fn only_agents_in_use_stay() {
        let bench = Bench::new().await;
        let [sidecar, node] = [sidecar_name(), node_name()];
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
            .keep_only(&[Harness::ClaudeCode].into(), false)
            .await;
        assert_eq!(bench.folders(), ["claude-2.1.347", &sidecar, &node]);
        bench.installer.keep_only(&BTreeSet::new(), false).await;
        assert!(bench.folders().is_empty());
    }
}
