use super::{
    UnsavedPolicy, Worktree, branch_or_saved_ref, branch_ref, checked_out, checked_out_branch_ref,
    off_branch,
    record::Record,
    saved_head_ref, snapshot,
    status::{inspect_with_existence, worktree_exists},
    submodules, uncommitted_snapshot_ref,
};
use crate::{
    git::{GitError, Result, commit_at, git},
    now_ms,
    repository::one_at_a_time,
};
use std::{
    ffi::OsStr,
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

pub const STAGED_DELETE_PREFIX: &str = ".leaving-";
const INITIALIZING_LOCK: &str = "initializing";
const OWNER_RWX_MODE: u32 = 0o700;

#[must_use]
pub struct StagedDeletion(Option<PathBuf>);

impl StagedDeletion {
    pub fn delete_or_warn(self) {
        warn_on_delete_error(self.delete());
    }

    pub fn delete(self) -> io::Result<()> {
        self.0.map_or(Ok(()), |folder| delete(&folder))
    }
}

pub fn prepare_removal(
    repo: &Path,
    tree: &Worktree,
    unsaved_policy: UnsavedPolicy,
    is_chat: bool,
) -> Result<Option<StagedDeletion>> {
    one_at_a_time(repo, || {
        let Some(existed) =
            apply_unsaved_work_policy_with_existence(repo, tree, unsaved_policy, is_chat)?
        else {
            return Ok(None);
        };
        ignore_error_on_force_discard(unsaved_policy, record_head_ref(repo, tree))?;
        if !existed {
            ignore_error_on_force_discard(unsaved_policy, save_off_branch_commits(repo, tree))?;
            return detach_missing_worktree(repo, tree, unsaved_policy);
        }
        detach_worktree(repo, tree).map(Some)
    })
}

fn ignore_error_on_force_discard(unsaved_policy: UnsavedPolicy, saved: Result<()>) -> Result<()> {
    match saved {
        Err(error) if unsaved_policy == UnsavedPolicy::ForceDiscard => {
            tracing::warn!("exception.message" = %error, "a worktree goes without all of its work");
            Ok(())
        }
        saved => saved,
    }
}

pub fn apply_unsaved_work_policy(
    repo: &Path,
    tree: &Worktree,
    unsaved_policy: UnsavedPolicy,
    is_chat: bool,
) -> Result<bool> {
    Ok(apply_unsaved_work_policy_with_existence(repo, tree, unsaved_policy, is_chat)?.is_some())
}

fn apply_unsaved_work_policy_with_existence(
    repo: &Path,
    tree: &Worktree,
    unsaved_policy: UnsavedPolicy,
    is_chat: bool,
) -> Result<Option<bool>> {
    let (existed, status) = inspect_with_existence(repo, tree)?;
    if status.can_remove_without_saving() {
        return Ok(Some(existed));
    }
    let all_saved = match status.is_full_snapshot_eligible() {
        true => snapshot::save(repo, tree),
        false => Ok(false),
    };
    let may_lose_some = match unsaved_policy {
        UnsavedPolicy::SaveAll => false,
        UnsavedPolicy::BestEffort => all_saved.is_ok(),
        UnsavedPolicy::ForceDiscard => true,
    };
    if !may_lose_some || matches!(all_saved, Ok(true)) {
        return Ok(all_saved?.then_some(existed));
    }
    if existed && worktree_exists(tree)? {
        ignore_error_on_force_discard(unsaved_policy, save_off_branch_commits(repo, tree))?;
        ignore_error_on_force_discard(unsaved_policy, snapshot::save_some(repo, tree, is_chat))?;
    }
    Ok(Some(existed))
}

fn save_off_branch_commits(repo: &Path, tree: &Worktree) -> Result<()> {
    match submodules::folder_of(&tree.path) {
        Ok(_) => off_branch::give_branches(repo, tree, |args| git(&tree.path, args)),
        Err(GitError::Git(_)) => match Record::of(repo, tree)? {
            Some(record) => off_branch::give_branches(repo, tree, |args| record.ask(args)),
            None => Ok(()),
        },
        Err(error) => Err(error),
    }
}

fn record_head_ref(repo: &Path, tree: &Worktree) -> Result<()> {
    let args = ["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"];
    let head = match submodules::folder_of(&tree.path) {
        Ok(_) => Some(git(&tree.path, args)?),
        Err(GitError::Git(_)) => match Record::of(repo, tree)? {
            Some(record) => Some(record.ask(&args)?),
            None => None,
        },
        Err(error) => return Err(error),
    };
    let Some(head) = head else {
        let candidates = [saved_head_ref(&tree.branch), branch_ref(&tree.branch)];
        let ended = candidates
            .iter()
            .find_map(|ref_name| commit_at(repo, ref_name));
        return ended.map_or(Ok(()), |commit| update_saved_head(repo, tree, &commit));
    };
    let (commit, symbolic_ref) = head.split_once('\n').unwrap_or((&head, ""));
    match symbolic_ref.strip_prefix("refs/heads/") {
        Some(branch) if branch != tree.branch => {
            record_checked_out_branch(repo, tree, branch, commit)?
        }
        _ => delete_checkout_marker(repo, tree)?,
    }
    update_saved_head(repo, tree, commit)
}

fn record_checked_out_branch(
    repo: &Path,
    tree: &Worktree,
    branch: &str,
    commit: &str,
) -> Result<()> {
    let tree_ref = format!("{commit}^{{tree}}");
    let marker_commit = snapshot::commit_of(repo, &tree_ref, &[commit], branch)?;
    git(
        repo,
        [
            "update-ref",
            &checked_out_branch_ref(&tree.branch),
            &marker_commit,
        ],
    )
    .map(drop)
}

fn delete_checkout_marker(repo: &Path, tree: &Worktree) -> Result<()> {
    git(
        repo,
        ["update-ref", "-d", &checked_out_branch_ref(&tree.branch)],
    )
    .map(drop)
}

fn recorded_checked_out_branch(repo: &Path, tree: &Worktree) -> Result<Option<String>> {
    let ref_name = checked_out_branch_ref(&tree.branch);
    let branch = git(
        repo,
        ["for-each-ref", "--format=%(contents:subject)", &ref_name],
    )?;
    Ok(Some(branch).filter(|branch| !branch.is_empty()))
}

pub fn update_saved_head(repo: &Path, tree: &Worktree, commit: &str) -> Result<()> {
    git(repo, ["update-ref", &saved_head_ref(&tree.branch), commit]).map(drop)
}

pub fn stage_for_deletion(tree: &Worktree) -> Result<StagedDeletion> {
    Ok(StagedDeletion(match worktree_exists(tree)? {
        true => {
            let name = tree.path.file_name().unwrap_or_default().to_string_lossy();
            let staged_name = format!("{STAGED_DELETE_PREFIX}{name}-{}", now_ms());
            let staged_path = tree.path.with_file_name(staged_name);
            fs::rename(&tree.path, &staged_path)?;
            Some(staged_path)
        }
        false => None,
    }))
}

fn remove_worktree_records(repo: &Path, tree: &Worktree) -> Result<()> {
    while let Some(record) = Record::of(repo, tree)? {
        record.remove()?;
    }
    Ok(())
}

fn detach_missing_worktree(
    repo: &Path,
    tree: &Worktree,
    unsaved_policy: UnsavedPolicy,
) -> Result<Option<StagedDeletion>> {
    if worktree_exists(tree)? {
        return Ok(None);
    }
    ignore_error_on_force_discard(unsaved_policy, remove_worktree_records(repo, tree))?;
    Ok(Some(StagedDeletion(None)))
}

fn detach_worktree(repo: &Path, tree: &Worktree) -> Result<StagedDeletion> {
    let staged = stage_for_deletion(tree)?;
    let force_flags = ["worktree", "remove", "--force", "--force"].map(OsStr::new);
    let args = force_flags.into_iter().chain([tree.path.as_ref()]);
    if let Err(error) = git(repo, args) {
        tracing::debug!("exception.message" = %error, "git didn't know a worktree that was put away");
    }
    Ok(staged)
}

pub fn delete(folder: &Path) -> io::Result<()> {
    let deleted = match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            make_dirs_writable(folder);
            fs::remove_dir_all(folder)
        }
        deleted => deleted,
    };
    match deleted {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        deleted => deleted,
    }
}

