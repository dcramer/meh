use super::{Worktree, off_branch, put_away::LEAVING, submodules};
use crate::git::{GitError, Result, git};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub struct Record(PathBuf);

impl Record {
    pub fn of(repo: &Path, tree: &Worktree) -> Result<Option<Self>> {
        let ask = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let records = Path::new(&git(repo, ask)?).join("worktrees");
        let wanted = really(&tree.path);
        let all = match fs::read_dir(records) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            all => all?,
        };
        for record in all {
            let record = record?.path();
            let Ok(link) = fs::read_to_string(record.join("gitdir")) else {
                continue;
            };
            if record.join(link.trim_end()).parent().map(really) == Some(wanted.clone()) {
                return Ok(Some(Self(record)));
            }
        }
        Ok(None)
    }

    fn made_ms(&self) -> Result<u64> {
        let made = fs::metadata(self.0.join("gitdir"))?.modified()?;
        let since = made.duration_since(UNIX_EPOCH).unwrap_or_default();
        Ok(since.as_millis() as u64)
    }

    pub fn ask(&self, args: &[&str]) -> Result<String> {
        submodules::ask_in(&self.0, args.iter().copied())
    }

    pub fn head(&self) -> Result<String> {
        submodules::ask_in(&self.0, ["rev-parse", "--verify", "HEAD"])
    }

    pub fn has_work(&self, tree: &Worktree) -> Result<bool> {
        Ok(self.0.join("locked").exists()
            || self.0.join("modules").exists()
            || submodules::holds_changes(&self.0)?
            || off_branch::has_commits(&tree.base, |ask| {
                submodules::ask_in(&self.0, ask.iter().copied())
            })?
            || self.has_staged()?)
    }

    fn has_staged(&self) -> Result<bool> {
        match submodules::ask_in(&self.0, ["diff", "--cached", "--quiet", "HEAD"]) {
            Ok(_) => Ok(false),
            Err(GitError::Git(why)) if why.is_empty() => Ok(true),
            Err(error) => Err(error),
        }
    }
}

fn really(path: &Path) -> PathBuf {
    let above = path.parent().and_then(|above| above.canonicalize().ok());
    let its = above.zip(path.file_name()).map(|(at, name)| at.join(name));
    its.unwrap_or_else(|| path.to_owned())
}

pub fn is_leaving(tree: &Worktree, record: &Record) -> Result<bool> {
    let (Some(above), Some(name)) = (tree.path.parent(), tree.path.file_name()) else {
        return Ok(false);
    };
    let made_ms = record.made_ms()?;
    let left = format!("{LEAVING}{}-", name.to_string_lossy());
    for entry in fs::read_dir(above)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        let left_ms = name.strip_prefix(&left).and_then(|ms| ms.parse().ok());
        if left_ms.is_some_and(|left_ms: u64| left_ms >= made_ms) {
            return Ok(true);
        }
    }
    Ok(false)
}
