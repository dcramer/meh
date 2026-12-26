use super::one_at_a_time;
use crate::git::{GitError, Result, git};
use std::{
    ffi::OsStr,
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const GIT_LOCK_FILES: [&str; 2] = ["index.lock", "HEAD.lock"];
const LOCK_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum RelocateError {
    #[error("it's a worktree of another repository")]
    IsWorktree,
    #[error("there's something at that path already")]
    DestinationOccupied,
    #[error("that's inside itself")]
    DestinationInsideSource,
    #[error("it's on another disk")]
    CrossDevice,
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn check_relocate(from: &Path, to: &Path) -> std::result::Result<(), RelocateError> {
    if !from.join(".git").symlink_metadata()?.is_dir() {
        return Err(RelocateError::IsWorktree);
    }
    if !is_empty_or_absent(to)? {
        return Err(RelocateError::DestinationOccupied);
    }
    if to.starts_with(from) {
        return Err(RelocateError::DestinationInsideSource);
    }
    let ancestor = to.ancestors().skip(1).find_map(|at| at.metadata().ok());
    let same_device =
        ancestor.is_some_and(|above| from.metadata().is_ok_and(|meta| meta.dev() == above.dev()));
    same_device.then_some(()).ok_or(RelocateError::CrossDevice)
}

pub fn is_empty_or_absent(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(fs::read_dir(path)?.next().is_none()),
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

pub fn move_repository(from: &Path, to: &Path) -> Result<()> {
    one_at_a_time(from, || {
        wait_for_git_locks(&from.join(".git"))?;
        fs::rename(from, to).map_err(|error| GitError::Git(error.to_string()))?;
        update_relocated_links(from, to);
        Ok(())
    })
}

pub fn update_relocated_links(from: &Path, to: &Path) {
    let from = &resolve_path(from);
    Relocator { from, to }.update_repository(&from.join(".git"), &to.join(".git"));
}

fn log_or_default<T: Default>(result: Result<T>) -> T {
    result.unwrap_or_else(|error| {
        meh_telemetry::report!(error, "couldn't link a worktree to a repository that moved");
        T::default()
    })
}

fn wait_for_git_locks(git_dir: &Path) -> Result<()> {
    let start = Instant::now();
    while let Some(lock) = find_git_lock(git_dir)? {
        if start.elapsed() > LOCK_WAIT_TIMEOUT {
            let why = format!("git is busy there, or left {} behind", lock.display());
            return Err(GitError::Git(why));
        }
        std::thread::sleep(LOCK_POLL_INTERVAL);
    }
    Ok(())
}

fn find_git_lock(git_dir: &Path) -> io::Result<Option<PathBuf>> {
    let dirs = [git_dir.to_owned()]
        .into_iter()
        .chain(child_dirs(&git_dir.join("worktrees"))?);
    let mut locks = dirs.flat_map(|dir| GIT_LOCK_FILES.map(|name| dir.join(name)));
    Ok(locks.find(|lock| lock.exists()))
}

fn child_dirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let mut dirs = vec![];
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            dirs.push(entry.path());
        }
    }
    Ok(dirs)
}

fn resolve_path(path: &Path) -> PathBuf {
    let path = lexical_normalize(path);
    let resolved = path.ancestors().find_map(|ancestor| {
        let rest = path.strip_prefix(ancestor).ok()?;
        let ancestor = ancestor.canonicalize().ok()?;
        Some(ancestor.components().chain(rest.components()).collect())
    });
    resolved.unwrap_or(path)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            component => normalized.push(component),
        }
    }
    normalized
}

fn atomic_write(file: &Path, content: &str) -> io::Result<()> {
    let name = file.file_name().unwrap_or(OsStr::new("file"));
    let temp = file.with_file_name(format!("{}.meh-new", name.to_string_lossy()));
    fs::write(&temp, content)?;
    fs::rename(temp, file)
}

struct Relocator<'a> {
    from: &'a Path,
    to: &'a Path,
}