fn warn_on_delete_error(deleted: io::Result<()>) {
    if let Err(error) = deleted {
        tracing::warn!("exception.message" = %error, "couldn't delete all of a worktree that was put away");
    }
}

fn make_dirs_writable(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(OWNER_RWX_MODE));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            make_dirs_writable(&entry.path());
        }
    }
}

pub fn cleanup_staged_deletions(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGED_DELETE_PREFIX)
        {
            warn_on_delete_error(delete(&entry.path()));
        }
    }
    Ok(())
}

pub fn delete_saved_refs(repo: &Path, tree: &Worktree) -> Result<()> {
    if !repo.try_exists()? {
        return Ok(());
    }
    git(
        repo,
        ["update-ref", "-d", &uncommitted_snapshot_ref(&tree.branch)],
    )?;
    delete_checkout_marker(repo, tree)?;
    git(repo, ["update-ref", "-d", &saved_head_ref(&tree.branch)]).map(drop)
}

pub fn discard(repo: &Path, tree: &Worktree, has_folder: bool) -> Result<()> {
    let staged = one_at_a_time(repo, || {
        let exists = tree.path.exists();
        let belongs_to_other = exists && !has_folder;
        if repo.exists()
            && !belongs_to_other
            && let Err(error) = save_off_branch_commits(repo, tree)
        {
            tracing::warn!("exception.message" = %error, "a worktree is deleted with commits that may be on no branch");
        }
        let _ = delete_saved_refs(repo, tree);
        let should_remove = exists && has_folder;
        should_remove
            .then(|| detach_worktree(repo, tree))
            .transpose()
    })?;
    if let Some(staged) = staged {
        staged.delete_or_warn();
    }
    Ok(())
}

