use super::GitHub;
use crate::{gateway::shared::error::Error, timed_command::answer_within};
use meh_daemon_common::{
    git_command::{self, GitError, fed, is_full_id, limited, run_within},
    git_credentials::{Credential, CredentialSource},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, FileTimes},
    io::{self, BufRead as _, BufReader, Read as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tokio::sync::{Mutex as Lock, OwnedMutexGuard};

const FETCHED_WITHIN: Duration = Duration::from_secs(10 * 60);
const READ_WITHIN: Duration = Duration::from_secs(60);
const MEASURED_EVERY: Duration = Duration::from_millis(500);
const LARGEST: u64 = 200 * 1024 * 1024;
const LARGEST_OF_ALL: u64 = 1024 * 1024 * 1024;
const MOST_PACKS: usize = 50;
const MOST_FILES: usize = 500_000;
const LARGEST_LISTING: u64 = 100 * 1024 * 1024;
const FETCHED_AT_ONCE: usize = 4_000;
const KEPT_UNUSED: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const LEFT_BEHIND_AFTER: Duration = Duration::from_secs(60 * 60);
const UNFINISHED: &str = "unfinished-";
const HEAD: &str = "HEAD";
const NEWEST: &str = "refs/meh/newest";
const WITHOUT_CONTENTS: &str = "--filter=blob:none";
const COMMITS_ONLY: &str = "--filter=tree:0";

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CloneError {
    #[error("it's too big a repository")]
    TooBig,
    #[error("it has too many files")]
    TooManyFiles,
    #[error("its repository doesn't have that version any more")]
    NoSuchCommit,
    #[error("{0}")]
    ForNow(Error),
}

type Result<T> = std::result::Result<T, CloneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Program,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: String,
    pub kind: EntryKind,
    pub object: String,
}

pub type Contents = BTreeMap<String, Vec<u8>>;

type Locks = Mutex<BTreeMap<u64, Arc<Lock<()>>>>;

pub struct Clones {
    folder: PathBuf,
    locks: Locks,
}

pub struct RepositoryClone {
    folder: PathBuf,
    remote: Remote,
    locked: Arc<OwnedMutexGuard<()>>,
    removed: Option<Arc<RemovedOnDrop>>,
}

pub(super) struct RemovedOnDrop {
    pub folder: PathBuf,
    pub _its_turn: Option<OwnedMutexGuard<()>>,
}

impl Drop for RemovedOnDrop {
    fn drop(&mut self) {
        if let Err(error) = remove(&self.folder) {
            tracing::warn!("exception.message" = %error, "couldn't remove a repository's files");
        }
    }
}

#[derive(Clone)]
pub(super) struct Remote {
    url: String,
    site: String,
    credential: Option<Credential>,
}

fn git() -> Command {
    git_command::without_settings(git_command::command())
}

fn unsaved(error: io::Error) -> CloneError {
    let why = format!("the gateway couldn't save a repository: {error}");
    CloneError::ForNow(Error::Refused(why))
}

