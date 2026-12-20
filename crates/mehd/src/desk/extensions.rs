mod here;

pub use here::{Here, wanted_by};

use super::{
    Desk,
    janitor::{Owners, Part},
};
use crate::{
    connectors, log_error,
    mcp::{self, Start},
    process::Process,
    processes::{self, Environment},
    search_path,
    words::say,
    worker::WorkerError,
};
use meh_proto::{
    extension::{Package, Program, SERVERS, Works, in_root, is_name, is_own, name_of},
    hlc::Stamp,
    id::ThreadId,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub const FOR: &str = "MEH_FOR";
const CODE: &str = "code";
const DATA: &str = "data";
const CACHE: &str = "cache";
const CLEAN_UP: &str = "clean-up";
const IS_DONE_WITHIN: Duration = Duration::from_secs(60);
const MOST_SAID: u64 = 64 * 1024;
const GONE: &str = "extensions-gone";
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub struct Ready {
    pub root: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub node: PathBuf,
}

impl Ready {
    async fn unpack(&self, package: Package) -> Result<(), String> {
        let root = self.root.clone();
        let folders = [self.data.clone(), self.cache.clone()];
        let unpacking = meh_telemetry::blocking(move || {
            folders.iter().try_for_each(fs::create_dir_all)?;
            unpack(&package, &root)
        });
        unpacking.await.map_err(say)?.map_err(say)
    }

    async fn starts(&self, name: &str, more: Environment) -> Result<Start, String> {
        let servers = fs::read_to_string(self.root.join(SERVERS)).map_err(say)?;
        let program = Program::read(&servers)?;
        let mut environment = more;
        environment.extend(search_path::now().await);
        let mut start = Start {
            name: name.to_owned(),
            command: program.command,
            args: program.args,
            folder: self.data.clone(),
            environment,
            run: mcp::Run::default(),
        };
        self.fill(&mut start);
        Ok(start)
    }

    async fn check(&self, name: &str) -> Result<Works, String> {
        let why = [(FOR.to_owned(), "check".to_owned())];
        let start = self.starts(name, why.into()).await?;
        let mut child = Command::new(&start.command)
            .args(&start.args)
            .current_dir(&start.folder)
            .envs(&start.environment)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true)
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
        match ended.map_err(say)?.success() {
            true => Works::said(&String::from_utf8_lossy(&said)),
            false => Err("it stopped with an error".to_owned()),
        }
    }

    async fn clean_up(&self, name: &str, more: Environment) -> Result<(), String> {
        let mut more = more;
        more.insert("MEH_CLEAN_UP".to_owned(), "1".to_owned());
        let start = self.starts(name, more).await?;
        let running = mcp::Program::start(&start).map_err(|why| why.message)?;
        let is_done = timeout(IS_DONE_WITHIN, running.exits()).await.is_ok();
        running.end().await;
        match is_done {
            true => Ok(()),
            false => Err(format!("{name} took over a minute")),
        }
    }

    pub fn fill(&self, start: &mut Start) {
        let root = self.root.to_string_lossy();
        start.command = in_root(&start.command, &root);
        start
            .args
            .iter_mut()
            .for_each(|arg| *arg = in_root(arg, &root));
        let its: [(&str, &Path); 3] = [
            ("PLUGIN_ROOT", &self.root),
            ("PLUGIN_DATA", &self.data),
            ("MEH_CACHE", &self.cache),
        ];
        let its = its.map(|(name, value)| (name.to_owned(), value.display().to_string()));
        start.environment.extend(its);
        if let Some(bin) = self.node.parent().filter(|bin| bin.is_absolute()) {
            let path = start.environment.remove("PATH");
            let path = path.or_else(|| std::env::var("PATH").ok());
            let path = format!("{}:{}", bin.display(), path.unwrap_or_default());
            start.environment.insert("PATH".to_owned(), path);
        }
    }
}