pub fn restore(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || match prepare_existing_checkout(repo, tree)? {
        true => Ok(()),
        false => recreate_worktree(repo, tree),
    })?;
    snapshot::restore_snapshot(repo, tree)?;
    git(repo, ["update-ref", "-d", &saved_head_ref(&tree.branch)]).map(drop)
}

fn prepare_existing_checkout(repo: &Path, tree: &Worktree) -> Result<bool> {
    let Ok(git_dir) = submodules::folder_of(&tree.path) else {
        return Ok(false);
    };
    let lock = fs::read_to_string(git_dir.join("locked"));
    if lock.is_ok_and(|why| why.trim() == INITIALIZING_LOCK) {
        detach_worktree(repo, tree)?.delete_or_warn();
        return Ok(false);
    }
    checkout_matches_expectations(repo, tree)
}

pub fn checkout_matches_expectations(repo: &Path, tree: &Worktree) -> Result<bool> {
    let Some(branch) = checked_out(tree)? else {
        return Ok(false);
    };
    Ok(branch == tree.branch || Some(branch) == recorded_checked_out_branch(repo, tree)?)
}

pub fn thread_branch_tip_or_saved_head(repo: &Path, tree: &Worktree) -> Result<String> {
    let ended = branch_or_saved_ref(repo, &tree.branch);
    ended
        .and_then(|ref_name| commit_at(repo, &ref_name))
        .ok_or_else(missing_branch_error)
}

fn missing_branch_error() -> GitError {
    let why = "its worktree and branch were deleted, so it can't continue";
    GitError::Git(why.to_owned())
}

fn recreate_worktree(repo: &Path, tree: &Worktree) -> Result<()> {
    remove_worktree_records(repo, tree)?;
    let mut branch =
        recorded_checked_out_branch(repo, tree)?.unwrap_or_else(|| tree.branch.clone());
    let own = branch_ref(&branch);
    let candidates = [saved_head_ref(&tree.branch), own.clone()];
    let commit = candidates
        .iter()
        .find_map(|ref_name| commit_at(repo, ref_name));
    let commit = commit.ok_or_else(missing_branch_error)?;
    let check_checked_out = ["for-each-ref", "--format=%(worktreepath)", &own];
    if !git(repo, check_checked_out)?.is_empty() {
        branch = allocate_fallback_branch(repo, tree);
        record_checked_out_branch(repo, tree, &branch, &commit)?;
    }
    let path: &OsStr = tree.path.as_ref();
    let add = ["worktree", "add", "--quiet"].map(OsStr::new).into_iter();
    if commit_at(repo, &branch_ref(&branch)).is_some() {
        return git(repo, add.chain([path, branch.as_ref()])).map(drop);
    }
    let create_args = ["-b".as_ref(), branch.as_ref(), path, commit.as_ref()];
    git(repo, add.chain(create_args)).map(drop)
}

