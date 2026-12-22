use super::{
    Worktree, off_branch,
    record::{Record, is_leaving},
    submodules,
};
use crate::{
    git::{GitError, Result, git},
    repository::DEVICES,
};
use meh_telemetry::beside;
use serde::{Deserialize, Serialize};
use std::{io, panic::resume_unwind, path::Path, thread, time::UNIX_EPOCH};

pub(super) const MOST_NEW_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsaved {
    pub uncommitted: bool,
    pub unpushed: u32,
}

pub(super) fn status(folder: &Path) -> Result<Vec<String>> {
    let doesnt_go_into_submodules = "--ignore-submodules=dirty";
    let all = ["--untracked-files=all", doesnt_go_into_submodules];
    let ask = ["status", "--porcelain=v2", "-z", "--no-renames"];
    let said = git(folder, ask.into_iter().chain(all))?;
    let entries = said.split_terminator('\0');
    let entries = entries.filter(|entry| !entry.starts_with("# "));
    Ok(entries.map(str::to_owned).collect())
}

pub(super) fn path_in(entry: &str) -> Option<&str> {
    let fields = match entry.split_once(' ')?.0 {
        "?" => 2,
        "u" => 11,
        _ => 9,
    };
    entry.splitn(fields, ' ').nth(fields - 1)
}

pub(super) fn has_too_much_new(tree: &Worktree, entries: &[String]) -> bool {
    let new = entries.iter().filter_map(|entry| entry.strip_prefix("? "));
    let sizes = new.filter_map(|path| tree.path.join(path).symlink_metadata().ok());
    sizes.map(|file| file.len()).sum::<u64>() > MOST_NEW_BYTES
}

pub fn last_worked_in_ms(tree: &Worktree) -> Result<u64> {
    let committed = git(&tree.path, ["log", "-1", "--format=%ct", "HEAD", "--"])?;
    let committed_ms = committed.parse::<u64>().unwrap_or(0) * 1000;
    let entries = status(&tree.path)?;
    let changed_ms = entries.iter().filter_map(|entry| {
        let changed = tree.path.join(path_in(entry)?).symlink_metadata();
        let changed = changed.ok()?.modified();
        let since = changed.ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(since.as_millis() as u64)
    });
    Ok(changed_ms.fold(committed_ms, u64::max))
}

