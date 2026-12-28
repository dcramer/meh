mod branches;
mod changes;
mod chat;
mod made;
mod naming;
mod off_branch;
mod pushing;
mod record;
mod removal;
mod snapshot;
mod status;
mod submodules;

use crate::{
    git::{Result, commit_at, git, git_within},
    repository::one_at_a_time,
};
use naming::{is_taken, new_names};
pub(super) use removal::{apply_unsaved_work_policy, stage_for_deletion, update_saved_head};
pub(super) use snapshot::bring_back;
use std::{
    collections::HashSet,
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

const LOOKS_WITHIN: Duration = Duration::from_secs(5);

#[cfg(test)]
pub(crate) use submodules::tests::Project;

pub use branches::{PutAwayTree, drop_merged};
pub use changes::{changes, diff};
pub use chat::{commit_all, start_chat, start_chat_over};
pub use made::{Counted, MadeSince, made_since};
pub use naming::{free_name, is_named_after, name_branch, slug};
pub use pushing::{Within, is_on_its_own, push, why_not, why_off_its_own};
pub use removal::{
    STAGED_DELETE_PREFIX, StagedDeletion, checkout_matches_expectations, cleanup_staged_deletions,
    delete, delete_saved_refs, discard, prepare_removal, restore, thread_branch_tip_or_saved_head,
};
pub use status::{OnUnsaved, WorktreeStatus, inspect, last_worked_in_ms};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Worktree {
    pub(in crate::habitat) path: PathBuf,
    pub branch: String,
    pub base: String,
}

#[cfg(test)]
impl Worktree {
    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    pub fn folder(&self) -> &Path {
        &self.path
    }
}

pub fn create(repo: &Path, root: &Path, title: &str, from: &str) -> Result<Worktree> {
    one_at_a_time(repo, || add(repo, root, title, from))
}

fn add(repo: &Path, root: &Path, title: &str, from: &str) -> Result<Worktree> {
    let tree = free_spot(repo, root, title, from)?;
    let args: [&OsStr; 7] = [
        "worktree".as_ref(),
        "add".as_ref(),
        "--quiet".as_ref(),
        "-b".as_ref(),
        tree.branch.as_ref(),
        tree.path.as_ref(),
        tree.base.as_ref(),
    ];
    git(repo, args)?;
    Ok(tree)
}

pub(super) fn free_spot(repo: &Path, root: &Path, title: &str, from: &str) -> Result<Worktree> {
    let base = git(
        repo,
        [
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{from}^{{commit}}"),
        ],
    )?;
    for name in new_names(title) {
        let (branch, path) = (format!("meh/{name}"), root.join(&name));
        if !path.exists() && !is_taken(repo, &name)? {
            return Ok(Worktree { path, branch, base });
        }
    }
    unreachable!("the loop only ends by returning")
}

pub fn has_commits(tree: &Worktree) -> Result<bool> {
    Ok(git(&tree.path, ["rev-parse", "HEAD"])? != tree.base)
}

pub fn has_nothing_saved(repo: &Path, tree: &Worktree) -> Result<bool> {
    let ended_at = git(repo, ["rev-parse", "--verify", &kept(&tree.branch)])?;
    Ok(commit_at(repo, &uncommitted(&tree.branch)).is_none() && ended_at == tree.base)
}

pub fn checked_out(tree: &Worktree) -> Result<Option<String>> {
    let branch = git(&tree.path, ["branch", "--show-current"])?;
    Ok(Some(branch.trim().to_owned()).filter(|branch| !branch.is_empty()))
}

pub fn commit_and_branch(tree: &Worktree) -> Option<(String, Option<String>)> {
    let args = ["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"];
    let said = git_within(LOOKS_WITHIN, &tree.path, args).ok()?;
    let said = String::from_utf8(said).ok()?;
    let (commit, name) = said.split_once('\n')?;
    let branch = name
        .trim_end()
        .strip_prefix("refs/heads/")
        .map(str::to_owned);
    Some((commit.to_owned(), branch))
}

pub(super) fn own_branch(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

pub(super) fn kept(branch: &str) -> String {
    format!("refs/meh/{}", own_name(branch))
}

fn was_on(branch: &str) -> String {
    format!("refs/meh-on/{}", own_name(branch))
}

pub fn where_it_ended(repo: &Path, branch: &str) -> Option<String> {
    let mut there = [own_branch(branch), kept(branch)].into_iter();
    there.find(|its| commit_at(repo, its).is_some())
}

pub(super) fn uncommitted(branch: &str) -> String {
    format!("refs/meh-uncommitted/{}", own_name(branch))
}

pub(super) fn came_home(branch: &str) -> String {
    format!("refs/meh-home/{}", own_name(branch))
}

pub fn has_any_of(repo: &Path, trees: &[Worktree]) -> Result<bool> {
    let ask = ["for-each-ref", "--format=%(refname:lstrip=2)"];
    let known = git(repo, ask.into_iter().chain(["refs/heads/meh", "refs/meh"]))?;
    let known = known.lines().map(own_name).collect::<HashSet<_>>();
    Ok(trees
        .iter()
        .any(|tree| known.contains(own_name(&tree.branch))))
}

fn own_name(branch: &str) -> &str {
    branch.trim_start_matches("meh/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::{Repo, commit, words_in};

    #[test]
    fn threads_that_start_at_once_each_get_a_worktree() {
        let repo = Repo::new();
        let (from, root) = (repo.repo(), repo.dir.join("trees"));
        let trees: Vec<Worktree> = std::thread::scope(|scope| {
            let start = || create(&from, &root, "Same title", "HEAD");
            let starting: Vec<_> = (0..12).map(|_| scope.spawn(start)).collect();
            let made = starting.into_iter().map(|made| made.join().unwrap());
            made.collect::<Result<_>>().unwrap()
        });
        let branches: std::collections::HashSet<_> = trees.iter().map(|t| &t.branch).collect();
        assert_eq!(branches.len(), 12);
        std::thread::scope(|scope| {
            for tree in &trees {
                scope.spawn(|| discard(&from, tree, true).unwrap());
            }
        });
        assert!(trees.iter().all(|tree| !tree.path.exists()));
    }

    #[test]
    fn what_is_checked_out_is_a_commit_and_maybe_a_branch() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        let head = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
        let on_a_branch = |name: &str| Some((head.clone(), Some(name.to_owned())));
        assert_eq!(commit_and_branch(&tree), on_a_branch(&tree.branch));
        git(&tree.path, ["switch", "--quiet", "-c", "fix/a-race"]).unwrap();
        assert_eq!(commit_and_branch(&tree), on_a_branch("fix/a-race"));
        git(&tree.path, ["switch", "--quiet", "--detach"]).unwrap();
        assert_eq!(commit_and_branch(&tree), Some((head.clone(), None)));

        let folder = meh_testing::TestDir::new();
        let empty = Worktree::at(folder.to_path_buf());
        assert_eq!(commit_and_branch(&empty), None);
        git(&empty.path, ["init", "--quiet"]).unwrap();
        assert_eq!(commit_and_branch(&empty), None, "nothing was committed yet");
    }

    #[test]
    fn threads_with_the_same_title_get_their_own_folder_and_branch() {
        let repo = Repo::new();
        let (a, b) = (repo.thread("Fix race"), repo.thread("Fix race"));
        assert_ne!(a.branch, b.branch);
        for tree in [&a, &b] {
            assert_eq!(words_in(&tree.branch), "fix-race");
            assert!(tree.path.ends_with(own_name(&tree.branch)));
        }
        commit(&a.path, "only-in-a");
        assert!(!b.path.join("only-in-a").exists());
        assert!(!repo.repo().join("only-in-a").exists());
    }

    #[test]
    fn the_branch_is_the_one_an_agent_switched_to() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        let now = || checked_out(&tree).unwrap();
        assert_eq!(now().as_deref(), Some(tree.branch.as_str()));
        git(&tree.path, ["switch", "--quiet", "-c", "eng-123"]).unwrap();
        assert_eq!(now().as_deref(), Some("eng-123"));
        git(&tree.path, ["switch", "--quiet", "--detach"]).unwrap();
        assert_eq!(now(), None);
    }

    #[test]
    fn a_subthread_starts_from_its_parents_branch() {
        let repo = Repo::new();
        let parent = repo.thread("Parent");
        commit(&parent.path, "from-parent");
        let trees = repo.dir.join("trees");
        let child = create(&repo.repo(), &trees, "Child", &parent.branch).unwrap();
        assert!(child.path.join("from-parent").exists());
    }

    #[test]
    fn a_bad_starting_point_is_an_error_not_an_option() {
        let repo = Repo::new();
        let trees = repo.dir.join("trees");
        assert!(create(&repo.repo(), &trees, "x", "--help").is_err());
        assert!(create(&repo.repo(), &trees, "x", "missing").is_err());
    }
}
