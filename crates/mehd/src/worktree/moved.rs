use super::{GitError, Result, Worktree, git, one_at_a_time};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const LOCKS: [&str; 2] = ["index.lock", "HEAD.lock"];
const GIT_ENDS_WITHIN: Duration = Duration::from_secs(3);
const LOOKS_AGAIN: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum CantMove {
    #[error("it's a worktree of another repository")]
    IsAWorktree,
    #[error("there's something at that path already")]
    Taken,
    #[error("that's inside itself")]
    Inside,
    #[error("it's on another disk")]
    OtherDisk,
    #[error(transparent)]
    Unreadable(#[from] io::Error),
}

pub fn can_move(from: &Path, to: &Path) -> std::result::Result<(), CantMove> {
    if !from.join(".git").symlink_metadata()?.is_dir() {
        return Err(CantMove::IsAWorktree);
    }
    if !is_free(to)? {
        return Err(CantMove::Taken);
    }
    if to.starts_with(from) {
        return Err(CantMove::Inside);
    }
    let above = to.ancestors().skip(1).find_map(|at| at.metadata().ok());
    let is_there =
        above.is_some_and(|above| from.metadata().is_ok_and(|it| it.dev() == above.dev()));
    is_there.then_some(()).ok_or(CantMove::OtherDisk)
}

pub fn is_free(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(it) if it.is_dir() => Ok(fs::read_dir(path)?.next().is_none()),
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn move_to(from: &Path, to: &Path) -> Result<()> {
    one_at_a_time(from, || {
        until_git_is_done(&from.join(".git"))?;
        fs::rename(from, to).map_err(|error| GitError::Git(error.to_string()))?;
        was_moved(from, to);
        Ok(())
    })
}

pub fn was_moved(from: &Path, to: &Path) {
    Moved { from, to }.link_repository(&from.join(".git"), &to.join(".git"));
}

fn or_say<T: Default>(linked: Result<T>) -> T {
    linked.unwrap_or_else(|error| {
        meh_telemetry::report!(error, "couldn't link a worktree to a repository that moved");
        T::default()
    })
}

pub fn has_any_of(repo: &Path, trees: &[Worktree]) -> Result<bool> {
    let known = git(
        repo,
        [
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/heads/meh",
            "refs/meh",
        ],
    )?;
    let known: HashSet<_> = known
        .lines()
        .map(|it| it.trim_start_matches("meh/"))
        .collect();
    let mut branches = trees
        .iter()
        .map(|tree| tree.branch.trim_start_matches("meh/"));
    Ok(branches.any(|branch| known.contains(branch)))
}

fn until_git_is_done(git: &Path) -> Result<()> {
    let start = Instant::now();
    while let Some(lock) = lock_in(git)? {
        if start.elapsed() > GIT_ENDS_WITHIN {
            let why = format!("git is busy there, or left {} behind", lock.display());
            return Err(GitError::Git(why));
        }
        std::thread::sleep(LOOKS_AGAIN);
    }
    Ok(())
}

fn lock_in(git: &Path) -> io::Result<Option<PathBuf>> {
    let all = [git.to_owned()]
        .into_iter()
        .chain(folders_in(&git.join("worktrees"))?);
    let mut locks = all.flat_map(|at| LOCKS.map(|name| at.join(name)));
    Ok(locks.find(|lock| lock.exists()))
}

fn folders_in(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let mut all = vec![];
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            all.push(entry.path());
        }
    }
    Ok(all)
}

fn plain(path: &Path) -> PathBuf {
    let mut all = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                all.pop();
            }
            Component::CurDir => {}
            part => all.push(part),
        }
    }
    all
}

fn replace(file: &Path, content: &str) -> io::Result<()> {
    let name = file.file_name().unwrap_or(OsStr::new("file"));
    let new = file.with_file_name(format!("{}.meh-new", name.to_string_lossy()));
    fs::write(&new, content)?;
    fs::rename(new, file)
}

struct Moved<'a> {
    from: &'a Path,
    to: &'a Path,
}

impl Moved<'_> {
    fn now(&self, before: &Path) -> PathBuf {
        match before.strip_prefix(self.from) {
            Ok(rest) => self.to.join(rest),
            Err(_) => before.to_owned(),
        }
    }

    fn link_repository(&self, before: &Path, now: &Path) {
        for own in or_say(folders_in(&now.join("worktrees")).map_err(GitError::from)) {
            let was = before
                .join("worktrees")
                .join(own.file_name().unwrap_or_default());
            or_say(self.link_worktree(&was, &own));
            self.link_modules(&was, &own);
        }
        self.link_modules(before, now);
    }

    fn link_worktree(&self, before: &Path, now: &Path) -> Result<()> {
        let file = now.join("gitdir");
        let Ok(said) = fs::read_to_string(&file) else {
            return Ok(());
        };
        let link_before = plain(&before.join(said.trim_end()));
        let link = self.now(&link_before);
        replace(&file, &format!("{}\n", link.display()))?;
        Ok(self.link_back(&link_before, &link, before, now)?)
    }

    fn link_back(
        &self,
        link_before: &Path,
        link: &Path,
        before: &Path,
        now: &Path,
    ) -> io::Result<()> {
        let Ok(said) = fs::read_to_string(link) else {
            return Ok(());
        };
        let Some(its) = said.trim_end().strip_prefix("gitdir: ") else {
            return Ok(());
        };
        let folder = link_before.parent().unwrap_or(link_before);
        if plain(&folder.join(its)) != before {
            return Ok(());
        }
        replace(link, &format!("gitdir: {}\n", now.display()))
    }

    fn link_modules(&self, before: &Path, now: &Path) {
        let modules = |at: &Path| or_say(folders_in(at).map_err(GitError::from));
        let mut folders = modules(&now.join("modules"));
        while let Some(folder) = folders.pop() {
            if !folder.join("HEAD").exists() {
                folders.extend(modules(&folder));
                continue;
            }
            let inside = folder.strip_prefix(now).unwrap_or(&folder);
            let was = before.join(inside);
            or_say(self.link_module(&was, &folder));
            self.link_repository(&was, &folder);
        }
    }

    fn link_module(&self, before: &Path, now: &Path) -> Result<()> {
        let config = now.join("config");
        let config = ["config".as_ref(), "--file".as_ref(), config.as_os_str()];
        let its = config.into_iter().chain(["core.worktree".as_ref()]);
        let Ok(said) = git(Path::new("/"), its) else {
            return Ok(());
        };
        let tree_before = plain(&before.join(&said));
        if Path::new(&said).is_relative() && tree_before.starts_with(self.from) {
            return Ok(());
        }
        let tree = self.now(&tree_before);
        let its = ["core.worktree".as_ref(), tree.as_os_str()];
        git(Path::new("/"), config.into_iter().chain(its))?;
        let (link_before, link) = (tree_before.join(".git"), tree.join(".git"));
        Ok(self.link_back(&link_before, &link, before, now)?)
    }
}

#[cfg(test)]
mod tests;