fn unreachable() -> CloneError {
    CloneError::ForNow(Error::Unreachable("GitHub"))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T> {
    let done = meh_telemetry::blocking(work).await;
    done.map_err(|error| unsaved(error.into()))?
        .map_err(unsaved)
}

impl Remote {
    pub(super) fn of(github: &GitHub, name: &str, credential: Option<Credential>) -> Self {
        let site = github.site().to_owned();
        Self {
            url: format!("{site}/{name}.git"),
            site,
            credential,
        }
    }

    fn settings(&self) -> Vec<(String, String)> {
        let scheme = self.site.split(':').next().unwrap_or("https");
        let mut all: Vec<(String, String)> = [
            ("remote.origin.url", &*self.url),
            ("remote.origin.promisor", "true"),
            ("remote.origin.partialclonefilter", "blob:none"),
            ("protocol.allow", "never"),
            ("http.followRedirects", "false"),
            ("http.lowSpeedLimit", "1"),
            ("http.lowSpeedTime", "60"),
            ("gc.auto", "0"),
            ("maintenance.auto", "false"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into();
        all.push((format!("protocol.{scheme}.allow"), "always".to_owned()));
        if let Some(credential) = &self.credential {
            all.push((
                format!("http.{}/.extraHeader", self.site),
                format!("Authorization: {}", credential.authorization()),
            ));
        }
        all
    }

    pub(super) fn command(&self, folder: &Path) -> Command {
        let mut git = limited(git());
        let settings = self.settings();
        git.env("GIT_CONFIG_COUNT", settings.len().to_string());
        for (at, (name, value)) in settings.into_iter().enumerate() {
            git.env(format!("GIT_CONFIG_KEY_{at}"), name);
            git.env(format!("GIT_CONFIG_VALUE_{at}"), value);
        }
        git.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("LC_ALL", "C");
        git.arg("-C").arg(folder);
        git
    }
}

fn packs(folder: &Path) -> (usize, u64) {
    let files = fs::read_dir(folder.join("objects/pack"));
    let files = files.into_iter().flatten().flatten();
    files.fold((0, 0), |(count, size), file| {
        let is_pack = file.path().extension().is_some_and(|its| its == "pack");
        let its = file.metadata().map_or(0, |its| its.len());
        (count + usize::from(is_pack), size + its)
    })
}

async fn grows_too_big(folder: &Path) {
    loop {
        tokio::time::sleep(MEASURED_EVERY).await;
        let at = folder.to_owned();
        let measured = meh_telemetry::blocking(move || packs(&at)).await;
        if measured.is_ok_and(|(_, size)| size > LARGEST) {
            return;
        }
    }
}

fn why_it_failed(said: &str) -> CloneError {
    match said.contains("not our ref") || said.contains("couldn't find remote ref") {
        true => CloneError::NoSuchCommit,
        false => unreachable(),
    }
}

fn entry(line: &str) -> Option<TreeEntry> {
    let (about, path) = line.split_once('\t')?;
    let mut about = about.split(' ');
    let kind = match about.next()? {
        "100755" => EntryKind::Program,
        "120000" => EntryKind::Link,
        mode if mode.starts_with("100") => EntryKind::File,
        _ => return None,
    };
    Some(TreeEntry {
        path: path.to_owned(),
        kind,
        object: about.nth(1)?.to_owned(),
    })
}

fn entries(folder: &Path, commit: &str) -> git_command::Result<Option<Vec<TreeEntry>>> {
    let mut git = git();
    git.arg("-C").arg(folder);
    git.args(["ls-tree", "-r", "-z", "--full-tree", commit]);
    let mut lists = git.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let listed = lists.stdout.take();
    let listed = listed.ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
    let mut listed = BufReader::new(listed.take(LARGEST_LISTING));
    let mut entries = vec![];
    let mut line = vec![];
    while listed.read_until(0, &mut line)? > 0 {
        let is_whole = line.pop() == Some(0);
        if !is_whole || entries.len() == MOST_FILES {
            let _ = lists.kill();
            lists.wait()?;
            return Ok(None);
        }
        entries.extend(str::from_utf8(&line).ok().and_then(entry));
        line.clear();
    }
    drop(listed);
    match lists.wait()?.success() {
        true => Ok(Some(entries)),
        false => Err(GitError::Git("couldn't list its files".to_owned())),
    }
}

fn sizes(folder: &Path, objects: &BTreeSet<String>) -> git_command::Result<BTreeMap<String, u64>> {
    let ask = ["cat-file", "--batch-check"];
    let said = fed(READ_WITHIN, git(), folder, &asked(objects), ask)?;
    let said = String::from_utf8_lossy(&said);
    let sizes = said.lines().filter_map(|line| {
        let (object, rest) = line.split_once(' ')?;
        let size = rest.strip_prefix("blob ")?.parse().ok()?;
        Some((object.to_owned(), size))
    });
    Ok(sizes.collect())
}

fn asked(objects: &BTreeSet<String>) -> Vec<u8> {
    let lines = objects.iter().map(|object| format!("{object}\n"));
    lines.collect::<String>().into_bytes()
}

fn read(folder: &Path, objects: &BTreeSet<String>) -> git_command::Result<Contents> {
    let ask = ["cat-file", "--batch"];
    let said = fed(READ_WITHIN, git(), folder, &asked(objects), ask)?;
    let mut rest = &said[..];
    let mut contents = Contents::new();
    while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        let size = head.rsplit(' ').next().and_then(|size| size.parse().ok());
        let content = size.and_then(|size: usize| rest.get(end + 1..end + 1 + size));
        let content = content.ok_or_else(|| GitError::Git(format!("unexpected: {head}")))?;
        let object = head.split(' ').next().unwrap_or_default();
        contents.insert(object.to_owned(), content.to_vec());
        rest = rest.get(end + 2 + content.len()..).unwrap_or_default();
    }
    Ok(contents)
}

fn discard(folder: &Path) -> io::Result<()> {
    let gone = unfinished_beside(folder);
    match fs::rename(folder, &gone) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(()) => remove(&gone),
    }
}

pub(super) fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn unfinished_beside(folder: &Path) -> PathBuf {
    let name = format!("{UNFINISHED}{:x}", rand::random::<u64>());
    folder.with_file_name(name)
}

fn id_of(folder: &Path) -> Option<u64> {
    folder.file_name()?.to_str()?.parse().ok()
}

fn has_room(folder: &Path) -> bool {
    let (count, size) = packs(folder);
    count < MOST_PACKS && size <= LARGEST
}

fn prepare(folder: &Path) -> io::Result<()> {
    if folder.exists() {
        return Ok(());
    }
    let unfinished = unfinished_beside(folder);
    fs::create_dir_all(&unfinished)?;
    let init = ["init", "--quiet", "--bare", "--template="];
    run_within(READ_WITHIN, git(), &unfinished, init).map_err(|error| match error {
        GitError::Spawn(error) if error.kind() == io::ErrorKind::NotFound => {
            io::Error::other("git isn't installed on its computer")
        }
        error => io::Error::other(error),
    })?;
    fs::rename(unfinished, folder)
}

impl RepositoryClone {
    pub(super) fn removed_with(self, folder: Arc<RemovedOnDrop>) -> Self {
        Self {
            removed: Some(folder),
            ..self
        }
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Path) -> io::Result<T> + Send + 'static,
    ) -> Result<T> {
        let (folder, locked) = (self.folder.clone(), self.locked.clone());
        let removed = self.removed.clone();
        let work = move || {
            let done = work(&folder);
            drop((locked, removed));
            done
        };
        blocking(work).await
    }

    async fn fetch(&self, filter: &str, options: &[&str], wanted: &[String]) -> Result<()> {
        if wanted.is_empty() {
            return Ok(());
        }
        let span = meh_telemetry::process("git", "fetch");
        let mut git = self.remote.command(&self.folder);
        git.args(["-c", "fetch.unpackLimit=1"])
            .args(options)
            .args([filter, "--no-tags", "--no-write-fetch-head"])
            .args(["--recurse-submodules=no", "--quiet", "origin"])
            .args(wanted);
        let fetched = tokio::select! {
            said = answer_within(FETCHED_WITHIN, git) => match said {
                None => Err(unreachable()),
                Some(Err(error)) => Err(unsaved(error)),
                Some(Ok(output)) => {
                    meh_telemetry::exited(&span, output.status.code());
                    match output.status.success() {
                        true => Ok(()),
                        false => Err(why_it_failed(&String::from_utf8_lossy(&output.stderr))),
                    }
                }
            },
            () = grows_too_big(&self.folder) => Err(CloneError::TooBig),
        };
        if fetched
            .as_ref()
            .is_err_and(|why| *why != CloneError::NoSuchCommit)
        {
            self.start_over().await?;
        }
        fetched
    }

    async fn start_over(&self) -> Result<()> {
        self.blocking(discard).await
    }

    async fn reads<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Path) -> git_command::Result<T> + Send + 'static,
    ) -> Result<T> {
        match self.blocking(move |folder| Ok(work(folder))).await? {
            Ok(read) => Ok(read),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't read a cloned repository");
                self.start_over().await?;
                Err(unreachable())
            }
        }
    }

    async fn descends(&self, older: &str, newer: &str) -> Result<bool> {
        self.blocking(prepare).await?;
        for (options, commit) in [(&["fetch", "--depth=1"][..], older), (&["fetch"], newer)] {
            let wanted = [commit.to_owned()];
            match self.fetch(COMMITS_ONLY, options, &wanted).await {
                Err(CloneError::NoSuchCommit) if commit == older => return Ok(false),
                fetched => fetched?,
            }
        }
        let commits = [older.to_owned(), newer.to_owned()];
        self.reads(move |folder| {
            let span = [
                &["merge-base", "--is-ancestor"][..],
                &[&commits[0], &commits[1]],
            ];
            match run_within(READ_WITHIN, git(), folder, span.concat()) {
                Ok(_) => Ok(true),
                Err(GitError::Git(why)) if why.is_empty() => Ok(false),
                Err(why) => Err(why),
            }
        })
        .await
    }

    pub async fn tree(&self, commit: &str) -> Result<Vec<TreeEntry>> {
        if !is_full_id(commit) {
            return Err(CloneError::NoSuchCommit);
        }
        let asked = commit.to_owned();
        let has_it = self.blocking(move |folder| {
            if folder.exists() {
                let ask = ["cat-file", "-e", &format!("{asked}^{{tree}}")];
                if run_within(READ_WITHIN, git(), folder, ask).is_ok() {
                    return Ok(true);
                }
                if !has_room(folder) {
                    discard(folder)?;
                }
            }
            prepare(folder).map(|()| false)
        });
        if !has_it.await? {
            let newest = format!("+{commit}:{NEWEST}");
            let options = ["fetch", "--depth=1"];
            self.fetch(WITHOUT_CONTENTS, &options, &[newest]).await?;
        }
        let commit = commit.to_owned();
        let listed = self.reads(move |folder| entries(folder, &commit)).await?;
        listed.ok_or(CloneError::TooManyFiles)
    }

    pub async fn contents(&self, objects: BTreeSet<String>, most: u64) -> Result<Contents> {
        if objects.is_empty() {
            return Ok(Contents::new());
        }
        let objects = Arc::new(objects);
        let asked = objects.clone();
        let known = self.reads(move |folder| sizes(folder, &asked)).await?;
        let missing = objects.iter().filter(|its| !known.contains_key(*its));
        let missing: Vec<_> = missing.cloned().collect();
        for some in missing.chunks(FETCHED_AT_ONCE) {
            let without_history = ["-c", "fetch.negotiationAlgorithm=noop", "fetch"];
            self.fetch(WITHOUT_CONTENTS, &without_history, some).await?;
        }
        let asked = objects.clone();
        let known = self.reads(move |folder| sizes(folder, &asked)).await?;
        if known.values().sum::<u64>() > most {
            return Err(CloneError::TooBig);
        }
        let contents = self.reads(move |folder| read(folder, &objects));
        contents.await
    }
}

