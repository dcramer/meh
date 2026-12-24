mod unpacking;

use super::{
    Desk,
    extensions::{fits_here, folder_of, keep_only, within},
    last_used,
};
use crate::{
    commands::{
        AskToRun, Run,
        door::{self, Leads, Opened},
        shell, stand_in,
    },
    install::{Installer, program_named_in, takes_its_place},
    log_error,
    private::{bring_folder_to_disk, bring_to_disk},
    processes::Environment,
    search_path,
    words::say,
};
use meh_link::{
    api::door::{AskThroughDoor, opened_for},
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
const STAND_INS: &str = "bin";
const FOR_ONE_RUN: &str = "run/commands";
const ITS_FILES: &str = "files";
const ITS_SOCKET: &str = "door";
const CHANGED: &str = "that changed in meh meanwhile. Run it again";
const NOT_FOUND_YET: &str = "meh couldn't find out so far which one to get, and keeps trying";
const KEEP_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

type Running = Arc<Mutex<BTreeMap<PathBuf, usize>>>;

#[derive(Default)]
pub struct Commands {
    getting: Arc<Getting>,
    running: Running,
    laying: Mutex<()>,
    installer: OnceLock<Arc<Installer>>,
}

#[derive(Default)]
struct Getting {
    any: tokio::sync::RwLock<()>,
    each: Mutex<BTreeMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

impl Getting {
    fn one(&self, root: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let mut each = self.each.lock().unwrap();
        each.entry(root.to_owned()).or_default().clone()
    }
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
    root: PathBuf,
    program: PathBuf,
    folder: PathBuf,
    running: Running,
}

fn only_yours() -> fs::DirBuilder {
    let mut folder = fs::DirBuilder::new();
    folder.mode(0o700);
    folder
}

impl Runs {
    fn begins(root: PathBuf, program: PathBuf, runs: &Path, running: &Running) -> io::Result<Self> {
        let folder = runs.join(format!("{:08x}", rand::random::<u32>()));
        fs::create_dir_all(runs)?;
        only_yours().create(&folder)?;
        let mut all = running.lock().unwrap();
        for folder in [&root, &folder] {
            *all.entry(folder.clone()).or_default() += 1;
        }
        drop(all);
        let its = Self {
            root,
            program,
            folder,
            running: running.clone(),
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
        let (root, its) = (self.root.clone(), self.folder.clone());
        let running = self.running.clone();
        meh_telemetry::blocking(move || {
            log_error(
                "couldn't remove a command's files",
                fs::remove_dir_all(&its),
            );
            let mut all = running.lock().unwrap();
            for folder in [&root, &its] {
                let runs = all.entry(folder.clone()).or_default();
                *runs = runs.saturating_sub(1);
                if *runs == 0 {
                    all.remove(folder);
                }
            }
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

fn unpacks(download: &Download, name: &str, coming: PathBuf) -> io::Result<PathBuf> {
    let Some(how) = download.packed() else {
        return Ok(coming);
    };
    let unpacked = coming.with_extension("unpacked");
    unpacking::takes_out(how, name, &coming, &unpacked)?;
    fs::remove_file(coming)?;
    Ok(unpacked)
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

fn keeps(coming: &Path, program: &Path) -> io::Result<()> {
    fs::set_permissions(coming, fs::Permissions::from_mode(0o755))?;
    bring_to_disk(coming)?;
    fs::rename(coming, program)?;
    bring_folder_to_disk(program)
}

async fn downloads(from: Download, name: &str, root: &Path) -> Result<PathBuf, String> {
    let program = root.join(name);
    fs::create_dir_all(root).map_err(say)?;
    last_used::is_now(root).map_err(say)?;
    if fs::symlink_metadata(&program).is_ok_and(|its| its.is_file()) {
        return Ok(program);
    }
    let coming = root.join(format!(".{name}.coming"));
    let got = download(&from.url, &from.sha256, &coming).await;
    let got = match got.map_err(|why| why.to_string()) {
        Ok(()) => {
            let (name, to) = (name.to_owned(), program.clone());
            let kept = meh_telemetry::blocking(move || keeps(&unpacks(&from, &name, coming)?, &to));
            kept.await.map_err(say)?.map_err(say)
        }
        Err(why) => Err(why),
    };
    if got.is_err() {
        let _ = fs::remove_dir_all(root);
    }
    got.map(|()| program)
}

async fn installs(
    installer: Option<&Arc<Installer>>,
    npm: &AtNpm,
    version: &str,
    root: &Path,
) -> Result<PathBuf, String> {
    if let Some(program) = program_named_in(root) {
        last_used::is_now(root).map_err(say)?;
        if let Some(installer) = installer {
            installer
                .renews_node_of_a_command(root)
                .await
                .map_err(say)?;
        }
        return Ok(program);
    }
    let installer = installer.ok_or("this meh can't install programs")?;
    let coming = root.with_added_extension("coming");
    match fs::remove_dir_all(&coming) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(say(error)),
        _ => {}
    }
    fs::create_dir_all(&coming).map_err(say)?;
    let installed = installer.installs_a_command(npm, version, &coming).await;
    let installed = async {
        installed.map_err(say)?;
        last_used::is_now(&coming).map_err(say)?;
        takes_its_place(&coming, root).await.map_err(say)?;
        program_named_in(root).ok_or_else(|| "its program is missing".to_owned())
    };
    let installed = installed.await;
    if installed.is_err() {
        let _ = fs::remove_dir_all(&coming);
    }
    installed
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
        let (getting, running) = (self.getting.clone(), self.running.clone());
        let installer = self.installer.get().cloned();
        let (version, from) = (command.version().to_owned(), from.clone());
        let (name, runs) = (name.to_owned(), runs.to_owned());
        let gets = tokio::spawn(async move {
            let _nothing_goes = getting.any.read().await;
            let one = getting.one(&root);
            let _one = one.lock().await;
            let got = match from {
                From::Address(from) => downloads(from, &name, &root).await,
                From::Npm(npm) => installs(installer.as_ref(), &npm, &version, &root).await,
            };
            let program = got.map_err(|why| format!("couldn't get {name} {version}: {why}"))?;
            Runs::begins(root, program, &runs, &running).map_err(say)
        });
        gets.await.map_err(say)?
    }

    fn remove_unused(
        &self,
        all: &Path,
        runs: &Path,
        wanted: &BTreeSet<(String, String)>,
    ) -> io::Result<()> {
        let Ok(_nothing_comes) = self.getting.any.try_write() else {
            return Ok(());
        };
        self.getting.each.lock().unwrap().clear();
        let running = self.running.lock().unwrap().clone();
        keep_only(all, |folder, its| {
            let root = all.join(folder).join(its);
            let is_wanted = wanted.contains(&(folder.to_owned(), its.to_owned()));
            running.contains_key(&root) || is_wanted && last_used::is_within(&root, KEEP_UNUSED)
        })?;
        for (_, left) in within(runs)? {
            if !running.contains_key(&left) {
                fs::remove_dir_all(left)?;
            }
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
            if !goes_first && stand_in::somebodys_own(path, &name).is_some() {
                whose.theirs.insert(name);
            } else if is_used {
                whose.ours.insert(name);
            }
        }
        whose
    }
}

impl Desk {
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

    fn stand_ins(&self) -> PathBuf {
        self.home().extensions().join(STAND_INS)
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
            .and_then(|mehd| stand_in::lay_out(&self.stand_ins(), &mehd, &whose.ours));
        log_error("couldn't lay out commands", laid_out);
        if path.is_some() {
            self.set_info(|info| info.extensions.own_commands = whose.theirs);
        }
    }

    pub fn commands_in(&self, path: &str) -> PathBuf {
        self.lay_out_commands(Some(path));
        self.stand_ins()
    }

    pub async fn run_command(
        &self,
        thread: ThreadId,
        asked: AskToRun,
    ) -> Result<Option<Run>, String> {
        let AskToRun { name, around } = asked;
        let project = self.0.worker.project(thread).map_err(say)?;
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
        let desk = Arc::downgrade(&self.0);
        let leads = Leads {
            ask: AskThroughDoor {
                thread,
                extension,
                command: name.clone(),
                mark,
                opened_for,
                url: String::new(),
            },
            hosts,
            way: Box::new(move || Desk(desk.upgrade()?).way()),
            around,
        };
        let Opened { port, key } = door::open(leads, socket.as_deref(), runs).await?;
        let socket = socket.unwrap_or_default();
        let filled_in = FilledIn {
            door: &format!("http://meh:{key}@127.0.0.1:{port}"),
            socket: &socket.to_string_lossy(),
            key: &key,
            files: &files.to_string_lossy(),
        };
        let its = brought.command.files(&filled_in);
        let into = files.clone();
        let written = meh_telemetry::blocking(move || writes(&into, its)).await;
        written.map_err(say)?.map_err(say)?;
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
        shared::{Device, Project, SignedIn, UsedIn},
    };
    use meh_proto::extension::{Kept, Package};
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
            let kept = Kept::without_files(&Package::new(manifest.to_string(), ""));
            state.extensions.insert(id.to_owned(), kept);
        }
        let signed_in = json!({"since_ms": 1});
        let signed_in: SignedIn = serde_json::from_value(signed_in).unwrap();
        let device = DeviceId::made_at(1);
        let folder = meh_testing::Folder::new();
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
        let turned_on = |id: &str| (id.to_owned(), UsedIn::default());
        state.extensions_used_in.extend([turned_on("acme")]);
        is(&state, &["acme"], &[]);
        assert_eq!(all_wanted(&state, device).len(), 1);
        state.extensions_used_in.extend([turned_on("own:git")]);
        is(&state, &["acme", "git"], &[]);
        for name in ["acme", "git"] {
            let theirs = folder.join(name);
            fs::write(&theirs, "").unwrap();
            fs::set_permissions(&theirs, fs::Permissions::from_mode(0o755)).unwrap();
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
        let (all, (url, asked)) = (meh_testing::Folder::new(), listens().await);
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
        let (all, shop) = (meh_testing::Folder::new(), Shop::opens().await);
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
            String::from_utf8(meh_testing::answer_of(&mut asks).await.stdout).unwrap()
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
        let interrupted = its.with_added_extension("coming");
        fs::create_dir_all(interrupted.join("node_modules")).unwrap();
        fs::create_dir_all(&its).unwrap();
        fs::write(its.join("program"), "").unwrap();
        let (one, two) = tokio::join!(ready(&commands, "1.2.0"), ready(&commands, "1.2.0"));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!((&one.program, &one.root), (&two.program, &its));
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
        let (all, (url, _)) = (meh_testing::Folder::new(), listens().await);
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
        assert!(
            root.join(named("slow", &slow.command, slow.from.as_ref().unwrap()))
                .exists()
        );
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
        let (all, commands) = (meh_testing::Folder::new(), Commands::default());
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
        let left = fs::read_dir(&one.root).unwrap();
        let left: BTreeSet<_> = left.map(|it| it.unwrap().file_name()).collect();
        assert!(
            !left
                .iter()
                .any(|it| it.to_string_lossy().starts_with(".acme"))
        );
    }

    #[tokio::test]
    async fn each_run_has_an_empty_folder_that_goes_with_it() {
        let (all, (url, _)) = (meh_testing::Folder::new(), listens().await);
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
        let (all, its_runs) = (meh_testing::Folder::new(), meh_testing::Folder::new());
        let commands = Commands::default();
        let roots = ["new", "old", "unused", "runs"].map(|name| all.join("acme.1").join(name));
        for root in &roots {
            fs::create_dir_all(root).unwrap();
            last_used::is_now(root).unwrap();
        }
        last_used::was_long_ago(&roots[2]);
        let runs = Runs::begins(
            roots[3].clone(),
            roots[3].join("acme"),
            &its_runs,
            &commands.running,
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
        let is_over = async || commands.running.lock().unwrap().is_empty();
        meh_testing::until(is_over, |over| *over).await;
        removes(&BTreeSet::new());
        assert_eq!(fs::read_dir(&all).unwrap().count(), 0);
    }
}
