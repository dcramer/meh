use super::{CACHE, DATA, ONE_AT_A_TIME, Ready, installed, within};
use crate::{
    local_device::{
        LocalDevice, commands,
        janitor::{Owners, Part, RetryBackoff},
    },
    log_error, processes,
    worker::WorkerError,
};
use meh_daemon_common::{formatting::error_string, mcp_servers, private};
use meh_link::shared::State;
use meh_proto::{extension::SERVERS, id::ThreadId};
use std::{
    collections::{BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::PoisonError,
    time::Instant,
};

const CLEAN_UP: &str = "clean-up";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Leftover {
    thread: String,
    folder: String,
}

struct Used {
    code: BTreeSet<(String, String)>,
    commands: BTreeSet<(String, String)>,
    folders: BTreeSet<String>,
    threads: BTreeSet<String>,
    without_a_worktree: BTreeSet<String>,
}

impl Used {
    fn stays(&self, thread: &str, folder: &str) -> bool {
        self.threads.contains(thread) && self.folders.contains(folder)
    }

    fn is_at_work(&self, thread: &str, folder: &str) -> bool {
        self.stays(thread, folder) && !self.without_a_worktree.contains(thread)
    }
}

impl LocalDevice {
    pub(in crate::local_device) fn finds_what_extensions_leave(
        &self,
    ) -> impl FnOnce() -> Owners + use<> {
        let (state, home) = (self.state(), self.home().clone());
        let ids = state.extensions.keys();
        let ids: HashMap<_, _> = ids
            .map(|id| (installed::folder_of(&state, id), id.clone()))
            .collect();
        move || left_in(&home.extensions().join(DATA), &home.0, &ids)
    }

    pub async fn tidy_extensions(
        &self,
        backoff: &mut RetryBackoff<Leftover>,
    ) -> Result<(), WorkerError> {
        self.tidy_trials().await?;
        let Some(state) = self.heard_state() else {
            return Ok(());
        };
        let used = self.used_by_extensions(&state)?;
        let waiting = self.let_extensions_clean_up(&state, &used, backoff).await?;
        let (all, code) = (self.home().extensions(), self.home().code_of_extensions());
        let local_device = self.clone();
        let tidying = meh_telemetry::blocking(move || {
            remove_unused((&all, &code), &used, &waiting)?;
            local_device.remove_unused_commands(&all.join(commands::FETCHED), &used.commands)
        });
        Ok(tidying.await??)
    }

    fn used_by_extensions(&self, state: &State) -> Result<Used, WorkerError> {
        let tried = self.0.trials.all_serving();
        let trial_folders = tried.iter().filter_map(|serving| match &serving.source {
            mcp_servers::ServerSource::Extension { id, .. } => {
                Some(format!("trial_{}", installed::folder_of(state, id)))
            }
            _ => None,
        });
        let kept_folders = state
            .extensions
            .keys()
            .map(|id| installed::folder_of(state, id));
        let folders = kept_folders.chain(trial_folders).collect();
        let newest = state.extensions.iter();
        let newest = newest.filter_map(|(id, kept)| {
            let mark = kept.package()?.mark();
            Some((installed::code_of(id), mark))
        });
        let code = self.extensions(state).into_iter().chain(tried);
        let code = code.filter_map(|serving| match serving.source {
            mcp_servers::ServerSource::Extension { id, mark } => {
                Some((installed::code_of(&id), mark.to_string()))
            }
            _ => None,
        });
        let texts = |threads: BTreeSet<ThreadId>| threads.iter().map(ToString::to_string).collect();
        let worker = self.worker();
        Ok(Used {
            code: code.chain(newest).collect(),
            commands: commands::all_wanted(state, self.own()),
            folders,
            threads: texts(worker.look_up(|reads| reads.open())?),
            without_a_worktree: texts(worker.look_up(|reads| reads.open_without_a_folder())?),
        })
    }

    async fn let_extensions_clean_up(
        &self,
        state: &State,
        used: &Used,
        backoff: &mut RetryBackoff<Leftover>,
    ) -> Result<BTreeSet<Leftover>, WorkerError> {
        let data = self.home().extensions().join(DATA);
        let mut waiting = BTreeSet::new();
        for left in to_clean_up(&data, |thread, folder| used.is_at_work(thread, folder))? {
            if left.folder.starts_with("trial_") {
                let _ = private::remove(&data.join(&left.thread).join(&left.folder).join(CLEAN_UP));
                continue;
            }
            if !backoff.is_backing_off(&left, Instant::now()) {
                let cleaned = self.clean_up(state, &left).await;
                match log_error("couldn't let an extension clean up", cleaned) {
                    Some(()) => backoff.clear(&left),
                    None => backoff.record_failure(left.clone(), Instant::now()),
                }
            }
            if backoff.is_within_retry_window(&left, Instant::now()) {
                waiting.insert(left);
            }
        }
        Ok(waiting)
    }

    async fn clean_up(&self, state: &State, left: &Leftover) -> Result<(), String> {
        let (home, folder) = (self.home(), &left.folder);
        let (all, name) = (home.extensions(), installed::name_in(folder));
        let root = active_code_root(state, &self.home().code_of_extensions(), folder)
            .or_else(|| {
                let code = within(&self.home().code_of_extensions().join(name)).ok()?;
                code.into_iter()
                    .map(|(_, root)| root)
                    .find(|root| root.join(SERVERS).is_file())
            })
            .ok_or("its files are gone")?;
        let ready = Ready {
            root,
            data: all.join(DATA).join(&left.thread).join(folder),
            cache: all.join(CACHE).join(folder),
            node: self.0.catalog.node().await?,
            programs: vec![],
            opens: None,
        };
        let made = made_by(&ready.data, &home.0);
        let marked = processes::environment(left.thread.parse().map_err(error_string)?, None);
        ready.clean_up(name, marked).await?;
        if made.iter().any(|path| path.exists()) {
            return Err(format!("{name} left something it made"));
        }
        private::remove(&ready.data.join(CLEAN_UP)).map_err(error_string)
    }
}

const FORBIDDEN_CLEANUP_ROOTS: [&str; 12] = [
    "/etc",
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/boot",
    "/proc",
    "/sys",
    "/System",
    "/Library",
    "/private/etc",
];

fn active_code_root(state: &State, code_dir: &Path, folder: &str) -> Option<PathBuf> {
    let (id, kept) = state
        .extensions
        .iter()
        .find(|(id, _)| installed::folder_of(state, id) == folder)?;
    let mark = kept.package()?.mark();
    let root = code_dir.join(installed::code_of(id)).join(mark);
    root.join(SERVERS).is_file().then_some(root)
}

fn is_safe_made_path(path: &Path, home: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    if path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return false;
    }
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let home_resolved = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    if home_resolved.starts_with(&resolved) || resolved.starts_with(&home_resolved) {
        return false;
    }
    if let Some(user_home) = super::resolved_home(meh_daemon_common::home::home_folder()) {
        if user_home.starts_with(&resolved) {
            return false;
        }
        if let Ok(rel) = resolved.strip_prefix(&user_home) {
            let first = rel
                .components()
                .next()
                .and_then(|part| part.as_os_str().to_str());
            if first.is_some_and(|name| name.starts_with('.') && name != ".local") {
                return false;
            }
        }
    }
    if resolved.starts_with("/dev")
        && !(resolved.starts_with("/dev/shm") && resolved != Path::new("/dev/shm"))
    {
        return false;
    }
    if FORBIDDEN_CLEANUP_ROOTS
        .iter()
        .any(|root| resolved.starts_with(Path::new(root)))
    {
        return false;
    }
    true
}

