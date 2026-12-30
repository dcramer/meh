use super::{
    Worktree, off_branch,
    record::{Record, is_staged_for_deletion},
    submodules,
};
use crate::git::{GitError, Result, git};
use meh_telemetry::beside;
use serde::{Deserialize, Serialize};
use std::{io, panic::resume_unwind, path::Path, thread, time::UNIX_EPOCH};

pub(super) const MAX_UNTRACKED_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsaved {
    pub uncommitted: bool,
}

pub(super) fn porcelain_status(folder: &Path) -> Result<Vec<String>> {
    porcelain_status_with_branch(folder).map(|(_, entries)| entries)
}

fn porcelain_status_with_branch(folder: &Path) -> Result<(bool, Vec<String>)> {
    let ignore_dirty_submodules = "--ignore-submodules=dirty";
    let flags = ["--branch", "--untracked-files=all", ignore_dirty_submodules];
    let args = ["status", "--porcelain=v2", "-z", "--no-renames"];
    let output = git(folder, args.into_iter().chain(flags))?;
    let mut is_unborn = false;
    let mut entries = Vec::new();
    for entry in output.split_terminator('\0') {
        if entry == "# branch.oid (initial)" {
            is_unborn = true;
        } else if !entry.starts_with("# ") {
            entries.push(entry.to_owned());
        }
    }
    Ok((is_unborn, entries))
}

pub(super) fn entry_path(entry: &str) -> Option<&str> {
    let fields = match entry.split_once(' ')?.0 {
        "?" => 2,
        "u" => 11,
        _ => 9,
    };
    entry.splitn(fields, ' ').nth(fields - 1)
}

pub(super) fn exceeds_untracked_limit(tree: &Worktree, entries: &[String]) -> bool {
    let untracked = entries.iter().filter_map(|entry| entry.strip_prefix("? "));
    let sizes = untracked.filter_map(|path| tree.path.join(path).symlink_metadata().ok());
    sizes.map(|file| file.len()).sum::<u64>() > MAX_UNTRACKED_BYTES
}

pub fn last_worked_in_ms(tree: &Worktree) -> Result<u64> {
    if !worktree_exists(tree)? {
        return Ok(0);
    }
    let (is_unborn, entries) = porcelain_status_with_branch(&tree.path)?;
    let committed_ms = match is_unborn {
        true => 0,
        false => {
            let committed = git(&tree.path, ["log", "-1", "--format=%ct", "HEAD", "--"])?;
            committed.parse::<u64>().unwrap_or(0) * 1000
        }
    };
    let changed_ms = entries.iter().filter_map(|entry| {
        let modified = tree.path.join(entry_path(entry)?).symlink_metadata();
        let modified = modified.ok()?.modified();
        let since = modified.ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(since.as_millis() as u64)
    });
    Ok(changed_ms.fold(committed_ms, u64::max))
}