impl Relocator<'_> {
    fn remap_path(&self, old_path: &Path) -> PathBuf {
        match old_path.strip_prefix(self.from) {
            Ok(rest) => self.to.join(rest),
            Err(_) => old_path.to_owned(),
        }
    }

    fn update_repository(&self, old_git_dir: &Path, new_git_dir: &Path) {
        for worktree_dir in
            log_or_default(child_dirs(&new_git_dir.join("worktrees")).map_err(GitError::from))
        {
            let old_worktree_dir = old_git_dir
                .join("worktrees")
                .join(worktree_dir.file_name().unwrap_or_default());
            log_or_default(self.update_worktree(&old_worktree_dir, &worktree_dir));
            self.update_submodules(&old_worktree_dir, &worktree_dir);
        }
        self.update_submodules(old_git_dir, new_git_dir);
    }

    fn update_worktree(&self, old_git_dir: &Path, new_git_dir: &Path) -> Result<()> {
        let gitdir_file = new_git_dir.join("gitdir");
        let Ok(content) = fs::read_to_string(&gitdir_file) else {
            return Ok(());
        };
        let old_link = resolve_path(&old_git_dir.join(content.trim_end()));
        let new_link = self.remap_path(&old_link);
        atomic_write(&gitdir_file, &format!("{}\n", new_link.display()))?;
        Ok(self.update_gitdir_file(&old_link, &new_link, old_git_dir, new_git_dir)?)
    }

    fn update_gitdir_file(
        &self,
        old_link: &Path,
        new_link: &Path,
        old_git_dir: &Path,
        new_git_dir: &Path,
    ) -> io::Result<()> {
        let Ok(content) = fs::read_to_string(new_link) else {
            return Ok(());
        };
        let Some(target) = content.trim_end().strip_prefix("gitdir: ") else {
            return Ok(());
        };
        let parent = old_link.parent().unwrap_or(old_link);
        if resolve_path(&parent.join(target)) != old_git_dir {
            return Ok(());
        }
        atomic_write(new_link, &format!("gitdir: {}\n", new_git_dir.display()))
    }

    fn update_submodules(&self, old_git_dir: &Path, new_git_dir: &Path) {
        let modules = |dir: &Path| log_or_default(child_dirs(dir).map_err(GitError::from));
        let mut pending = modules(&new_git_dir.join("modules"));
        while let Some(module_dir) = pending.pop() {
            if !module_dir.join("HEAD").exists() {
                pending.extend(modules(&module_dir));
                continue;
            }
            let relative = module_dir.strip_prefix(new_git_dir).unwrap_or(&module_dir);
            let old_module_dir = old_git_dir.join(relative);
            log_or_default(self.update_submodule(&old_module_dir, &module_dir));
            self.update_repository(&old_module_dir, &module_dir);
        }
    }

    fn update_submodule(&self, old_git_dir: &Path, new_git_dir: &Path) -> Result<()> {
        let config_path = new_git_dir.join("config");
        let config_args = [
            "config".as_ref(),
            "--file".as_ref(),
            config_path.as_os_str(),
        ];
        let get_args = config_args.into_iter().chain(["core.worktree".as_ref()]);
        let Ok(worktree_setting) = git(Path::new("/"), get_args) else {
            return Ok(());
        };
        let old_worktree = resolve_path(&old_git_dir.join(&worktree_setting));
        if Path::new(&worktree_setting).is_relative() && old_worktree.starts_with(self.from) {
            return Ok(());
        }
        let new_worktree = self.remap_path(&old_worktree);
        let set_args = ["core.worktree".as_ref(), new_worktree.as_os_str()];
        git(Path::new("/"), config_args.into_iter().chain(set_args))?;
        let (old_link, new_link) = (old_worktree.join(".git"), new_worktree.join(".git"));
        Ok(self.update_gitdir_file(&old_link, &new_link, old_git_dir, new_git_dir)?)
    }
}

#[cfg(test)]
mod tests;
