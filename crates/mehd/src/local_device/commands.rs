mod unpacking;

use super::{
    LocalDevice,
    extensions::{fits_here, folder_of, within},
    last_used,
};
use crate::{
    commands::{
        AskToRun, Run,
        proxy::{self, ProxyConfig, StartedProxy},
        shell, shim,
    },
    install::{
        InstallError, Installer,
        folders::{InUse, Turns, comes_whole},
        program_named_in,
    },
    log_error,
    processes::Environment,
    search_path,
};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::command_proxy::{CommandProxyRequest, opened_for},
    release::download,
    shared::State,
};
use meh_proto::{
    extension::{AtNpm, Command, Download, ExtensionId, FilledIn, is_own, ours_in},
    id::{DeviceId, ThreadId},
    system::System,
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

pub const FETCHED: &str = "commands";
const SHIMS_DIR: &str = "bin";
const FOR_ONE_RUN: &str = "run/commands";
const ITS_FILES: &str = "files";
const ITS_SOCKET: &str = "door";
const CHANGED: &str = "that changed in meh meanwhile. Run it again";
const NOT_FOUND_YET: &str = "meh couldn't find out so far which one to get, and keeps trying";
const KEEP_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Default)]
pub struct Commands {
    turns: Arc<Turns<PathBuf>>,
    in_use: Arc<InUse>,
    laying: Mutex<()>,
    installer: OnceLock<Arc<Installer>>,
}

struct Brought {
    extension: ExtensionId,
    command: Command,
    mark: String,
    from: Option<From>,
}

#[derive(Clone)]
enum From {
    Npm(AtNpm),
    Address(Download),
}

impl From {
    fn of(command: &Command, system: System) -> Option<Self> {
        let at_npm = command.npm().filter(|npm| npm.package(system).is_some());
        let at_an_address = || command.downloads()?.get(system.name()).cloned();
        at_npm
            .cloned()
            .map(Self::Npm)
            .or_else(|| at_an_address().map(Self::Address))
    }
}

struct Runs {
    program: PathBuf,
    folder: PathBuf,
    in_use: Option<[Arc<()>; 2]>,
}

fn only_yours() -> fs::DirBuilder {
    let mut folder = fs::DirBuilder::new();
    folder.mode(0o700);
    folder
}

impl Runs {
    fn begins(root: &Path, program: PathBuf, runs: &Path, in_use: &InUse) -> io::Result<Self> {
        let folder = runs.join(format!("{:08x}", rand::random::<u32>()));
        let in_use = [root, &folder].map(|its| in_use.holds(its));
        fs::create_dir_all(runs)?;
        only_yours().create(&folder)?;
        let its = Self {
            program,
            folder,
            in_use: Some(in_use),
        };
        only_yours().create(its.files())?;
        Ok(its)
    }

    fn files(&self) -> PathBuf {
        self.folder.join(ITS_FILES)
    }

    fn socket(&self) -> PathBuf {
        self.folder.join(ITS_SOCKET)
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        let (its, in_use) = (self.folder.clone(), self.in_use.take());
        meh_telemetry::blocking(move || {
            log_error(
                "couldn't remove a command's files",
                fs::remove_dir_all(&its),
            );
            drop(in_use);
        });
    }
}

fn all_brought(state: &State) -> BTreeMap<String, Brought> {
    let Some(system) = System::HERE else {
        return BTreeMap::new();
    };
    let mut all = BTreeMap::new();
    for (id, kept) in &state.extensions {
        let ours = ours_in(&kept.manifest).ok();
        let ours = ours.filter(fits_here);
        let Some((extension, ours)) = id.parse::<ExtensionId>().ok().zip(ours) else {
            continue;
        };
        for (name, command) in ours.commands {
            let is_its = state.whose_command(&name) == Some(extension);
            let mark = command.mark();
            let command = state.newest_of(&name, command);
            if is_its && command.is_there_for(system) {
                let brought = Brought {
                    extension,
                    mark,
                    from: From::of(&command, system),
                    command,
                };
                all.insert(name, brought);
            }
        }
    }
    all
}