fn is_left_behind(unfinished: &Path, now: SystemTime) -> bool {
    let made = fs::metadata(unfinished).and_then(|its| its.modified());
    let age = made.ok().and_then(|made| now.duration_since(made).ok());
    age.is_some_and(|age| age > LEFT_BEHIND_AFTER)
}

fn last_used(folder: &Path) -> SystemTime {
    let head = fs::metadata(folder.join(HEAD)).and_then(|its| its.modified());
    head.unwrap_or(SystemTime::UNIX_EPOCH)
}

impl Clones {
    pub fn new(folder: PathBuf) -> Self {
        let locks = Locks::default();
        Self { folder, locks }
    }

    fn lock_of(&self, id: u64) -> Arc<Lock<()>> {
        self.locks.lock().unwrap().entry(id).or_default().clone()
    }

    fn folder_of(&self, id: u64) -> PathBuf {
        self.folder.join(id.to_string())
    }

    pub(super) async fn descends(
        &self,
        remote: Remote,
        id: u64,
        (older, newer): (&str, &str),
    ) -> Result<bool> {
        let folder = unfinished_beside(&self.folder_of(id));
        let clone = RepositoryClone {
            folder: folder.clone(),
            remote,
            locked: Arc::new(Arc::<Lock<()>>::default().lock_owned().await),
            removed: None,
        };
        let descends = clone.descends(older, newer).await;
        blocking(move || remove(&folder)).await?;
        descends
    }