fn made_by(data: &Path, home: &Path) -> Vec<PathBuf> {
    let made = fs::read_to_string(data.join(CLEAN_UP)).unwrap_or_default();
    let made = made.lines().map(|line| PathBuf::from(line.trim()));
    made.filter(|path| is_safe_made_path(path, home)).collect()
}

fn to_clean_up(folder: &Path, stays: impl Fn(&str, &str) -> bool) -> io::Result<Vec<Leftover>> {
    let mut all = vec![];
    for (thread, its) in within(folder)? {
        for (folder, data) in within(&its)? {
            if !stays(&thread, &folder) && data.join(CLEAN_UP).exists() {
                let thread = thread.clone();
                all.push(Leftover { thread, folder });
            }
        }
    }
    Ok(all)
}

fn remove_unused(
    (all, code): (&Path, &Path),
    used: &Used,
    waiting: &BTreeSet<Leftover>,
) -> io::Result<()> {
    let waits = |folder: &str| waiting.iter().any(|left| left.folder == folder);
    let code_waits = |name: &str| {
        let mut folders = waiting.iter().map(|left| installed::name_in(&left.folder));
        folders.any(|its| its == name)
    };
    keep_only(code, |name, mark| {
        code_waits(name) || used.code.contains(&(name.to_owned(), mark.to_owned()))
    })?;
    keep_only(&all.join(DATA), |thread, folder| {
        let (thread, folder) = (thread.to_owned(), folder.to_owned());
        used.stays(&thread, &folder) || waiting.contains(&Leftover { thread, folder })
    })?;
    for (folder, path) in within(&all.join(CACHE))? {
        if !used.folders.contains(&folder) && !waits(&folder) {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

fn left_in(data: &Path, home: &Path, ids: &HashMap<String, String>) -> Owners {
    let mut owners = Owners::new();
    let all = within(data).unwrap_or_default().into_iter();
    let all = all.filter_map(|(thread, folder)| Some((thread.parse().ok()?, folder)));
    for (thread, folder) in all {
        for (name, data) in within(&folder).unwrap_or_default() {
            let id = ids.get(&name).cloned();
            let id = id.unwrap_or_else(|| installed::name_in(&name).to_owned());
            for path in made_by(&data, home) {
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

    #[test]
    fn what_an_extension_says_it_made_counts_apart_from_what_it_keeps() {
        let all = meh_testing::TestDir::new();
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
        let all = meh_testing::TestDir::new();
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