fn short_sum(its: &[u8]) -> String {
    let sum = Sha256::digest(its);
    sum.iter()
        .take(6)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn named(name: &str, command: &Command, from: &From) -> String {
    let its = format!("{name}-{}", command.version());
    match from {
        From::Npm(npm) => {
            let package = serde_json::to_vec(npm).unwrap_or_default();
            format!("{its}-npm-{}", short_sum(&package))
        }
        From::Address(Download { sha256, file, .. }) => {
            let its = format!("{its}-{}", sha256.get(..12).unwrap_or_default());
            let file = file.as_ref().map(|file| short_sum(file.as_bytes()));
            file.map_or(its.clone(), |file| format!("{its}-{file}"))
        }
    }
}

fn writes(folder: &Path, files: BTreeMap<String, String>) -> io::Result<()> {
    let mut its = fs::OpenOptions::new();
    its.write(true).create_new(true).mode(0o600);
    for (path, text) in files {
        let to = folder.join(path);
        let above = to.parent().unwrap_or(folder);
        only_yours().recursive(true).create(above)?;
        let mut file = its.open(to)?;
        file.write_all(text.as_bytes())?;
    }
    Ok(())
}

async fn downloads(from: &Download, name: &str, folder: &Path) -> Result<(), InstallError> {
    let (coming, program) = (folder.join(".coming"), folder.join(name));
    download(&from.url, &from.sha256, &coming).await?;
    let (from, name) = (from.clone(), name.to_owned());
    let kept = meh_telemetry::blocking(move || {
        match from.packed() {
            None => fs::rename(coming, &program)?,
            Some(how) => {
                unpacking::takes_out(how, &name, &coming, &program)?;
                fs::remove_file(coming)?;
            }
        }
        fs::set_permissions(program, fs::Permissions::from_mode(0o755))
    });
    Ok(kept.await.map_err(io::Error::other)??)
}

impl From {
    fn program_in(&self, name: &str, root: &Path) -> Option<PathBuf> {
        match self {
            Self::Npm(_) => program_named_in(root),
            Self::Address(_) => {
                let program = root.join(name);
                let its = fs::symlink_metadata(&program);
                its.is_ok_and(|its| its.is_file()).then_some(program)
            }
        }
    }

    async fn brings(
        &self,
        name: &str,
        version: &str,
        installer: Option<&Arc<Installer>>,
        root: &Path,
    ) -> Result<PathBuf, InstallError> {
        if let Some(program) = self.program_in(name, root) {
            last_used::is_now(root)?;
            if let Some(installer) = installer.filter(|_| matches!(self, Self::Npm(_))) {
                installer.renews_node_of_a_command(root).await?;
            }
            return Ok(program);
        }
        comes_whole(root, async |folder| {
            match (self, installer) {
                (Self::Address(from), _) => downloads(from, name, folder).await?,
                (Self::Npm(npm), Some(installer)) => {
                    installer.installs_a_command(npm, version, folder).await?;
                }
                (Self::Npm(_), None) => return Err(InstallError::NotHere),
            }
            Ok(last_used::is_now(folder)?)
        })
        .await?;
        let program = self.program_in(name, root);
        program.ok_or_else(|| InstallError::Broken(format!("{name} {version}")))
    }
}

impl Commands {
    async fn ready(
        &self,
        name: &str,
        brought: &Brought,
        root: &Path,
        runs: &Path,
    ) -> Result<Runs, String> {
        let Brought { command, from, .. } = brought;
        let from = from.as_ref();
        let from = from.ok_or_else(|| format!("{name} isn't there yet: {NOT_FOUND_YET}"))?;
        let root = root.join(named(name, command, from));
        let (turns, in_use) = (self.turns.clone(), self.in_use.clone());
        let installer = self.installer.get().cloned();
        let (version, from) = (command.version().to_owned(), from.clone());
        let (name, runs) = (name.to_owned(), runs.to_owned());
        let gets = tokio::spawn(async move {
            let _turn = turns.one(root.clone()).await;
            let got = from
                .brings(&name, &version, installer.as_ref(), &root)
                .await;
            let program = got.map_err(|why| format!("couldn't get {name} {version}: {why}"))?;
            Runs::begins(&root, program, &runs, &in_use).map_err(error_string)
        });
        gets.await.map_err(error_string)?
    }

    fn remove_unused(
        &self,
        all: &Path,
        runs: &Path,
        wanted: &BTreeSet<(String, String)>,
    ) -> io::Result<()> {
        let Some(nothing_comes) = self.turns.nobodys() else {
            return Ok(());
        };
        self.turns.forgets(&nothing_comes);
        for (extension, its) in within(all)? {
            for (name, root) in within(&its)? {
                let is_wanted = wanted.contains(&(extension.clone(), name));
                if !(is_wanted && last_used::is_within(&root, KEEP_UNUSED)) {
                    self.in_use.removes(&root)?;
                }
            }
            if within(&its)?.is_empty() {
                fs::remove_dir(its)?;
            }
        }
        for (_, left) in within(runs)? {
            self.in_use.removes(&left)?;
        }
        Ok(())
    }
}

pub fn all_wanted(state: &State, device: DeviceId) -> BTreeSet<(String, String)> {
    let all = all_brought(state).into_iter();
    let all = all.filter(|(_, its)| state.is_used_on(device, its.extension.as_str()));
    let all = all.filter_map(|(name, its)| {
        let folder = folder_of(state, its.extension.as_str());
        Some((folder, named(&name, &its.command, its.from.as_ref()?)))
    });
    all.collect()
}

#[derive(Debug, Default, PartialEq)]
struct Whose {
    ours: BTreeSet<String>,
    theirs: BTreeSet<String>,
}

impl Whose {
    fn among(state: &State, device: DeviceId, path: &str) -> Self {
        let mut whose = Self::default();
        for (name, its) in all_brought(state) {
            let is_mehs = !is_own(its.extension.as_str());
            let is_used = state.is_used_on(device, its.extension.as_str());
            let goes_first = is_mehs && is_used && state.drawn_for(its.extension).is_some();
            if !goes_first && shim::find_non_shim(path, &name).is_some() {
                whose.theirs.insert(name);
            } else if is_used {
                whose.ours.insert(name);
            }
        }
        whose
    }
}

impl LocalDevice {
    pub(super) fn remove_unused_commands(
        &self,
        all: &Path,
        wanted: &BTreeSet<(String, String)>,
    ) -> io::Result<()> {
        let runs = self.runs_of_commands();
        self.0.commands.remove_unused(all, &runs, wanted)
    }

    pub fn installs_commands_with(&self, installer: Arc<Installer>) {
        let _ = self.0.commands.installer.set(installer);
    }

    pub(super) fn has_commands_that_need_node(&self) -> bool {
        let state = self.state();
        all_brought(&state).into_values().any(|its| {
            let needs_node =
                matches!(&its.from, Some(From::Npm(npm)) if !npm.is_made_for_a_system());
            let is_used = state.is_used_on(self.own(), its.extension.as_str());
            needs_node && is_used && state.drawn_for(its.extension).is_some()
        })
    }

    fn runs_of_commands(&self) -> PathBuf {
        self.home().0.join(FOR_ONE_RUN)
    }

    pub fn shell_for_agents(&self, path: Option<&str>) -> Result<Environment, String> {
        let _one = self.0.commands.laying.lock().unwrap();
        let laid_out =
            shell::without_a_persons_setup(&self.home().shell(), &shell::a_persons_own(), path);
        laid_out.map_err(|error| format!("couldn't get a shell ready: {error}"))
    }

    fn shims_dir(&self) -> PathBuf {
        self.home().extensions().join(SHIMS_DIR)
    }

    pub fn lay_out_commands(&self, path: Option<&str>) {
        let Some(state) = self.heard_state() else {
            return;
        };
        let latest = search_path::latest().map(|(_, path)| path);
        let path = path.map(str::to_owned).or(latest);
        let whose = Whose::among(&state, self.own(), path.as_deref().unwrap_or_default());
        let _one = self.0.commands.laying.lock().unwrap();
        let laid_out = std::env::current_exe()
            .and_then(|mehd| shim::sync_shims(&self.shims_dir(), &mehd, &whose.ours));
        log_error("couldn't lay out commands", laid_out);
        if path.is_some() {
            self.set_info(|info| info.extensions.own_commands = whose.theirs);
        }
    }

    pub fn commands_in(&self, path: &str) -> PathBuf {
        self.lay_out_commands(Some(path));
        self.shims_dir()
    }

    pub async fn run_command(
        &self,
        thread: ThreadId,
        asked: AskToRun,
    ) -> Result<Option<Run>, String> {
        let AskToRun { name, around } = asked;
        let project = self.0.worker.project(thread).map_err(error_string)?;
        let is_off = |state: &State| {
            let brought = all_brought(state).remove(&name);
            let its = brought.map(|its| its.extension);
            its.is_some_and(|id| state.has_on(id.as_str()) && !state.uses(project, id.as_str()))
        };
        if is_off(&self.state()) {
            return Ok(None);
        }
        let looks = || {
            let state = self.state();
            let brought = all_brought(&state).remove(&name);
            let brought = brought.ok_or_else(|| format!("{name} was removed from meh"))?;
            let opened_for = opened_for(&state, project, brought.extension, &name)?;
            Ok::<_, String>((state, brought, opened_for))
        };
        let (state, brought, opened_for) = looks()?;
        let (extension, mark) = (brought.extension, brought.mark.clone());
        let kept = state.extensions.get(extension.as_str());
        let kept = kept.ok_or_else(|| format!("{name} was removed from meh"))?;
        let servers = kept.service.as_ref().map(|its| its.host().to_owned());
        let account = ours_in(&kept.manifest)?.account;
        let hosts = account.iter().flat_map(|its| its.hosts());
        let hosts = hosts.filter(|host| Some(*host) != servers.as_deref());
        let hosts = hosts.map(str::to_owned).collect();
        let fetched = self.home().extensions().join(FETCHED);
        let root = fetched.join(folder_of(&state, extension.as_str()));
        let runs = self.runs_of_commands();
        let runs = self.0.commands.ready(&name, &brought, &root, &runs).await?;
        let (_, now, now_opened_for) = looks()?;
        let is_the_same =
            now.extension == extension && now.mark == mark && now.command == brought.command;
        if !is_the_same || now_opened_for != opened_for {
            return Err(CHANGED.to_owned());
        }
        let program = runs.program.to_string_lossy().into_owned();
        let files = runs.files();
        let socket = brought.command.takes_a_socket().then(|| runs.socket());
        let local_device = Arc::downgrade(&self.0);
        let config = ProxyConfig {
            request_target: CommandProxyRequest {
                thread,
                extension,
                command: name.clone(),
                mark,
                opened_for,
                url: String::new(),
            },
            hosts,
            gateway_client: Box::new(move || LocalDevice(local_device.upgrade()?).gateway_client()),
            upstream_proxy: around,
        };
        let StartedProxy { port, key } = proxy::start(config, socket.as_deref(), runs).await?;
        let socket = socket.unwrap_or_default();
        let filled_in = FilledIn {
            proxy_url: &format!("http://meh:{key}@127.0.0.1:{port}"),
            socket: &socket.to_string_lossy(),
            key: &key,
            files: &files.to_string_lossy(),
        };
        let its = brought.command.files(&filled_in);
        let into = files.clone();
        let written = meh_telemetry::blocking(move || writes(&into, its)).await;
        written.map_err(error_string)?.map_err(error_string)?;
        Ok(Some(Run {
            program,
            environment: brought.command.env(&filled_in),
            port,
            key,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{Shop, SignedBy};
    use flate2::{Compression, write::GzEncoder};
    use meh_link::{
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Project, ProjectScope, SignedIn},
    };
    use meh_proto::extension::{InstalledExtension, Package};
    use meh_proto::id::ProjectId;
    use serde_json::{Map, json};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    const ITS: &str = "#!/bin/sh\necho acme\n";

    async fn listens() -> (String, Arc<AtomicUsize>) {
        listens_with("acme", ITS.into()).await
    }

    async fn listens_with(name: &str, its: Vec<u8>) -> (String, Arc<AtomicUsize>) {
        let asked = Arc::<AtomicUsize>::default();
        let counts = asked.clone();
        let router = axum::Router::new().fallback(async move || {
            counts.fetch_add(1, Ordering::SeqCst);
            its.clone()
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/{name}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (url, asked)
    }

    fn at(url: &str, sha256: String, file: Option<&str>) -> Download {
        Download {
            url: url.to_owned(),
            sha256,
            file: file.map(str::to_owned),
        }
    }

    fn brought(url: &str, sha256: String) -> Brought {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": sha256}});
        let command = json!({"version": "1.2.3", "get": get});
        Brought {
            extension: "own:acme".parse().unwrap(),
            command: serde_json::from_value(command).unwrap(),
            mark: String::new(),
            from: Some(From::Address(at(url, sha256, None))),
        }
    }

    fn sum() -> String {
        sum_of(ITS.as_bytes())
    }

    fn sum_of(its: &[u8]) -> String {
        let sum = Sha256::digest(its);
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn only_mehs_own_goes_before_one_that_somebody_installed() {
        let get = |system: &str| {
            let its = json!({"url": "https://acme.dev/a", "sha256": "0a".repeat(32)});
            (system.to_owned(), its)
        };
        let get: Map<_, _> = [System::OF_THE_MEHD_HERE.name()]
            .map(get)
            .into_iter()
            .collect();
        let mut state = State::default();
        for (id, command) in [("acme", "acme"), ("own:git", "git")] {
            let commands = json!({command: {"version": "1.2.3", "get": get}});
            let account = json!({
                "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
                "client": "c", "scopes": ["all"], "hosts": {"acme.dev": "Bearer"},
                "commands": commands,
            });
            let ours = json!({"api": 11, "name": id, "account": account});
            let name = id.trim_start_matches("own:");
            let manifest = json!({"name": name, "extensions": {"tools.meh": ours}});
            let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
            state.extensions.insert(id.to_owned(), kept);
        }
        let signed_in = json!({"since_ms": 1});
        let signed_in: SignedIn = serde_json::from_value(signed_in).unwrap();
        let device = DeviceId::made_at(1);
        let folder = meh_testing::TestDir::new();
        let named = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
        let is = |state: &State, ours: &[&str], theirs: &[&str]| {
            let whose = Whose::among(state, device, folder.to_str().unwrap());
            let (ours, theirs) = (named(ours), named(theirs));
            assert_eq!(whose, Whose { ours, theirs });
        };
        is(&state, &[], &[]);
        let key = DeviceKey::generate().public();
        let mut its = Device::new("atlas".to_owned(), DeviceKind::Computer, key);
        its.group = Some("Work".to_owned());
        state.devices.insert(device, its);
        let of_the_group = Project {
            group: Some("Work".to_owned()),
            ..Project::default()
        };
        state.projects.insert(ProjectId::made_at(1), of_the_group);
        state
            .projects
            .insert(ProjectId::made_at(2), Project::default());
        is(&state, &[], &[]);
        assert_eq!(all_wanted(&state, device), BTreeSet::new());
        let turned_on = |id: &str| (id.to_owned(), ProjectScope::default());
        state.extensions_used_in.extend([turned_on("acme")]);
        is(&state, &["acme"], &[]);
        assert_eq!(all_wanted(&state, device).len(), 1);
        state.extensions_used_in.extend([turned_on("own:git")]);
        is(&state, &["acme", "git"], &[]);
        for name in ["acme", "git"] {
            meh_testing::write_stub_script(&folder, name, "");
        }
        is(&state, &[], &["acme", "git"]);
        for id in ["acme", "own:git"] {
            state
                .accounts
                .insert(id.parse().unwrap(), signed_in.clone());
        }
        is(&state, &["acme"], &["git"]);
        state.extensions_off.insert("acme".to_owned());
        is(&state, &[], &["acme", "git"]);
    }

    #[tokio::test]
    async fn it_is_fetched_once_and_only_whats_right_is_kept() {
        let (all, (url, asked)) = (meh_testing::TestDir::new(), listens().await);
        let commands = Commands::default();
        let (root, runs) = (all.join("acme"), all.join("runs"));
        let ready = async |its: &Brought| commands.ready("acme", its, &root, &runs).await;
        let why = ready(&brought(&url, "0a".repeat(32))).await.err().unwrap();
        assert!(why.starts_with("couldn't get acme 1.2.3: "), "{why}");
        assert!(why.contains("doesn't match its checksum"), "{why}");
        assert_eq!(fs::read_dir(all.join("acme")).unwrap().count(), 0);
        let right = brought(&url, sum());
        let (one, two) = tokio::join!(ready(&right), ready(&right));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!(one.program, two.program);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "once for each hash");
        let said = std::process::Command::new(&one.program).output();
        assert_eq!(said.unwrap().stdout, b"acme\n");

        let elsewhere = all.join("elsewhere");
        fs::write(&elsewhere, "mine").unwrap();
        fs::remove_file(&one.program).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &one.program).unwrap();
        let again = ready(&right).await.unwrap();
        assert!(!again.program.is_symlink());
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert_eq!(fs::read(&elsewhere).unwrap(), b"mine");
    }

    fn from_npm(version: &str) -> Brought {
        let command = json!({"npm": "acme-agent", "since": version});
        let command: Command = serde_json::from_value(command).unwrap();
        Brought {
            extension: "own:acme".parse().unwrap(),
            mark: String::new(),
            from: From::of(&command, System::OF_THE_MEHD_HERE),
            command,
        }
    }

    #[tokio::test]
    async fn one_from_npm_is_there_as_a_whole_or_not_at_all() {
        let (all, shop) = (meh_testing::TestDir::new(), Shop::opens().await);
        let (fetched, runs) = (all.join("fetched"), all.join("runs"));
        let root = fetched.join("acme");
        let comes_with = |installer: Option<Installer>| {
            let commands = Commands::default();
            installer.map(|its| commands.installer.set(Arc::new(its)).is_ok());
            commands
        };
        let installer = || Some(shop.installer(all.join("agents")));
        let ready = async |commands: &Commands, version: &str| {
            let its = from_npm(version);
            commands.ready("acme", &its, &root, &runs).await
        };
        let says = async |its: &Runs| {
            let mut asks = tokio::process::Command::new(&its.program);
            String::from_utf8(meh_testing::run_command(&mut asks).await.stdout).unwrap()
        };
        let left = || fs::read_dir(&root).map_or(0, Iterator::count);

        let commands = comes_with(installer());
        shop.signs("acme-agent", SignedBy::SomebodyElse);
        let why = ready(&commands, "1.2.0").await.err().unwrap();
        let begins = "couldn't get acme 1.2.0: acme-agent isn't signed";
        assert!(why.starts_with(begins), "{why}");
        assert_eq!(left(), 0);
        shop.signs("acme-agent", SignedBy::Npm);

        let its = from_npm("1.2.0");
        let its = root.join(named("acme", &its.command, its.from.as_ref().unwrap()));
        let interrupted =
            its.with_file_name(format!(".partial-{}", its.file_name().unwrap().display()));
        fs::create_dir_all(interrupted.join("node_modules")).unwrap();
        fs::create_dir_all(&its).unwrap();
        fs::write(its.join("program"), "").unwrap();
        let (one, two) = tokio::join!(ready(&commands, "1.2.0"), ready(&commands, "1.2.0"));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!(one.program, two.program);
        assert!(one.program.starts_with(&its));
        assert_eq!(says(&one).await, "acme 1.2.0 with helper 1.0.0\n");
        assert_eq!(left(), 1, "nothing is left of what was interrupted");

        let newer = ready(&commands, "1.3.0").await.unwrap();
        assert_eq!(says(&newer).await, "acme 1.3.0 with helper 1.1.0\n");
        assert_eq!(left(), 2);

        shop.signs("acme-agent", SignedBy::SomebodyElse);
        let again = comes_with(installer());
        let node = one.program.with_file_name("which-node");
        fs::write(&node, "/older/node").unwrap();
        fs::remove_file(one.program.with_file_name("node")).unwrap();
        let after_a_restart = ready(&again, "1.2.0").await.unwrap();
        assert_ne!(fs::read(&node).unwrap(), b"/older/node");
        assert_eq!(
            says(&after_a_restart).await,
            "acme 1.2.0 with helper 1.0.0\n"
        );
        drop((one, two, newer));
        let removes = again.remove_unused(&fetched, &runs, &BTreeSet::new());
        removes.unwrap();
        let there: Vec<_> = fs::read_dir(&root).unwrap().flatten().collect();
        assert_eq!(there.len(), 1, "only the one that runs");
        assert!(after_a_restart.program.exists());
    }

    #[tokio::test]
    async fn one_that_never_arrives_holds_up_no_other() {
        let (all, (url, _)) = (meh_testing::TestDir::new(), listens().await);
        let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let never = format!("http://{}/slow", silent.local_addr().unwrap());
        let commands = Commands::default();
        let (root, runs) = (all.join("acme"), all.join("runs"));
        let (slow, right) = (brought(&never, "0a".repeat(32)), brought(&url, sum()));
        let never_comes = commands.ready("slow", &slow, &root, &runs);
        let comes = commands.ready("acme", &right, &root, &runs);
        tokio::select! {
            biased;
            _ = never_comes => panic!("nobody answered"),
            ready = comes => assert!(ready.unwrap().program.exists()),
        }
        let removes = commands.remove_unused(&all.join("acme"), &runs, &BTreeSet::new());
        removes.unwrap();
        let its = named("slow", &slow.command, slow.from.as_ref().unwrap());
        assert!(root.join(format!(".partial-{its}")).exists());
    }

    #[tokio::test]
    async fn one_file_of_an_archive_is_all_thats_kept_of_it() {
        let mut packed = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        for (path, text) in [("acme_1/README", "read me"), ("acme_1/bin/acme", ITS)] {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o755);
            packed
                .append_data(&mut header, path, text.as_bytes())
                .unwrap();
        }
        let packed = packed.into_inner().unwrap().finish().unwrap();
        let sum = sum_of(&packed);
        let (url, _) = listens_with("acme.tar.gz", packed).await;
        let (all, commands) = (meh_testing::TestDir::new(), Commands::default());
        let from_its = |file| Some(From::Address(at(&url, sum.clone(), file)));
        let mut from = brought(&url, sum.clone());
        let (root, runs) = (all.join("acme"), all.join("runs"));
        let ready = async |from: &Brought| commands.ready("acme", from, &root, &runs).await;
        from.from = from_its(Some("bin/acme"));
        let why = ready(&from).await.err().unwrap();
        assert!(why.contains("bin/acme isn't in it"), "{why}");
        assert_eq!(fs::read_dir(all.join("acme")).unwrap().count(), 0);
        from.from = None;
        let why = ready(&from).await.err().unwrap();
        assert!(why.contains("keeps trying"), "{why}");
        from.from = from_its(None);
        let by_name = ready(&from).await.unwrap();
        assert_eq!(fs::read(&by_name.program).unwrap(), ITS.as_bytes());
        from.from = from_its(Some("acme_1/bin/acme"));
        let one = ready(&from).await.unwrap();
        let named = |its: &Option<From>| named("acme", &from.command, its.as_ref().unwrap());
        assert_ne!(named(&from_its(Some("acme_1-bin/acme"))), named(&from.from));
        let said = std::process::Command::new(&one.program).output();
        assert_eq!(said.unwrap().stdout, b"acme\n");
        let left = fs::read_dir(one.program.parent().unwrap()).unwrap();
        let left: BTreeSet<_> = left.map(|it| it.unwrap().file_name()).collect();
        assert!(
            !left
                .iter()
                .any(|it| it.to_string_lossy().starts_with(".acme"))
        );
    }

    #[tokio::test]
    async fn each_run_has_an_empty_folder_that_goes_with_it() {
        let (all, (url, _)) = (meh_testing::TestDir::new(), listens().await);
        let commands = Commands::default();
        let right = brought(&url, sum());
        let (fetched, runs) = (all.join("fetched"), all.join("runs"));
        let root = fetched.join("acme");
        let ready = async || commands.ready("acme", &right, &root, &runs).await.unwrap();
        let (one, two) = (ready().await, ready().await);
        assert_ne!(one.folder, two.folder);
        let only_yours = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(only_yours(&one.folder), 0o700);
        let its = ["kept", "acme/deep/config.toml"].map(|at| (at.to_owned(), at.to_owned()));
        writes(&one.files(), its.into()).unwrap();
        for (at, mode) in [
            ("kept", 0o600),
            ("acme", 0o700),
            ("acme/deep", 0o700),
            ("acme/deep/config.toml", 0o600),
        ] {
            assert_eq!(only_yours(&one.files().join(at)), mode, "{at}");
        }
        assert_eq!(fs::read_dir(two.files()).unwrap().count(), 0);
        let left = runs.join("left-by-a-crash");
        fs::create_dir(&left).unwrap();
        let removes = commands.remove_unused(&fetched, &runs, &BTreeSet::new());
        removes.unwrap();
        assert!(!left.exists());
        assert!(one.files().exists() && one.program.exists());
        let folder = one.folder.clone();
        drop(one);
        meh_testing::until(async || folder.exists(), |is_there| !is_there).await;
        assert!(two.files().exists());
    }

    #[tokio::test]
    async fn what_was_replaced_or_isnt_used_goes_and_what_runs_stays() {
        let (all, its_runs) = (meh_testing::TestDir::new(), meh_testing::TestDir::new());
        let commands = Commands::default();
        let roots = ["new", "old", "unused", "runs"].map(|name| all.join("acme.1").join(name));
        for root in &roots {
            fs::create_dir_all(root).unwrap();
            last_used::is_now(root).unwrap();
        }
        last_used::was_long_ago(&roots[2]);
        let runs = Runs::begins(
            &roots[3],
            roots[3].join("acme"),
            &its_runs,
            &commands.in_use,
        )
        .unwrap();
        let wanted = ["new", "unused"].map(|name| ("acme.1".to_owned(), name.to_owned()));
        let wanted = BTreeSet::from(wanted);
        let removes = |wanted| commands.remove_unused(&all, &its_runs, wanted).unwrap();
        removes(&wanted);
        assert_eq!(
            roots.each_ref().map(|root| root.exists()),
            [true, false, false, true]
        );
        drop(runs);
        let left = async || {
            let removes = commands.remove_unused(&all, &its_runs, &BTreeSet::new());
            removes.unwrap();
            fs::read_dir(&all).unwrap().count()
        };
        meh_testing::until(left, |left| *left == 0).await;
    }
}