    pub(super) async fn open(&self, remote: Remote, id: u64) -> Result<RepositoryClone> {
        let clone = RepositoryClone {
            folder: self.folder_of(id),
            remote,
            locked: Arc::new(self.lock_of(id).lock_owned().await),
            removed: None,
        };
        let uses = clone.blocking(|folder| {
            let now = FileTimes::new().set_modified(SystemTime::now());
            match File::options().append(true).open(folder.join(HEAD)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                file => file?.set_times(now),
            }
        });
        uses.await?;
        Ok(clone)
    }

    fn all(&self) -> io::Result<Vec<PathBuf>> {
        match fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(vec![]),
            all => all?.map(|its| Ok(its?.path())).collect(),
        }
    }

    pub fn remove_unlisted(&self, is_listed: impl Fn(u64) -> bool) -> io::Result<bool> {
        let (mut is_one_in_use, mut removed) = (false, Ok(()));
        for folder in self.all()? {
            let Some(id) = id_of(&folder) else {
                continue;
            };
            let locked = self.lock_of(id).try_lock_owned();
            if is_listed(id) {
                continue;
            }
            match locked {
                Ok(_locked) => removed = removed.and(discard(&folder)),
                Err(_) => is_one_in_use = true,
            }
        }
        removed.map(|()| is_one_in_use)
    }

    pub fn tidy(&self, now: SystemTime) -> io::Result<()> {
        let mut all = self.all()?;
        all.sort_by_key(|folder| std::cmp::Reverse(last_used(folder)));
        let (mut room, mut tidied) = (LARGEST_OF_ALL, Ok(()));
        for folder in all {
            let Some(id) = id_of(&folder) else {
                let name = folder.file_name().and_then(|name| name.to_str());
                let is_unfinished = name.is_some_and(|name| name.starts_with(UNFINISHED));
                if is_unfinished && is_left_behind(&folder, now) {
                    tidied = tidied.and(remove(&folder));
                }
                continue;
            };
            let Ok(_locked) = self.lock_of(id).try_lock_owned() else {
                continue;
            };
            let unused = now.duration_since(last_used(&folder)).unwrap_or_default();
            let left = room.checked_sub(packs(&folder).1);
            match left.filter(|_| unused <= KEPT_UNUSED) {
                Some(left) => room = left,
                None => tidied = tidied.and(discard(&folder)),
            }
        }
        tidied
    }
}

impl GitHub {
    pub async fn clone_of(
        &self,
        id: u64,
        name: &str,
        source: CredentialSource,
    ) -> Result<RepositoryClone> {
        let credential = self.credential(source, name, false).await;
        let credential = credential.ok_or_else(unreachable)?;
        let remote = Remote::of(self, name, credential);
        self.clones().open(remote, id).await
    }
}

#[cfg(test)]
mod tests;