impl Desk {
    pub async fn get_ready(&self, thread: ThreadId, id: &str, mark: &str) -> Result<Ready, String> {
        let state = self.state();
        let kept = self.0.here.in_use(&state).remove(id);
        let kept = kept.filter(|package| package.mark() == mark);
        let package = kept.or_else(|| self.0.trials.package(thread, mark));
        let package = package.ok_or("that extension was replaced")?;
        let node = self.0.catalog.node().await?;
        let (all, folder) = (self.home().extensions(), here::folder_of(&state, id));
        let root = all.join(CODE).join(name_of(id)).join(mark);
        let data = all.join(DATA).join(thread.to_string()).join(&folder);
        let cache = all.join(CACHE).join(folder);
        let ready = Ready {
            root,
            data,
            cache,
            node,
        };
        ready.unpack(package).await?;
        Ok(ready)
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

    pub(super) fn finds_what_extensions_leave(&self) -> impl FnOnce() -> Owners + use<> {
        let (state, home) = (self.state(), self.home().clone());
        let ids = state.extensions.keys();
        let ids: HashMap<_, _> = ids
            .map(|id| (here::folder_of(&state, id), id.clone()))
            .collect();
        move || left_in(&home.extensions().join(DATA), &home.0, &ids)
    }

    pub async fn tidy_extensions(&self) -> Result<(), WorkerError> {
        self.forget_trials_that_are_over()?;
        let Some(state) = self.heard_state() else {
            return Ok(());
        };
        let tried = self.0.trials.all_serving();
        let ids = tried.iter().filter_map(|serving| match &serving.source {
            connectors::Source::Extension { id, .. } => Some(&**id),
            _ => None,
        });
        let kept = state.extensions.keys().map(String::as_str);
        let kept: BTreeSet<_> = kept
            .chain(ids)
            .map(|id| here::folder_of(&state, id))
            .collect();
        let newest = state.extensions.iter();
        let newest = newest.filter_map(|(id, kept)| {
            let mark = kept.package()?.mark();
            Some((name_of(id).to_owned(), mark))
        });
        let code = self.extensions(&state).into_iter().chain(tried);
        let code = code.filter_map(|serving| match serving.source {
            connectors::Source::Extension { id, mark } => {
                Some((name_of(&id).to_owned(), mark.to_string()))
            }
            _ => None,
        });
        let code: BTreeSet<_> = code.chain(newest).collect();
        let texts = |threads: BTreeSet<ThreadId>| -> BTreeSet<_> {
            threads.iter().map(ToString::to_string).collect()
        };
        let threads = texts(self.worker().look_up(|reads| reads.open())?);
        let have_no_worktree = self
            .worker()
            .look_up(|reads| reads.open_without_a_folder())?;
        let have_no_worktree = texts(have_no_worktree);
        let all = self.home().extensions();
        let is_in_use = |thread: &str, name: &str| {
            threads.contains(thread) && !have_no_worktree.contains(thread) && kept.contains(name)
        };
        for (thread, name) in to_clean_up(&all.join(DATA), is_in_use)? {
            let cleaned = self.clean_up(&thread, &name).await;
            log_error("couldn't let an extension clean up", cleaned);
            let asked = all.join(DATA).join(&thread).join(&name).join(CLEAN_UP);
            if asked.exists() {
                fs::remove_file(asked)?;
            }
        }
        let tidying = meh_telemetry::blocking(move || {
            keep_only(&all.join(CODE), |name, mark| {
                code.contains(&(name.to_owned(), mark.to_owned()))
            })?;
            keep_only(&all.join(DATA), |thread, name| {
                threads.contains(thread) && kept.contains(name)
            })?;
            for (name, path) in within(&all.join(CACHE))? {
                if !kept.contains(&name) {
                    fs::remove_dir_all(path)?;
                }
            }
            io::Result::Ok(())
        });
        Ok(tidying.await??)
    }

    async fn clean_up(&self, thread: &str, folder: &str) -> Result<(), String> {
        let (all, name) = (self.home().extensions(), here::name_in(folder));
        let code = within(&all.join(CODE).join(name)).map_err(say)?;
        let mut code = code.into_iter().map(|(_, root)| root);
        let root = code.find(|root| root.join(SERVERS).is_file());
        let ready = Ready {
            root: root.ok_or("its files are gone")?,
            data: all.join(DATA).join(thread).join(folder),
            cache: all.join(CACHE).join(folder),
            node: self.0.catalog.node().await?,
        };
        let marked = processes::environment(thread.parse().map_err(say)?, None);
        ready.clean_up(name, marked).await
    }

    async fn run_check(&self, id: &str, mark: &str, package: &Package) -> Result<Works, String> {
        let (all, name) = (self.home().extensions(), name_of(id));
        let cache = all.join(CACHE).join(here::folder_of(&self.state(), id));
        let ready = Ready {
            root: all.join(CODE).join(name).join(mark),
            data: cache.clone(),
            cache,
            node: self.0.catalog.node().await?,
        };
        ready.unpack(package.clone()).await?;
        ready.check(name).await
    }
}

pub fn has_a_fine_name(id: &str) -> bool {
    is_own(id) && is_name(name_of(id))
}

fn unpack(package: &Package, root: &Path) -> io::Result<()> {
    let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if root.is_dir() {
        return Ok(());
    }
    let program = package.program().map_err(io::Error::other)?;
    let partial = root.with_extension("partial");
    let _ = fs::remove_dir_all(&partial);
    if let Some(servers) = package.files.get(SERVERS) {
        fs::create_dir_all(&partial)?;
        fs::write(partial.join(SERVERS), &**servers)?;
    }
    for file in program.iter().flat_map(|program| program.files()) {
        let to = partial.join(file);
        fs::create_dir_all(to.parent().unwrap_or(&partial))?;
        fs::write(to, &*package.files[file])?;
    }
    fs::create_dir_all(&partial)?;
    match fs::rename(&partial, root) {
        Err(_) if root.is_dir() => Ok(()),
        done => done,
    }
}

fn within(folder: &Path) -> io::Result<Vec<(String, PathBuf)>> {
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

fn to_clean_up(
    folder: &Path,
    stays: impl Fn(&str, &str) -> bool,
) -> io::Result<Vec<(String, String)>> {
    let mut all = vec![];
    for (thread, folder) in within(folder)? {
        for (name, data) in within(&folder)? {
            if !stays(&thread, &name) && data.join(CLEAN_UP).exists() {
                all.push((thread.clone(), name));
            }
        }
    }
    Ok(all)
}

fn left_in(data: &Path, home: &Path, ids: &HashMap<String, String>) -> Owners {
    let mut owners = Owners::new();
    let all = within(data).unwrap_or_default().into_iter();
    let all = all.filter_map(|(thread, folder)| Some((thread.parse().ok()?, folder)));
    for (thread, folder) in all {
        for (name, data) in within(&folder).unwrap_or_default() {
            let id = ids.get(&name).cloned();
            let id = id.unwrap_or_else(|| here::name_in(&name).to_owned());
            let made = fs::read_to_string(data.join(CLEAN_UP)).unwrap_or_default();
            let made = made.lines().map(|line| PathBuf::from(line.trim()));
            for path in made.filter(|path| path.is_absolute() && !home.starts_with(path)) {
                let its = (thread, Part::MadeBy(id.clone()));
                owners.entry(path).or_insert(its);
            }
            owners.insert(data, (thread, Part::KeptBy(id)));
        }
    }
    owners
}

fn keep_only(folder: &Path, stays: impl Fn(&str, &str) -> bool) -> io::Result<()> {
    let _only_one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    for (outer, folder) in within(folder)? {
        let (stay, go): (Vec<_>, Vec<_>) = within(&folder)?
            .into_iter()
            .partition(|(inner, _)| stays(&outer, inner));
        for (_, path) in go {
            fs::remove_dir_all(path)?;
        }
        if stay.is_empty() {
            fs::remove_dir(folder)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_files_it_names_are_written() {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/a/server.mjs"]});
        let servers = json!({"mcpServers": {"toy": server}}).to_string();
        let package = Package {
            files: [
                ("mcp.json".to_owned(), servers.into()),
                ("a/server.mjs".to_owned(), "1".into()),
                ("../../elsewhere".to_owned(), "2".into()),
            ]
            .into(),
            ..Package::new("{}", "")
        };
        let all = meh_testing::Folder::new();
        let root = all.join("toy/0f");
        unpack(&package, &root).unwrap();
        unpack(&package, &root).unwrap();
        assert_eq!(fs::read_to_string(root.join("a/server.mjs")).unwrap(), "1");
        assert!(root.join(SERVERS).is_file());
        assert!(!all.join("elsewhere").exists());
        assert_eq!(fs::read_dir(all.join("toy")).unwrap().count(), 1);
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
        let all = meh_testing::Folder::new();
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
    fn what_an_extension_says_it_made_counts_apart_from_what_it_keeps() {
        let all = meh_testing::Folder::new();
        let (thread, data) = (ThreadId::made_at(1), all.join("data"));
        let its = data.join(thread.to_string()).join("phone.7");
        fs::create_dir_all(&its).unwrap();
        let home = all.join("home");
        let lists = format!("/devices/one\n\nrelative\n/\n{}\n", all.display());
        fs::write(its.join(CLEAN_UP), lists).unwrap();
        let ids = HashMap::from([("phone.7".to_owned(), "from/phone".to_owned())]);
        let id = || "from/phone".to_owned();
        let left = left_in(&data, &home, &ids);
        let wanted = [
            (PathBuf::from("/devices/one"), (thread, Part::MadeBy(id()))),
            (its, (thread, Part::KeptBy(id()))),
        ];
        assert_eq!(left, wanted.into());
    }

    #[test]
    fn what_nobody_uses_any_more_goes() {
        let all = meh_testing::Folder::new();
        for path in ["toy/new", "toy/old", "gone/new"] {
            fs::create_dir_all(all.join(path)).unwrap();
        }
        let keep = || keep_only(&all, |name, mark| (name, mark) == ("toy", "new"));
        keep().unwrap();
        keep().unwrap();
        assert!(all.join("toy/new").is_dir() && !all.join("toy/old").exists());
        assert!(!all.join("gone").exists());
        fs::remove_dir_all(&all).unwrap();
        keep().unwrap();
    }
}