pub fn is_dirty(folder: &Path) -> Result<bool> {
    Ok(!status(folder)?.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnUnsaved {
    Save,
    SaveSome,
    Lose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub unsaved: Unsaved,
    can_be_saved: bool,
    #[serde(default)]
    has_too_much_new: bool,
}

impl Look {
    pub const NOTHING_IS_THERE: Self = Self {
        unsaved: Unsaved {
            uncommitted: false,
            unpushed: 0,
        },
        can_be_saved: true,
        has_too_much_new: false,
    };
    const CANT_TELL: Self = Self {
        unsaved: Unsaved {
            uncommitted: true,
            unpushed: 0,
        },
        can_be_saved: false,
        has_too_much_new: false,
    };

    pub fn loses_nothing(&self, is_chat: bool) -> bool {
        let stays_on_its_branch = !is_chat;
        !self.unsaved.uncommitted && (self.unsaved.unpushed == 0 || stays_on_its_branch)
    }

    pub fn may_go(&self, on_unsaved: OnUnsaved, is_chat: bool) -> bool {
        match on_unsaved {
            OnUnsaved::Save => self.loses_nothing(is_chat) || self.can_all_be_saved(is_chat),
            OnUnsaved::SaveSome | OnUnsaved::Lose => true,
        }
    }

    pub(super) fn can_all_be_saved(&self, is_chat: bool) -> bool {
        self.can_be_saved && (is_chat || !self.has_too_much_new)
    }
}

pub fn look(repo: &Path, tree: &Worktree) -> Result<Look> {
    let looked = match is_there(tree)? {
        true => look_inside(tree),
        false => look_at_whats_known(repo, tree),
    };
    looked.or_else(|error| {
        tracing::warn!("exception.message" = %error, "couldn't look for work in a worktree");
        Ok(Look::CANT_TELL)
    })
}

pub fn is_there(tree: &Worktree) -> Result<bool> {
    let is = |path: &Path| match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    };
    if is(&tree.path)? {
        return Ok(true);
    }
    match tree.path.parent().map_or(Ok(false), is)? {
        true => Ok(false),
        false => Err(GitError::Git(format!(
            "{} can't be reached",
            tree.path.display()
        ))),
    }
}

fn look_at_whats_known(repo: &Path, tree: &Worktree) -> Result<Look> {
    let record = Record::of(repo, tree)?;
    let has_work = match record {
        Some(record) => !is_leaving(tree, &record)? && record.has_work(tree)?,
        None => false,
    };
    Ok(match has_work {
        true => Look::CANT_TELL,
        false => Look::NOTHING_IS_THERE,
    })
}

fn look_inside(tree: &Worktree) -> Result<Look> {
    let own = submodules::folder_of(&tree.path)?;
    let holds_changes = own.join("locked").exists() || submodules::holds_changes(&own)?;
    thread::scope(|scope| {
        let entries = beside(scope, || status(&tree.path));
        let off_branch = beside(scope, || {
            off_branch::has_commits(&tree.base, |ask| git(&tree.path, ask))
        });
        let in_submodules = beside(scope, || submodules::have_work(tree, &own));
        let unpushed = unpushed(tree);
        let (entries, off_branch, in_submodules) = (
            answer(entries)?,
            answer(off_branch)?,
            answer(in_submodules)?,
        );
        let only_here = holds_changes || off_branch || in_submodules;
        Ok(Look {
            unsaved: Unsaved {
                uncommitted: only_here || !entries.is_empty(),
                unpushed: unpushed?,
            },
            can_be_saved: !only_here && !entries.iter().any(|entry| a_snapshot_misses(entry)),
            has_too_much_new: has_too_much_new(tree, &entries),
        })
    })
}

fn answer<T>(asked: thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    asked.join().unwrap_or_else(|panic| resume_unwind(panic))
}

const NOR_THREADS: &str = "--exclude=meh/*";

fn unpushed(tree: &Worktree) -> Result<u32> {
    let range = format!("{}..HEAD", tree.base);
    let but = format!("--exclude={DEVICES}/*");
    let ask = ["rev-list", "--count", &range, "--not", &but];
    let ask = ask.into_iter().chain([NOR_THREADS, "--remotes"]);
    let count = git(&tree.path, ask)?;
    let odd = |_| GitError::Git(format!("odd count: {count}"));
    count.parse().map_err(odd)
}

pub(super) fn a_snapshot_misses(entry: &str) -> bool {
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
        assert_eq!(
            look(&repo.repo(), &tree).unwrap().unsaved,
            Unsaved::default()
        );
        fs::write(tree.path.join("new"), "x").unwrap();
        assert_eq!(
            look(&repo.repo(), &tree).unwrap().unsaved,
            Unsaved {
                uncommitted: true,
                unpushed: 0
            }
        );
        commit(&tree.path, "new");
        assert_eq!(
            look(&repo.repo(), &tree).unwrap().unsaved,
            Unsaved {
                uncommitted: false,
                unpushed: 1
            }
        );
        git(&tree.path, ["push", "--quiet", "origin", "HEAD"]).unwrap();
        assert_eq!(
            look(&repo.repo(), &tree).unwrap().unsaved,
            Unsaved::default()
        );
    }

    #[test]
    fn a_name_or_a_stash_never_keeps_a_worktree() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        fs::write(repo.repo().join("README.md"), "changed").unwrap();
        git(&repo.repo(), ["stash", "--quiet"]).unwrap();
        git(&repo.repo(), ["config", "status.showStash", "true"]).unwrap();
        assert!(!look(&repo.repo(), &tree).unwrap().unsaved.uncommitted);
        fs::write(tree.path.join("User Story.md"), "x").unwrap();
        git(&tree.path, ["mv", "README.md", "Read Some.md"]).unwrap();
        assert!(
            look(&repo.repo(), &tree)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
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
            !look(&repo.repo(), &nested)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
        );

        let loose = repo.thread("Loose");
        git(&loose.path, ["checkout", "--quiet", "--detach"]).unwrap();
        assert!(
            look(&repo.repo(), &loose)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
        );
        commit(&loose.path, "on-no-branch");
        assert!(
            !look(&repo.repo(), &loose)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
        );
    }

    #[test]
    fn one_look_asks_git_each_thing_once() {
        let repo = Repo::new();
        let tree = repo.thread("Look");
        let spans = meh_telemetry::testing::spans(false, || {
            let _look = tracing::info_span!("look").entered();
            look(&repo.repo(), &tree).unwrap();
        });
        let asked = spans.iter().filter(|span| span.op == "process");
        let mut asked: Vec<_> = asked.map(|span| &*span.name).collect();
        asked.sort_unstable();
        let expected = [
            "git log",
            "git ls-files",
            "git rev-list",
            "git rev-list",
            "git rev-parse",
            "git status",
        ];
        assert_eq!(asked, expected);
    }
}