fn allocate_fallback_branch(repo: &Path, tree: &Worktree) -> String {
    let mut candidates = (2..).map(|suffix| format!("{}-{suffix}", tree.branch));
    let is_free = |name: &String| commit_at(repo, &branch_ref(name)).is_none();
    candidates.find(is_free).expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::{
        super::{inspect, strip_meh_prefix},
        *,
    };
    use crate::repository::{
        fixture::{Repo, commit},
        in_line,
    };
    use std::fs;

    #[test]
    fn work_written_while_a_removal_waits_is_kept() {
        let repo = Repo::new();
        let main = repo.repo();
        let tree = repo.thread("Work");
        let nested = tree.path.join("nested");
        let goes = std::thread::scope(|scope| {
            let going = one_at_a_time(&main, || {
                let going = scope.spawn(|| repo.puts_away(&tree, UnsavedPolicy::SaveAll));
                meh_testing::blocks_until(|| in_line(&main), |in_line| *in_line == 2);
                fs::create_dir(&nested).unwrap();
                git(&nested, ["init", "--quiet"]).unwrap();
                going
            });
            going.join().unwrap()
        });
        assert!(!goes && nested.exists());
    }

    #[test]
    fn deleting_leaves_only_the_branch() {
        let repo = Repo::new();
        let (tree, old) = (repo.thread("Work"), repo.thread("Old"));
        fs::write(tree.path.join("new"), "x").unwrap();
        discard(&repo.repo(), &tree, true).unwrap();
        assert!(repo.puts_away(&old, UnsavedPolicy::SaveAll));
        assert!(
            !git(&repo.repo(), ["for-each-ref", "refs/meh"])
                .unwrap()
                .is_empty()
        );
        discard(&repo.repo(), &old, true).unwrap();
        for tree in [tree, old] {
            assert!(!tree.path.exists());
            assert!(git(&repo.repo(), ["rev-parse", "--verify", &tree.branch]).is_ok());
        }
        assert!(
            git(&repo.repo(), ["for-each-ref", "refs/meh"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn nothing_is_left_to_forget_once_the_repository_is_gone() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        fs::remove_dir_all(repo.repo()).unwrap();
        delete_saved_refs(&repo.repo(), &tree).unwrap();

        fs::create_dir(repo.repo()).unwrap();
        delete_saved_refs(&repo.repo(), &tree).unwrap_err();
    }

    #[test]
    fn a_merged_branch_can_go_and_its_folder_still_come_back_until_the_snapshot_goes() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        commit(&tree.path, "new");
        let merged = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
        let branch = format!("refs/heads/{}", tree.branch);
        let has_branch = || git(&repo.repo(), ["rev-parse", "--verify", &branch]);
        let go = || {
            assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
            assert!(repo.drops_branch(&tree, &merged));
        };
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        assert!(!repo.drops_branch(&tree, "some older commit"));
        assert!(has_branch().is_ok());
        restore(&repo.repo(), &tree).unwrap();

        go();
        assert!(has_branch().is_err());
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("new").exists());

        go();
        delete_saved_refs(&repo.repo(), &tree).unwrap();
        let error = restore(&repo.repo(), &tree).unwrap_err().to_string();
        assert!(
            error.contains("its worktree and branch were deleted"),
            "{error}"
        );
    }

    fn goes_to_another_branch(repo: &Repo, title: &str) -> (Worktree, String) {
        let tree = repo.thread(title);
        commit(&tree.path, "first");
        let other = format!("fix/{title}");
        let switch = ["switch", "--quiet", "-c", &other, "main"];
        git(&tree.path, switch).unwrap();
        (tree, other)
    }

    fn head(tree: &Worktree) -> String {
        git(&tree.path, ["rev-parse", "HEAD"]).unwrap()
    }

    fn refs_of_meh(repo: &Repo) -> String {
        let all = ["for-each-ref", "--format=%(refname)"];
        let all = git(&repo.repo(), all).unwrap();
        let its = all.lines().filter(|name| name.starts_with("refs/meh"));
        its.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_worktree_comes_back_on_the_branch_it_was_on() {
        let repo = Repo::new();
        let main = repo.repo();
        for has_commits in [false, true] {
            let title = format!("other-{has_commits}");
            let (tree, other) = goes_to_another_branch(&repo, &title);
            if has_commits {
                commit(&tree.path, "second");
            }
            fs::write(tree.path.join("staged"), "x").unwrap();
            git(&tree.path, ["add", "staged"]).unwrap();
            fs::write(tree.path.join("README.md"), "changed").unwrap();
            let status = || git(&tree.path, ["status", "--porcelain"]).unwrap();
            let before = (head(&tree), status());
            assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
            for _ in 0..2 {
                restore(&main, &tree).unwrap();
                assert_eq!(checked_out(&tree).unwrap().as_ref(), Some(&other));
                assert_eq!((head(&tree), status()), before);
                assert!(!tree.path.join("first").exists());
            }
            assert!(commit_at(&main, &branch_ref(&tree.branch)).is_some());
            delete_saved_refs(&main, &tree).unwrap();
            assert_eq!(refs_of_meh(&repo), "");
        }
    }

    #[test]
    fn a_worktree_comes_back_on_its_own_branch_once_it_left_the_other() {
        let repo = Repo::new();
        let (tree, _) = goes_to_another_branch(&repo, "back");
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        restore(&repo.repo(), &tree).unwrap();
        git(&tree.path, ["switch", "--quiet", &tree.branch]).unwrap();
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(checked_out(&tree).unwrap().as_ref(), Some(&tree.branch));
    }

    #[test]
    fn the_branch_a_worktree_was_on_comes_back_if_it_was_deleted() {
        let repo = Repo::new();
        let (tree, other) = goes_to_another_branch(&repo, "deleted");
        commit(&tree.path, "second");
        let ended = head(&tree);
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        git(&repo.repo(), ["branch", "--quiet", "-D", &other]).unwrap();
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(checked_out(&tree).unwrap(), Some(other));
        assert_eq!(head(&tree), ended);
    }

    #[test]
    fn a_worktree_comes_back_on_a_new_branch_while_its_own_is_checked_out_elsewhere() {
        let repo = Repo::new();
        let main = repo.repo();
        let (tree, other) = goes_to_another_branch(&repo, "busy");
        commit(&tree.path, "second");
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        let ended = commit_at(&main, &branch_ref(&other));
        git(&main, ["switch", "--quiet", &other]).unwrap();
        commit(&main, "theirs");
        let new = format!("{}-2", tree.branch);
        for _ in 0..2 {
            restore(&main, &tree).unwrap();
            assert_eq!(checked_out(&tree).unwrap().as_ref(), Some(&new));
            assert_eq!(Some(head(&tree)), ended);
        }
        commit(&tree.path, "third");
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        restore(&main, &tree).unwrap();
        assert_eq!(checked_out(&tree).unwrap(), Some(new));
        assert!(tree.path.join("third").exists());
    }

    #[test]
    fn git_finds_nothing_wrong_once_the_branch_a_worktree_was_on_is_deleted() {
        let repo = Repo::new();
        let (tree, other) = goes_to_another_branch(&repo, "merged");
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        git(&repo.repo(), ["branch", "--quiet", "-D", &other]).unwrap();
        git(&repo.repo(), ["fsck"]).unwrap();
    }

    #[test]
    fn a_removal_nobody_noted_doesnt_change_where_it_ended() {
        let repo = Repo::new();
        let main = repo.repo();
        let (tree, other) = goes_to_another_branch(&repo, "noted");
        commit(&tree.path, "second");
        let ended = head(&tree);
        for _ in 0..2 {
            assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
            assert_eq!(
                commit_at(&main, &saved_head_ref(&tree.branch)).as_ref(),
                Some(&ended)
            );
        }
        restore(&main, &tree).unwrap();
        assert_eq!(checked_out(&tree).unwrap().as_ref(), Some(&other));

        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        discard(&main, &tree, false).unwrap();
        assert_eq!(commit_at(&main, &branch_ref(&other)), Some(ended));
        assert_eq!(refs_of_meh(&repo), "");
    }

    #[test]
    fn a_removal_cut_short_remembers_the_branch_it_was_on() {
        let repo = Repo::new();
        let (tree, other) = goes_to_another_branch(&repo, "short");
        commit(&tree.path, "second");
        stage_for_deletion(&tree).unwrap().delete().unwrap();
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(checked_out(&tree).unwrap(), Some(other));
    }

    #[test]
    fn whats_read_only_goes_too_and_what_stays_behind_is_deleted_later() {
        let repo = Repo::new();
        let tree = repo.thread("Cache");
        let cache = tree.path.join("cache");
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join(".gitignore"), "*").unwrap();
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o500)).unwrap();
        let trees = tree.path.parent().unwrap();
        let there = || fs::read_dir(trees).unwrap().count();

        let staged = prepare_removal(&repo.repo(), &tree, UnsavedPolicy::SaveAll, false).unwrap();
        assert!(!tree.path.exists() && there() == 1);
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("README.md").exists(), "it isn't in the way");
        drop(staged);
        cleanup_staged_deletions(trees).unwrap();
        assert!(tree.path.exists() && there() == 1);
    }

    #[test]
    fn a_worktree_that_was_already_moved_away_or_that_git_forgot_can_still_go() {
        let repo = Repo::new();
        let records = repo.repo().join(".git/worktrees");
        let (moved, forgotten) = (repo.thread("Moved"), repo.thread("Forgotten"));
        for tree in [&moved, &forgotten] {
            commit(&tree.path, "work");
        }
        fs::rename(&moved.path, repo.dir.join("elsewhere")).unwrap();
        assert!(repo.puts_away(&moved, UnsavedPolicy::SaveAll));

        fs::remove_dir_all(records.join(strip_meh_prefix(&forgotten.branch))).unwrap();
        assert!(
            inspect(&repo.repo(), &forgotten)
                .unwrap()
                .unsaved
                .uncommitted
        );
        assert!(
            !repo.puts_away(&forgotten, UnsavedPolicy::SaveAll),
            "nobody can tell"
        );
        assert!(repo.puts_away(&forgotten, UnsavedPolicy::ForceDiscard));

        assert!(!records.join("moved").exists());
        for tree in [&moved, &forgotten] {
            restore(&repo.repo(), tree).unwrap();
            assert!(tree.path.join("work").exists());
        }
    }

    #[test]
    fn a_missing_folder_never_costs_commits_or_what_only_git_still_has() {
        let repo = Repo::new();
        let main = repo.repo();
        let (merged, detached) = (repo.thread("Merged"), repo.thread("Detached"));
        let head = |tree: &Worktree| git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
        commit(&merged.path, "merged");
        let merged_at = head(&merged);
        assert!(repo.puts_away(&merged, UnsavedPolicy::SaveAll));
        restore(&main, &merged).unwrap();
        commit(&merged.path, "later");
        let later = head(&merged);
        fs::remove_dir_all(&merged.path).unwrap();
        assert!(repo.puts_away(&merged, UnsavedPolicy::SaveAll));
        assert!(!repo.drops_branch(&merged, &merged_at));
        restore(&main, &merged).unwrap();
        assert_eq!(head(&merged), later);

        fs::write(merged.path.join("staged"), "x").unwrap();
        git(&merged.path, ["add", "staged"]).unwrap();
        git(&detached.path, ["checkout", "--quiet", "--detach"]).unwrap();
        commit(&detached.path, "on-no-branch");
        let only_there = head(&detached);
        for tree in [&merged, &detached] {
            let moved = repo.dir.join("moved");
            fs::rename(&tree.path, &moved).unwrap();
            assert!(inspect(&main, tree).unwrap().unsaved.uncommitted);
            assert!(!repo.puts_away(tree, UnsavedPolicy::SaveAll));
            fs::rename(&moved, &tree.path).unwrap();
        }
        assert_eq!(head(&detached), only_there);
        fs::remove_dir_all(&detached.path).unwrap();
        assert!(repo.puts_away(&detached, UnsavedPolicy::ForceDiscard));
        let has_it = ["branch", "--contains", &only_there];
        assert_eq!(
            commit_at(&main, &saved_head_ref(&detached.branch)).as_ref(),
            Some(&only_there)
        );
        delete_saved_refs(&main, &detached).unwrap();
        assert!(!git(&main, has_it).unwrap().is_empty());
    }

    #[test]
    fn a_deleted_worktree_leaves_its_commits_on_a_branch() {
        let repo = Repo::new();
        type Goes = fn(&Repo, &Worktree);
        let goes: [(&str, Goes); 3] = [
            ("Deleted", |repo, tree| {
                discard(&repo.repo(), tree, true).unwrap()
            }),
            ("Gone before", |repo, tree| {
                fs::remove_dir_all(&tree.path).unwrap();
                discard(&repo.repo(), tree, true).unwrap();
            }),
            ("Given up", |repo, tree| {
                fs::remove_dir_all(&tree.path).unwrap();
                assert!(repo.puts_away(tree, UnsavedPolicy::ForceDiscard));
            }),
        ];
        for (title, goes) in goes {
            for comes_back in [false, true] {
                let tree = repo.thread(title);
                git(&tree.path, ["checkout", "--quiet", "--detach"]).unwrap();
                commit(&tree.path, "on-no-branch");
                let only_there = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
                if comes_back {
                    git(&tree.path, ["checkout", "--quiet", &tree.branch]).unwrap();
                }
                goes(&repo, &tree);
                assert!(!tree.path.exists());
                let has_it = ["branch", "--contains", &only_there];
                let has_it = git(&repo.repo(), has_it).unwrap();
                assert!(!has_it.is_empty(), "{title}, {comes_back}");
            }
        }
    }

    #[test]
    fn a_save_that_failed_is_tried_again_until_its_given_up() {
        let repo = Repo::new();
        let tree = repo.thread("Busy");
        fs::write(tree.path.join("new"), "x").unwrap();
        git(&tree.path, ["add", "new"]).unwrap();
        fs::write(tree.path.join("new"), "later").unwrap();
        let lock = submodules::folder_of(&tree.path)
            .unwrap()
            .join("index.lock");
        fs::write(&lock, "").unwrap();
        let goes = |on_unsaved| prepare_removal(&repo.repo(), &tree, on_unsaved, false);
        assert!(goes(UnsavedPolicy::BestEffort).is_err());
        assert!(tree.path.exists());
        goes(UnsavedPolicy::ForceDiscard)
            .unwrap()
            .unwrap()
            .delete()
            .unwrap();
        restore(&repo.repo(), &tree).unwrap();
        let new = fs::read_to_string(tree.path.join("new")).unwrap();
        assert_eq!(new, "later", "what could be saved");
    }

    #[test]
    fn what_you_delete_goes_also_when_its_repository_is_gone() {
        let repo = Repo::new();
        let (tree, orphan) = (repo.thread("Alone"), repo.thread("Orphan"));
        git(&orphan.path, ["switch", "--quiet", "--orphan", "empty"]).unwrap();
        assert!(repo.puts_away(&orphan, UnsavedPolicy::ForceDiscard));
        fs::rename(repo.repo(), repo.dir.join("elsewhere")).unwrap();
        assert!(!repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        assert!(repo.puts_away(&tree, UnsavedPolicy::ForceDiscard));
        assert!(!tree.path.exists() && !orphan.path.exists());
    }

    #[test]
    fn an_old_leftover_isnt_taken_for_a_removal_that_was_cut_short() {
        let repo = Repo::new();
        let tree = repo.thread("Left");
        fs::write(tree.path.join("staged"), "x").unwrap();
        git(&tree.path, ["add", "staged"]).unwrap();
        let name = strip_meh_prefix(&tree.branch);
        fs::create_dir(
            tree.path
                .with_file_name(format!("{STAGED_DELETE_PREFIX}{name}-1")),
        )
        .unwrap();
        fs::rename(&tree.path, repo.dir.join("elsewhere")).unwrap();
        assert!(!repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        let link = repo.repo().join(format!(".git/worktrees/{name}/gitdir"));
        fs::write(link, format!("../../../../trees/{name}/.git")).unwrap();
        assert!(
            !repo.puts_away(&tree, UnsavedPolicy::SaveAll),
            "a relative path"
        );
    }

    #[test]
    fn a_removal_that_was_cut_short_goes_on() {
        let repo = Repo::new();
        let tree = repo.thread("Cut short");
        fs::write(tree.path.join("staged"), "x").unwrap();
        git(&tree.path, ["add", "staged"]).unwrap();
        assert!(snapshot::save(&repo.repo(), &tree).unwrap());
        record_head_ref(&repo.repo(), &tree).unwrap();
        let left = format!(
            "{STAGED_DELETE_PREFIX}{}-{}",
            strip_meh_prefix(&tree.branch),
            now_ms() + 1
        );
        fs::rename(&tree.path, tree.path.with_file_name(left)).unwrap();
        assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("staged").exists());
    }

    #[test]
    fn a_worktree_on_a_disk_thats_away_is_never_taken_for_deleted() {
        let repo = Repo::new();
        let tree = repo.thread("Away");
        let trees = tree.path.parent().unwrap();
        let away = repo.dir.join("away");
        fs::rename(trees, &away).unwrap();
        assert!(matches!(
            inspect(&repo.repo(), &tree),
            Err(GitError::Unreachable(_))
        ));
        assert!(matches!(
            prepare_removal(&repo.repo(), &tree, UnsavedPolicy::ForceDiscard, false),
            Err(GitError::Unreachable(_))
        ));
        std::os::unix::fs::symlink(repo.dir.join("unmounted"), trees).unwrap();
        assert!(matches!(
            inspect(&repo.repo(), &tree),
            Err(GitError::Unreachable(_))
        ));
        assert!(matches!(
            prepare_removal(&repo.repo(), &tree, UnsavedPolicy::ForceDiscard, false),
            Err(GitError::Unreachable(_))
        ));
        fs::remove_file(trees).unwrap();
        fs::rename(&away, trees).unwrap();
        assert!(!inspect(&repo.repo(), &tree).unwrap().unsaved.uncommitted);
    }

    #[test]
    fn a_returning_checkout_is_not_deleted_when_inspected_as_missing() {
        let repo = Repo::new();
        let tree = repo.thread("Returning");
        let draft = tree.path.join("draft.txt");
        fs::write(&draft, "unsaved").unwrap();
        assert!(
            detach_missing_worktree(&repo.repo(), &tree, UnsavedPolicy::SaveAll)
                .unwrap()
                .is_none()
        );
        assert_eq!(fs::read_to_string(&draft).unwrap(), "unsaved");

        fs::remove_dir_all(&tree.path).unwrap();
        assert!(
            detach_missing_worktree(&repo.repo(), &tree, UnsavedPolicy::SaveAll)
                .unwrap()
                .is_some()
        );
        let record = repo
            .repo()
            .join(".git/worktrees")
            .join(strip_meh_prefix(&tree.branch));
        assert!(!record.exists());

        let not_a_repo = repo.dir.join("not-a-repo");
        fs::create_dir(&not_a_repo).unwrap();
        assert!(detach_missing_worktree(&not_a_repo, &tree, UnsavedPolicy::SaveAll).is_err());
    }

    #[test]
    fn restoring_one_missing_worktree_preserves_another_missing_worktrees_staged_record() {
        let repo = Repo::new();
        let (clean, dirty) = (repo.thread("Clean"), repo.thread("Dirty"));
        fs::write(dirty.path.join("staged.txt"), "keep").unwrap();
        git(&dirty.path, ["add", "staged.txt"]).unwrap();
        fs::remove_dir_all(&clean.path).unwrap();
        fs::remove_dir_all(&dirty.path).unwrap();

        assert!(repo.puts_away(&clean, UnsavedPolicy::SaveAll));
        restore(&repo.repo(), &clean).unwrap();
        assert!(clean.path.exists());
        assert!(inspect(&repo.repo(), &dirty).unwrap().unsaved.uncommitted);
        assert!(!repo.puts_away(&dirty, UnsavedPolicy::SaveAll));
    }

    #[test]
    fn a_locked_worktree_stays_until_its_archived() {
        let repo = Repo::new();
        let tree = repo.thread("Locked");
        let path = tree.path.to_str().unwrap();
        git(&repo.repo(), ["worktree", "lock", path]).unwrap();
        assert!(!repo.puts_away(&tree, UnsavedPolicy::SaveAll));
        assert!(repo.puts_away(&tree, UnsavedPolicy::BestEffort));
        restore(&repo.repo(), &tree).unwrap();
    }

    #[test]
    fn coming_back_goes_on_from_wherever_it_stopped() {
        let repo = Repo::new();
        let main = repo.repo();
        for stopped_at in ["snapshot", "checkout"] {
            let tree = repo.thread(stopped_at);
            fs::write(tree.path.join("README.md"), "changed").unwrap();
            fs::write(tree.path.join("new"), "new").unwrap();
            assert!(repo.puts_away(&tree, UnsavedPolicy::SaveAll));
            let own = main
                .join(".git/worktrees")
                .join(strip_meh_prefix(&tree.branch));
            if stopped_at == "snapshot" {
                recreate_worktree(&main, &tree).unwrap();
            } else {
                let path = tree.path.to_str().unwrap();
                let add = ["worktree", "add", "--quiet", "--no-checkout", path];
                git(&main, add.into_iter().chain([&*tree.branch])).unwrap();
                fs::write(own.join("locked"), INITIALIZING_LOCK).unwrap();
            }
            for _ in 0..2 {
                restore(&main, &tree).unwrap();
                let read = |file: &str| fs::read_to_string(tree.path.join(file)).unwrap();
                assert_eq!(
                    (read("README.md"), read("new")),
                    ("changed".into(), "new".into())
                );
            }
            assert_eq!(
                commit_at(&main, &uncommitted_snapshot_ref(&tree.branch)),
                None
            );
        }
    }
}
