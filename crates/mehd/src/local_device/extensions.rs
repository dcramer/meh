mod adapters;
mod cleanup;
mod group_access_fix;
pub(super) mod installed;

pub use cleanup::Leftover;
pub use installed::{InstalledExtensions, fits_here, folder_of};

use super::LocalDevice;
use crate::{
    habitat::{HabitatLocation, SandboxInstance},
    process::Process,
    processes::{self, Environment},
    program_lookup,
    search_path::{self, Answer, Variable},
    worker::WorkerError,
};
use meh_daemon_common::{
    formatting::error_string,
    group_access::{GroupAccess, check_path},
    mcp::{self, Start},
};
use meh_proto::{
    extension::{
        Checked, Ours, PROGRAMS, Package, RequiredProgram, SERVERS, Server, ToFetch, Works,
        in_root, lacking, name_of, ours_in,
    },
    hlc::Stamp,
    id::ThreadId,
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::{io::AsyncReadExt, time::timeout};

pub const FOR: &str = "MEH_FOR";
pub const WORKTREE_NAME: &str = "MEH_WORKTREE_NAME";
const DATA: &str = "data";
const CACHE: &str = "cache";
const IS_DONE_WITHIN: Duration = Duration::from_secs(60);
const MOST_SAID: u64 = 64 * 1024;
const GONE: &str = "extensions-gone";
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

enum NotChecked {
    Unsure(String),
    NotFetched(String),
    Failed(String),
}

impl From<String> for NotChecked {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

pub struct Ready {
    pub root: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub node: PathBuf,
    pub programs: Vec<RequiredProgram>,
    pub opens: Option<PathBuf>,
}

impl Ready {
    async fn makes_its_folders(&self) -> Result<(), String> {
        let folders = [self.data.clone(), self.cache.clone()];
        let making = move || folders.iter().try_for_each(fs::create_dir_all);
        meh_telemetry::blocking(making)
            .await
            .map_err(error_string)?
            .map_err(error_string)
    }

    fn starts(
        &self,
        name: &str,
        path: Option<Variable>,
        more: Environment,
    ) -> Result<Start, String> {
        let servers = fs::read_to_string(self.root.join(SERVERS)).map_err(error_string)?;
        let program = Server::read(&servers)?.program();
        let program = program.ok_or("it has no program")?;
        let mut environment = more;
        environment.extend(path);
        let mut start = Start {
            name: name.to_owned(),
            command: program.command,
            args: program.args,
            folder: self.data.clone(),
            environment,
            opens: None,
            run: mcp::Run::default(),
        };
        self.fill(&mut start);
        Ok(start)
    }

    async fn check(&self, name: &str, ours: &Ours) -> Result<Checked, NotChecked> {
        let answer = search_path::answers_now().await;
        let path = answer.as_ref().map(Answer::variable);
        let checked = self.look(name, ours, path).await?;
        let doubt = answer.as_ref().and_then(Answer::doubt);
        match (&checked.works, doubt) {
            (Works::Missing { .. }, Some(why)) => Err(NotChecked::Unsure(why.to_owned())),
            _ => Ok(checked),
        }
    }

    async fn look(
        &self,
        name: &str,
        ours: &Ours,
        path: Option<Variable>,
    ) -> Result<Checked, String> {
        let folders = folders_in(path.as_ref().map(|(_, path)| path));
        let found = program_lookup::find_programs(&ours.server.requires, &folders);
        let unmet =
            program_lookup::unmet_requirements(&ours.server.requires, &found, &folders).await;
        if !unmet.is_empty() {
            return Ok(Checked {
                works: lacking(&unmet),
                reads: vec![],
            });
        }
        let mut checked = match ours.server.check {
            true => self.run_with(name, path).await?,
            false => Checked {
                works: Works::READY,
                reads: vec![],
            },
        };
        checked
            .reads
            .extend(program_lookup::sandbox_read_paths(&found));
        Ok(checked)
    }

    async fn run_with(&self, name: &str, path: Option<Variable>) -> Result<Checked, String> {
        let why = [(FOR.to_owned(), "check".to_owned())];
        let start = self.starts(name, path, why.into())?;
        let mut child = start
            .command()
            .await
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("{} couldn't start: {error}", start.command))?;
        processes::started(child.id(), &start.environment);
        let printed = child.stdout.take().ok_or("it has no pipes")?;
        let mut said = vec![];
        let asked = timeout(IS_DONE_WITHIN, async {
            let mut printed = printed.take(MOST_SAID);
            let (read, ended) = tokio::join!(printed.read_to_end(&mut said), child.wait());
            read.and(ended)
        });
        let ended = asked.await;
        Process::new(child).end().await;
        let ended = ended.map_err(|_| "it took over a minute".to_owned())?;
        match ended.map_err(error_string)?.success() {
            true => Checked::said(&String::from_utf8_lossy(&said)),
            false => Err("it stopped with an error".to_owned()),
        }
    }

    async fn clean_up(&self, name: &str, mut more: Environment) -> Result<(), String> {
        more.insert("MEH_CLEAN_UP".to_owned(), "1".to_owned());
        let start = self.starts(name, search_path::now().await, more)?;
        let running = mcp::Program::start(&start)
            .await
            .map_err(|why| why.message)?;
        let is_done = timeout(IS_DONE_WITHIN, running.exits()).await.is_ok();
        running.end().await;
        match is_done {
            true => Ok(()),
            false => Err(format!("{name} took over a minute")),
        }
    }

    pub fn fill(&self, start: &mut Start) {
        start.opens.clone_from(&self.opens);
        let root = self.root.to_string_lossy();
        start.command = in_root(&start.command, &root);
        start
            .args
            .iter_mut()
            .for_each(|arg| *arg = in_root(arg, &root));
        let fetched_by_npx = self.cache.join("npm");
        let its: [(&str, &Path); 4] = [
            ("PLUGIN_ROOT", &self.root),
            ("PLUGIN_DATA", &self.data),
            ("MEH_CACHE", &self.cache),
            ("npm_config_cache", &fetched_by_npx),
        ];
        let its = its.map(|(name, value)| (name.to_owned(), value.display().to_string()));
        start.environment.extend(its);
        let path = folders_in(start.environment.get("PATH"));
        if !self.programs.is_empty() {
            let found = json!(program_lookup::find_programs(&self.programs, &path)).to_string();
            start.environment.insert(PROGRAMS.to_owned(), found);
        }
        if let Some(bin) = self.node.parent().filter(|bin| bin.is_absolute()) {
            let path = format!("{}:{path}", bin.display());
            start.environment.insert("PATH".to_owned(), path);
        }
    }
}

fn folders_in(path: Option<&String>) -> String {
    let own = || std::env::var("PATH").unwrap_or_default();
    path.cloned().unwrap_or_else(own)
}

impl LocalDevice {
    pub(crate) fn trial_package(&self, thread: ThreadId, mark: &str) -> Option<Package> {
        self.0.trials.package(thread, mark)
    }

    fn root_of(&self, id: &str, mark: &str) -> PathBuf {
        let code = self.home().code_of_extensions();
        code.join(installed::code_of(id)).join(mark)
    }
    pub async fn get_ready(&self, thread: ThreadId, id: &str, mark: &str) -> Result<Ready, String> {
        let state = self.state();
        let kept = self.0.installed_extensions.in_use(&state).remove(id);
        let kept = kept.filter(|package| package.mark() == mark);
        let opens = kept
            .as_ref()
            .and_then(|_| self.0.installed_extensions.opens(&state, id));
        let is_trial = kept.is_none();
        let package = kept.or_else(|| self.0.trials.package(thread, mark));
        let package = package.ok_or("that extension was replaced")?;
        let node = self.0.catalog.node().await?;
        let base_folder = installed::folder_of(&state, id);
        let folder = match is_trial {
            true => format!("trial_{base_folder}"),
            false => base_folder,
        };
        let all = self.home().extensions();
        let root = self.root_of(id, mark);
        let (data, cache, opens) = match self.worker().local(thread).map_err(error_string)?.lives_in
        {
            HabitatLocation::Sandbox(SandboxInstance { layout, .. })
                if !package.runs_on_the_device() =>
            {
                (
                    layout.extension_data_dir(&folder),
                    layout.extension_cache_dir(&folder),
                    None,
                )
            }
            HabitatLocation::Host
            | HabitatLocation::Folder
            | HabitatLocation::Space
            | HabitatLocation::Sandbox(_) => {
                let data = all.join(DATA).join(thread.to_string()).join(&folder);
                (data, all.join(CACHE).join(folder), opens)
            }
        };
        let programs = ours_in(&package.manifest)?.server.requires;
        let ready = Ready {
            root,
            data,
            cache,
            node,
            programs,
            opens,
        };
        ready.makes_its_folders().await?;
        self.unpack_extension(package, &ready.root).await?;
        Ok(ready)
    }

    pub(super) async fn download_extension_mark(&self, mark: &str) -> Result<Package, String> {
        let gateway_client = self
            .gateway_client()
            .ok_or("this device isn't connected to the gateway")?;
        let sent = gateway_client.download_extension(mark).await?;
        let whole: Package = serde_json::from_slice(&sent).map_err(error_string)?;
        match whole.to_fetch.is_none() && whole.mark() == *mark {
            true => Ok(whole),
            false => Err("the gateway sent other files than it said".to_owned()),
        }
    }

    pub(super) async fn whole_extension(&self, package: Package) -> Result<Package, String> {
        let Some(ToFetch { mark, .. }) = &package.to_fetch else {
            return Ok(package);
        };
        self.download_extension_mark(mark).await
    }

    async fn unpack_extension(&self, package: Package, root: &Path) -> Result<(), String> {
        if root.is_dir() {
            return Ok(());
        }
        let (whole, root) = (self.whole_extension(package).await?, root.to_owned());
        let unpacking = meh_telemetry::blocking(move || unpack(&whole, &root));
        unpacking.await.map_err(error_string)?.map_err(error_string)
    }

    pub(super) async fn forget_notes_of_removed(&self) -> Result<(), WorkerError> {
        let _only_one = self.0.forgetting.lock().await;
        let gone = self.state().extensions_gone;
        let known: BTreeMap<String, Stamp> = self.worker().setting(GONE)?;
        if gone == known {
            return Ok(());
        }
        let is_news = |by: &str| gone.get(by).is_some_and(|at| known.get(by) != Some(at));
        self.worker().forget_notes(is_news).await?;
        self.worker().set_setting(GONE, &gone)
    }

    async fn run_check(
        &self,
        wanted: &installed::Wanted,
        package: &Package,
        ours: Ours,
    ) -> Result<(Checked, Option<PathBuf>), NotChecked> {
        let (id, mark) = (&*wanted.id, &*wanted.mark);
        let (all, name) = (self.home().extensions(), name_of(id));
        let cache = all
            .join(CACHE)
            .join(installed::folder_of(&self.state(), id));
        let opens = self.0.installed_extensions.opens(&self.state(), id);
        let mut ready = Ready {
            root: self.root_of(id, mark),
            data: cache.clone(),
            cache,
            node: self.0.catalog.node().await?,
            programs: ours.server.requires.clone(),
            opens: opens.clone(),
        };
        ready.makes_its_folders().await?;
        let unpacked = self.unpack_extension(package.clone(), &ready.root).await;
        unpacked.map_err(|why| match package.to_fetch {
            Some(_) => NotChecked::NotFetched(why),
            None => NotChecked::Failed(why),
        })?;
        let mut checked = ready.check(name, &ours).await?;
        let state = self.state();
        let user_home = resolved_home(meh_daemon_common::home::home_folder());
        let meh_home = resolved_home(self.home().0.clone());
        let filter_reads = |reads: &mut Vec<PathBuf>| {
            reads.retain(|path| {
                is_allowed_extension_read_path(
                    path,
                    user_home.as_deref(),
                    meh_home.as_deref(),
                    false,
                )
            });
        };
        filter_reads(&mut checked.reads);
        sanitize_works_locked(&state, id, &mut checked.works);
        let locked = checked
            .works
            .locked()
            .filter(|path| may_open_locked(&state, id, path));
        let is_news = |path: &&Path| opens.as_deref() != Some(*path);
        if let Some(path) = locked.filter(is_news).map(Path::to_owned)
            && matches!(check_path(&path), GroupAccess::InGroup(_))
        {
            ready.opens = Some(path);
            if let Ok(mut again) = ready.check(name, &ours).await
                && again.works.locked() != ready.opens.as_deref()
            {
                filter_reads(&mut again.reads);
                sanitize_works_locked(&state, id, &mut again.works);
                return Ok((again, ready.opens));
            }
        }
        let opens = opens
            .filter(|path| may_open_locked(&state, id, path))
            .filter(|path| checked.works.locked() != Some(path));
        Ok((checked, opens))
    }
}

pub(crate) fn resolved_home(path: PathBuf) -> Option<PathBuf> {
    path.canonicalize()
        .ok()
        .or_else(|| path.is_absolute().then_some(path))
}

pub(super) fn may_open_locked(state: &meh_link::shared::State, id: &str, path: &Path) -> bool {
    let is_from_meh = state
        .extensions
        .get(id)
        .is_some_and(|kept| kept.origin() == meh_proto::extension::Origin::Meh);
    if !is_from_meh {
        return false;
    }
    if !path.starts_with("/dev/") {
        return false;
    }
    path.components().all(|part| {
        matches!(
            part,
            std::path::Component::RootDir | std::path::Component::Normal(_)
        )
    })
}

pub(super) fn sanitize_works_locked(state: &meh_link::shared::State, id: &str, works: &mut Works) {
    if let Some(path) = works.locked()
        && !may_open_locked(state, id, path)
    {
        match works {
            Works::Ready { but: Some(lack) } => {
                lack.fix.locked = None;
            }
            Works::Missing { fix, .. } => {
                fix.locked = None;
            }
            Works::Ready { but: None } | Works::Unknown => {}
        }
    }
}

pub(crate) fn is_allowed_extension_read_path(
    path: &Path,
    user_home: Option<&Path>,
    meh_home: Option<&Path>,
    require_existing: bool,
) -> bool {
    const FORBIDDEN: [&str; 6] = ["/etc", "/private/etc", "/proc", "/sys", "/boot", "/run"];
    let (Some(home), Some(meh)) = (user_home, meh_home) else {
        return false;
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return false;
    }
    let resolved = match path.canonicalize() {
        Ok(canonical) => canonical,
        Err(_) if require_existing => return false,
        Err(_) => path.to_path_buf(),
    };
    if meh.starts_with(&resolved) || resolved.starts_with(meh) {
        return false;
    }
    if home.starts_with(&resolved) {
        return false;
    }
    if let Ok(rel) = resolved.strip_prefix(home) {
        let first = rel
            .components()
            .next()
            .and_then(|part| part.as_os_str().to_str());
        if first.is_some_and(|name| name.starts_with('.') && name != ".local") {
            return false;
        }
    }
    let is_dev = resolved.starts_with("/dev")
        && !(resolved.starts_with("/dev/shm") && resolved != Path::new("/dev/shm"));
    !is_dev
        && !FORBIDDEN
            .iter()
            .any(|root| resolved.starts_with(Path::new(root)))
}

fn unpack(package: &Package, root: &Path) -> io::Result<()> {
    let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if root.is_dir() {
        return Ok(());
    }
    let all = package.unpacked().map_err(io::Error::other)?;
    let partial = root.with_extension("partial");
    let _ = fs::remove_dir_all(&partial);
    for file in all {
        let to = partial.join(file);
        fs::create_dir_all(to.parent().unwrap_or(&partial))?;
        fs::write(to, &*package.files[file])?;
    }
    fs::create_dir_all(&partial)?;
    fs::rename(&partial, root)
}

pub(super) fn within(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        entries => entries?
            .map(|entry| {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                Ok((name, entry.path()))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_files_are_written_unless_one_is_outside_its_folder() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/a/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let package = Package {
            files: [
                ("mcp.json".to_owned(), servers.into()),
                ("a/server.mjs".to_owned(), "1".into()),
                ("a/lib.mjs".to_owned(), "2".into()),
            ]
            .into(),
            ..Package::new("{}", "")
        };
        let all = meh_testing::TestDir::new();
        let root = all.join("toy/0f");
        unpack(&package, &root).unwrap();
        unpack(&package, &root).unwrap();
        assert_eq!(fs::read_to_string(root.join("a/server.mjs")).unwrap(), "1");
        assert_eq!(fs::read_to_string(root.join("a/lib.mjs")).unwrap(), "2");
        assert!(root.join(SERVERS).is_file());

        let mut outside = package;
        outside
            .files
            .insert("../../elsewhere".to_owned(), "3".into());
        unpack(&outside, &all.join("toy/1f")).unwrap_err();
        assert!(!all.join("elsewhere").exists());
        assert_eq!(fs::read_dir(all.join("toy")).unwrap().count(), 1);
    }

    #[test]
    fn what_npx_fetches_for_it_goes_when_it_goes() {
        let server = json!({"command": "npx", "args": ["-y", "toy@1.2.3"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let all = meh_testing::TestDir::new();
        let [root, data, cache, node] =
            ["root", "data", "cache", "node/bin/node"].map(|name| all.join(name));
        fs::create_dir(&root).unwrap();
        fs::write(root.join(SERVERS), servers).unwrap();
        let ready = Ready {
            root,
            data,
            cache,
            node,
            programs: vec![],
            opens: None,
        };
        let start = ready.starts("toy", None, Environment::new()).unwrap();
        let its = Path::new(&start.environment["npm_config_cache"]);
        assert!(its.starts_with(&ready.cache), "{its:?}");
    }

    #[test]
    fn several_threads_can_start_it_at_once() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let package = Package {
            files: [
                ("mcp.json".to_owned(), servers.into()),
                ("server.mjs".to_owned(), "1".repeat(1 << 16).into()),
            ]
            .into(),
            ..Package::new("{}", "")
        };
        let all = meh_testing::TestDir::new();
        for mark in 0..50 {
            let root = all.join(format!("toy/{mark}"));
            let together = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let start = || {
                    together.wait();
                    unpack(&package, &root)
                };
                let starts = [(); 8].map(|()| scope.spawn(start));
                for start in starts {
                    start.join().unwrap().unwrap();
                }
            });
            let its = fs::read_to_string(root.join("server.mjs")).unwrap();
            assert_eq!(its.len(), 1 << 16);
        }
    }

    #[test]
    fn may_open_locked_allows_bundled_dev_paths_and_rejects_third_party_or_non_dev() {
        let mut state = meh_link::shared::State::default();
        let bundled_pkg = Package {
            release: Some("0.5.0".to_owned()),
            ..Package::new(
                r#"{"name":"android-emulator","description":"A","extensions":{"tools.meh":{"api":21,"name":"Android"}}}"#,
                "",
            )
        };
        let third_party_pkg = Package::new(
            r#"{"name":"third","description":"T","extensions":{"tools.meh":{"api":21,"name":"Third"}}}"#,
            "",
        );
        state.extensions.insert(
            "own:android-emulator".to_owned(),
            meh_proto::extension::InstalledExtension::without_files(&bundled_pkg),
        );
        state.extensions.insert(
            "own:third".to_owned(),
            meh_proto::extension::InstalledExtension::without_files(&third_party_pkg),
        );
        assert!(may_open_locked(
            &state,
            "own:android-emulator",
            Path::new("/dev/kvm")
        ));
        assert!(!may_open_locked(
            &state,
            "own:android-emulator",
            Path::new("/var/run/docker.sock")
        ));
        assert!(!may_open_locked(
            &state,
            "own:android-emulator",
            Path::new("/dev/../etc/shadow")
        ));
        assert!(!may_open_locked(&state, "own:third", Path::new("/dev/kvm")));
        let mut works = Works::Missing {
            what: "docker".to_owned(),
            fix: meh_proto::extension::Fix {
                setup: None,
                command: None,
                locked: Some(PathBuf::from("/var/run/docker.sock")),
            },
        };
        sanitize_works_locked(&state, "own:third", &mut works);
        assert_eq!(works.locked(), None);
    }
}