pub fn is_dirty(folder: &Path) -> Result<bool> {
    Ok(!porcelain_status(folder)?.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnsavedPolicy {
    #[serde(rename = "save")]
    SaveAll,
    #[serde(rename = "save_some")]
    BestEffort,
    #[serde(rename = "lose")]
    ForceDiscard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeStatus {
    pub unsaved: Unsaved,
    can_be_saved: bool,
    #[serde(default, rename = "has_too_much_new")]
    exceeds_untracked_limit: bool,
}

impl WorktreeStatus {
    pub const NONE_UNSAVED: Self = Self {
        unsaved: Unsaved { uncommitted: false },
        can_be_saved: true,
        exceeds_untracked_limit: false,
    };
    const UNKNOWN: Self = Self {
        unsaved: Unsaved { uncommitted: true },
        can_be_saved: false,
        exceeds_untracked_limit: false,
    };

    pub fn can_remove_without_saving(&self) -> bool {
        !self.unsaved.uncommitted
    }

    pub fn is_full_snapshot_eligible(&self) -> bool {
        self.can_be_saved && !self.exceeds_untracked_limit
    }
}

pub fn inspect(repo: &Path, tree: &Worktree) -> Result<WorktreeStatus> {
    inspect_with_existence(repo, tree).map(|(_, status)| status)
}

pub(super) fn inspect_with_existence(
    repo: &Path,
    tree: &Worktree,
) -> Result<(bool, WorktreeStatus)> {
    let existed = worktree_exists(tree)?;
    let checked = match existed {
        true => inspect_checkout(tree),
        false => inspect_missing(repo, tree),
    };
    let status = checked.unwrap_or_else(|error| {
        tracing::warn!("exception.message" = %error, "couldn't look for work in a worktree");
        WorktreeStatus::UNKNOWN
    });
    Ok((existed, status))
}

pub fn worktree_exists(tree: &Worktree) -> Result<bool> {
    if submodules::exists(&tree.path)? {
        return Ok(true);
    }
    let parent_exists = match tree.path.parent() {
        Some(parent) => match std::fs::metadata(parent) {
            Ok(meta) => meta.is_dir(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        },
        None => false,
    };
    match parent_exists {
        true => Ok(false),
        false => Err(GitError::Unreachable(tree.path.clone())),
    }
}

fn inspect_missing(repo: &Path, tree: &Worktree) -> Result<WorktreeStatus> {
    let record = Record::of(repo, tree)?;
    let has_work = match record {
        Some(record) => !is_staged_for_deletion(tree, &record)? && record.has_work(tree)?,
        None => false,
    };
    Ok(match has_work {
        true => WorktreeStatus::UNKNOWN,
        false => WorktreeStatus::NONE_UNSAVED,
    })
}

fn inspect_checkout(tree: &Worktree) -> Result<WorktreeStatus> {
    let git_dir = submodules::folder_of(&tree.path)?;
    let holds_changes = git_dir.join("locked").exists() || submodules::holds_changes(&git_dir)?;
    thread::scope(|scope| {
        let entries = beside(scope, || porcelain_status(&tree.path));
        let off_branch = beside(scope, || {
            off_branch::has_commits(&tree.base, |args| git(&tree.path, args))
        });
        let in_submodules = beside(scope, || submodules::have_work(tree, &git_dir));
        let (entries, off_branch, in_submodules) = (
            join_result(entries)?,
            join_result(off_branch)?,
            join_result(in_submodules)?,
        );
        let only_here = holds_changes || off_branch || in_submodules;
        Ok(WorktreeStatus {
            unsaved: Unsaved {
                uncommitted: only_here || !entries.is_empty(),
            },
            can_be_saved: !only_here && !entries.iter().any(|entry| entry_blocks_snapshot(entry)),
            exceeds_untracked_limit: exceeds_untracked_limit(tree, &entries),
        })
    })
}

fn join_result<T>(handle: thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    handle.join().unwrap_or_else(|panic| resume_unwind(panic))
}

pub(super) fn entry_blocks_snapshot(entry: &str) -> bool {
    match entry.split_once(' ') {
        Some(("?", path)) => path.ends_with('/'),
        Some(("u", _)) => true,
        Some((_, change)) => change
            .split(' ')
            .nth(1)
            .is_some_and(|it| it.starts_with('S')),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::{Repo, commit, give_identity};
    use std::fs;

    #[test]
    fn knows_what_would_be_lost() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        let can_remove = || {
            inspect(&repo.repo(), &tree)
                .unwrap()
                .can_remove_without_saving()
        };
        assert!(can_remove());
        fs::write(tree.path.join("new"), "x").unwrap();
        assert!(!can_remove());
        commit(&tree.path, "new");
        assert!(can_remove(), "its branch stays");
    }

    #[test]
    fn a_name_or_a_stash_never_keeps_a_worktree() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        fs::write(repo.repo().join("README.md"), "changed").unwrap();
        git(&repo.repo(), ["stash", "--quiet"]).unwrap();
        git(&repo.repo(), ["config", "status.showStash", "true"]).unwrap();
        assert!(!inspect(&repo.repo(), &tree).unwrap().unsaved.uncommitted);
        fs::write(tree.path.join("User Story.md"), "x").unwrap();
        git(&tree.path, ["mv", "README.md", "Read Some.md"]).unwrap();
        assert!(
            inspect(&repo.repo(), &tree)
                .unwrap()
                .is_full_snapshot_eligible()
        );
    }

    #[test]
    fn work_that_a_snapshot_would_miss_cant_be_saved() {
        let repo = Repo::new();
        let nested = repo.thread("Nested");
        let inside = nested.path.join("inside");
        fs::create_dir(&inside).unwrap();
        git(&inside, ["init", "--quiet"]).unwrap();
        give_identity(&inside);
        commit(&inside, "file");
        assert!(
            !inspect(&repo.repo(), &nested)
                .unwrap()
                .is_full_snapshot_eligible()
        );

        let loose = repo.thread("Loose");
        git(&loose.path, ["checkout", "--quiet", "--detach"]).unwrap();
        assert!(
            inspect(&repo.repo(), &loose)
                .unwrap()
                .is_full_snapshot_eligible()
        );
        commit(&loose.path, "on-no-branch");
        assert!(
            !inspect(&repo.repo(), &loose)
                .unwrap()
                .is_full_snapshot_eligible()
        );
    }

    #[test]
    fn inspect_runs_each_git_command_once() {
        let repo = Repo::new();
        let tree = repo.thread("Look");
        let spans = meh_telemetry::testing::spans(false, || {
            let _span = tracing::info_span!("look").entered();
            inspect(&repo.repo(), &tree).unwrap();
        });
        let asked = spans.iter().filter(|span| span.op == "process");
        let mut asked: Vec<_> = asked.map(|span| &*span.name).collect();
        asked.sort_unstable();
        let expected = [
            "git log",
            "git ls-files",
            "git rev-list",
            "git rev-parse",
            "git status",
        ];
        assert_eq!(asked, expected);
    }

    #[test]
    fn last_worked_in_handles_missing_unborn_unreachable_and_broken_worktrees() {
        let repo = Repo::new();

        let missing = repo.thread("Missing");
        fs::remove_dir_all(&missing.path).unwrap();
        assert_eq!(last_worked_in_ms(&missing).unwrap(), 0);

        let orphan = repo.thread("Orphan");
        git(&orphan.path, ["switch", "--quiet", "--orphan", "empty"]).unwrap();
        let draft = orphan.path.join("draft.txt");
        fs::write(&draft, "wip").unwrap();
        let expected_ms = draft
            .symlink_metadata()
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert_eq!(last_worked_in_ms(&orphan).unwrap(), expected_ms);

        let broken = repo.thread("Broken");
        fs::write(broken.path.join(".git"), "gitdir: /nonexistent/path").unwrap();
        assert!(matches!(last_worked_in_ms(&broken), Err(GitError::Git(_))));

        let linked_root = repo.dir.join("linked-trees");
        let missing_target = repo.dir.join("unmounted");
        std::os::unix::fs::symlink(&missing_target, &linked_root).unwrap();
        let dangling = Worktree {
            path: linked_root.join("gone"),
            ..missing.clone()
        };
        assert!(matches!(
            worktree_exists(&dangling),
            Err(GitError::Unreachable(_))
        ));
        assert!(matches!(
            last_worked_in_ms(&dangling),
            Err(GitError::Unreachable(_))
        ));
    }
}
