use super::{
    OnUnsaved, Worktree, checked_out, kept, look, look::is_there, off_branch, own_branch,
    record::Record, snapshot, submodules, uncommitted,
};
use crate::{
    git::{GitError, Result, commit_at, git},
    now_ms,
    repository::{descends, one_at_a_time},
};
use std::{
    ffi::OsStr,
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

pub const LEAVING: &str = ".leaving-";
const MAIN: &str = "refs/remotes/origin/HEAD";
const IS_BEING_ADDED: &str = "initializing";
const FULL_ACCESS: u32 = 0o700;

#[must_use]
pub struct Leaving(Option<PathBuf>);

impl Leaving {
    pub fn delete_or_leave(self) {
        or_leave(self.delete());
    }

    pub fn delete(self) -> io::Result<()> {
        self.0.map_or(Ok(()), |folder| delete(&folder))
    }
}

pub fn put_away(
    repo: &Path,
    tree: &Worktree,
    on_unsaved: OnUnsaved,
    is_chat: bool,
) -> Result<Option<Leaving>> {
    one_at_a_time(repo, || {
        if !is_saved(repo, tree, on_unsaved, is_chat)? {
            return Ok(None);
        }
        or_go(on_unsaved, keep_where_it_ended(repo, tree))?;
        take_out(repo, tree).map(Some)
    })
}

fn or_go(on_unsaved: OnUnsaved, saved: Result<()>) -> Result<()> {
    match saved {
        Err(error) if on_unsaved == OnUnsaved::GoAnyway => {
            tracing::warn!("exception.message" = %error, "a worktree goes without all of its work");
            Ok(())
        }
        saved => saved,
    }
}

pub fn is_saved(
    repo: &Path,
    tree: &Worktree,
    on_unsaved: OnUnsaved,
    is_chat: bool,
) -> Result<bool> {
    let look = look(repo, tree)?;
    if look.loses_nothing(is_chat) {
        return Ok(true);
    }
    let is_all_saved = match look.can_all_be_saved(is_chat) {
        true => snapshot::save(repo, tree),
        false => Ok(false),
    };
    let may_lose_some = match on_unsaved {
        OnUnsaved::Save => false,
        OnUnsaved::SaveSome => is_all_saved.is_ok(),
        OnUnsaved::GoAnyway => true,
    };
    if !may_lose_some || matches!(is_all_saved, Ok(true)) {
        return is_all_saved;
    }
    if is_there(tree)? {
        or_go(on_unsaved, off_branch::give_branches(tree))?;
        or_go(on_unsaved, snapshot::save_some(repo, tree, is_chat))?;
    }
    Ok(true)
}

fn keep_where_it_ended(repo: &Path, tree: &Worktree) -> Result<()> {
    let ended = match submodules::folder_of(&tree.path) {
        Ok(_) => Some(git(&tree.path, ["rev-parse", "--verify", "HEAD"])?),
        Err(GitError::Git(_)) => match Record::of(repo, tree)? {
            Some(record) => Some(record.head()?),
            None => commit_at(repo, &own_branch(&tree.branch)),
        },
        Err(error) => return Err(error),
    };
    match ended {
        Some(commit) => keep(repo, tree, &commit),
        None => Ok(()),
    }
}

pub fn keep(repo: &Path, tree: &Worktree, commit: &str) -> Result<()> {
    git(repo, ["update-ref", &kept(&tree.branch), commit]).map(drop)
}

pub fn move_aside(tree: &Worktree) -> Result<Leaving> {
    Ok(Leaving(match is_there(tree)? {
        true => {
            let name = tree.path.file_name().unwrap_or_default().to_string_lossy();
            let to = format!("{LEAVING}{name}-{}", now_ms());
            let to = tree.path.with_file_name(to);
            fs::rename(&tree.path, &to)?;
            Some(to)
        }
        false => None,
    }))
}

fn take_out(repo: &Path, tree: &Worktree) -> Result<Leaving> {
    let leaving = move_aside(tree)?;
    let also_if_locked = ["worktree", "remove", "--force", "--force"].map(OsStr::new);
    let args = also_if_locked.into_iter().chain([tree.path.as_ref()]);
    if let Err(error) = git(repo, args) {
        tracing::debug!("exception.message" = %error, "git didn't know a worktree that was put away");
    }
    Ok(leaving)
}

pub fn delete(folder: &Path) -> io::Result<()> {
    let deleted = match fs::remove_dir_all(folder) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            open_up(folder);
            fs::remove_dir_all(folder)
        }
        deleted => deleted,
    };
    match deleted {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        deleted => deleted,
    }
}

fn or_leave(deleted: io::Result<()>) {
    if let Err(error) = deleted {
        tracing::warn!("exception.message" = %error, "couldn't delete all of a worktree that was put away");
    }
}

fn open_up(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(FULL_ACCESS));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            open_up(&entry.path());
        }
    }
}

pub fn delete_whats_left(root: &Path) -> io::Result<()> {
    let all = match fs::read_dir(root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for entry in all {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(LEAVING) {
            or_leave(delete(&entry.path()));
        }
    }
    Ok(())
}

pub fn drop_branch_merged_at(repo: &Path, tree: &Worktree, commit: &str) -> Result<()> {
    one_at_a_time(repo, || {
        let ends = [kept(&tree.branch), own_branch(&tree.branch)];
        if ends
            .iter()
            .any(|end| commit_at(repo, end).as_deref() != Some(commit))
        {
            return Ok(());
        }
        git(repo, ["branch", "--quiet", "-D", &tree.branch]).map(drop)
    })
}

pub fn forget(repo: &Path, tree: &Worktree) -> Result<()> {
    if !repo.try_exists()? {
        return Ok(());
    }
    if let Some(ended) = commit_at(repo, &kept(&tree.branch))
        && descends(repo, &ended, MAIN) == Some(true)
        && let Err(error) = drop_branch_merged_at(repo, tree, &ended)
    {
        tracing::warn!("exception.message" = %error, "couldn't delete a branch that is in main");
    }
    forget_saved(repo, tree)
}

fn forget_saved(repo: &Path, tree: &Worktree) -> Result<()> {
    git(repo, ["update-ref", "-d", &uncommitted(&tree.branch)])?;
    git(repo, ["update-ref", "-d", &kept(&tree.branch)]).map(drop)
}

pub fn discard(repo: &Path, tree: &Worktree) -> Result<()> {
    let _ = forget_saved(repo, tree);
    if tree.path.exists() {
        one_at_a_time(repo, || take_out(repo, tree))?.delete_or_leave();
    }
    Ok(())
}

pub fn restore(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || match was_added_again(repo, tree)? {
        true => Ok(()),
        false => add_again(repo, tree),
    })?;
    snapshot::bring_back(repo, tree)
}

fn was_added_again(repo: &Path, tree: &Worktree) -> Result<bool> {
    let Ok(own) = submodules::folder_of(&tree.path) else {
        return Ok(false);
    };
    let lock = fs::read_to_string(own.join("locked"));
    if lock.is_ok_and(|why| why.trim() == IS_BEING_ADDED) {
        take_out(repo, tree)?.delete_or_leave();
        return Ok(false);
    }
    Ok(checked_out(tree)?.as_ref() == Some(&tree.branch))
}

pub fn comes_back_at(repo: &Path, tree: &Worktree) -> Result<String> {
    let mut there = [own_branch(&tree.branch), kept(&tree.branch)].into_iter();
    let found = there.find(|its| commit_at(repo, its).is_some());
    found.ok_or_else(|| {
        let why = "its worktree was cleaned up and its branch is gone, so it can't go on";
        GitError::Git(why.to_owned())
    })
}

fn add_again(repo: &Path, tree: &Worktree) -> Result<()> {
    git(repo, ["worktree", "prune"])?;
    let at = comes_back_at(repo, tree)?;
    let path: &OsStr = tree.path.as_ref();
    let add = ["worktree", "add", "--quiet"].map(OsStr::new).into_iter();
    let branch: &OsStr = tree.branch.as_ref();
    if at == own_branch(&tree.branch) {
        return git(repo, add.chain([path, branch])).map(drop);
    }
    git(repo, add.chain(["-b".as_ref(), branch, path, at.as_ref()])).map(drop)
}

#[cfg(test)]
mod tests {
    use super::{super::own_name, *};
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
                let going = scope.spawn(|| repo.puts_away(&tree, OnUnsaved::Save));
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
        discard(&repo.repo(), &tree).unwrap();
        assert!(repo.puts_away(&old, OnUnsaved::Save));
        assert!(
            !git(&repo.repo(), ["for-each-ref", "refs/meh"])
                .unwrap()
                .is_empty()
        );
        discard(&repo.repo(), &old).unwrap();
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
    fn a_local_branch_goes_with_what_was_saved_if_all_of_it_is_in_the_remotes_main() {
        let repo = Repo::new();
        let main = repo.repo();
        let run = |args: &str| git(&main, args.split(' ')).unwrap();
        let [merged, only_here, moved_on, in_use, deleted] =
            ["Merged", "Only-here", "Moved-on", "In-use", "Deleted"].map(|title| {
                let tree = repo.thread(title);
                commit(&tree.path, title);
                assert!(repo.puts_away(&tree, OnUnsaved::Save));
                tree
            });
        run(&format!(
            "push --quiet origin {0}:{0}",
            own_branch(&merged.branch)
        ));
        for tree in [&merged, &moved_on, &in_use, &deleted] {
            run(&format!("merge --quiet --no-edit {}", tree.branch));
        }
        run("push --quiet origin main");
        run("remote set-head origin main");
        run(&format!("merge --quiet --no-edit {}", only_here.branch));
        run(&format!("branch --force {} main", moved_on.branch));
        run(&format!(
            "worktree add --quiet ../elsewhere {}",
            in_use.branch
        ));

        for tree in [&merged, &only_here, &moved_on, &in_use] {
            forget(&main, tree).unwrap();
            assert!(commit_at(&main, &kept(&tree.branch)).is_none());
        }
        discard(&main, &deleted).unwrap();
        let is_there = |tree: &Worktree| commit_at(&main, &own_branch(&tree.branch)).is_some();
        assert!(!is_there(&merged));
        assert!([&only_here, &moved_on, &in_use, &deleted].map(is_there) == [true; 4]);
        let on_the_remote = run(&format!("ls-remote --heads origin {}", merged.branch));
        assert!(on_the_remote.contains(&merged.branch), "{on_the_remote}");
    }

    #[test]
    fn nothing_is_left_to_forget_once_the_repository_is_gone() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        fs::remove_dir_all(repo.repo()).unwrap();
        forget(&repo.repo(), &tree).unwrap();

        fs::create_dir(repo.repo()).unwrap();
        forget(&repo.repo(), &tree).unwrap_err();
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
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            drop_branch_merged_at(&repo.repo(), &tree, &merged).unwrap();
        };
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        drop_branch_merged_at(&repo.repo(), &tree, "some older commit").unwrap();
        assert!(has_branch().is_ok());
        restore(&repo.repo(), &tree).unwrap();

        go();
        assert!(has_branch().is_err());
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("new").exists());

        go();
        forget(&repo.repo(), &tree).unwrap();
        let error = restore(&repo.repo(), &tree).unwrap_err().to_string();
        assert!(error.contains("its branch is gone"), "{error}");
    }

    #[test]
    fn a_removed_folder_comes_back_even_without_its_branch() {
        let repo = Repo::new();
        let tree = repo.thread("Back");
        commit(&tree.path, "work.txt");
        for delete_branch in [false, true] {
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            assert!(!tree.path.exists());
            if delete_branch {
                git(&repo.repo(), ["branch", "--quiet", "-D", &tree.branch]).unwrap();
            }
            restore(&repo.repo(), &tree).unwrap();
            assert!(tree.path.join("work.txt").exists());
        }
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

        let leaving = put_away(&repo.repo(), &tree, OnUnsaved::Save, false).unwrap();
        assert!(!tree.path.exists() && there() == 1);
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("README.md").exists(), "it isn't in the way");
        drop(leaving);
        delete_whats_left(trees).unwrap();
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
        assert!(repo.puts_away(&moved, OnUnsaved::Save));

        fs::remove_dir_all(records.join(own_name(&forgotten.branch))).unwrap();
        assert!(look(&repo.repo(), &forgotten).unwrap().unsaved.uncommitted);
        assert!(
            !repo.puts_away(&forgotten, OnUnsaved::Save),
            "nobody can tell"
        );
        assert!(repo.puts_away(&forgotten, OnUnsaved::GoAnyway));

        assert!(!records.join("moved").exists());
        for tree in [&moved, &forgotten] {
            drop_branch_merged_at(&repo.repo(), tree, "another commit").unwrap();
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
        assert!(repo.puts_away(&merged, OnUnsaved::Save));
        restore(&main, &merged).unwrap();
        commit(&merged.path, "later");
        let later = head(&merged);
        fs::remove_dir_all(&merged.path).unwrap();
        assert!(repo.puts_away(&merged, OnUnsaved::Save));
        drop_branch_merged_at(&main, &merged, &merged_at).unwrap();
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
            assert!(look(&main, tree).unwrap().unsaved.uncommitted);
            assert!(!repo.puts_away(tree, OnUnsaved::Save));
            fs::rename(&moved, &tree.path).unwrap();
        }
        assert_eq!(head(&detached), only_there);
        fs::remove_dir_all(&detached.path).unwrap();
        assert!(repo.puts_away(&detached, OnUnsaved::GoAnyway));
        assert_eq!(commit_at(&main, &kept(&detached.branch)), Some(only_there));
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
        let goes = |on_unsaved| put_away(&repo.repo(), &tree, on_unsaved, false);
        assert!(goes(OnUnsaved::SaveSome).is_err());
        assert!(tree.path.exists());
        goes(OnUnsaved::GoAnyway)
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
        assert!(repo.puts_away(&orphan, OnUnsaved::GoAnyway));
        fs::rename(repo.repo(), repo.dir.join("elsewhere")).unwrap();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        assert!(repo.puts_away(&tree, OnUnsaved::GoAnyway));
        assert!(!tree.path.exists() && !orphan.path.exists());
    }

    #[test]
    fn an_old_leftover_isnt_taken_for_a_removal_that_was_cut_short() {
        let repo = Repo::new();
        let tree = repo.thread("Left");
        fs::write(tree.path.join("staged"), "x").unwrap();
        git(&tree.path, ["add", "staged"]).unwrap();
        let name = own_name(&tree.branch);
        fs::create_dir(tree.path.with_file_name(format!("{LEAVING}{name}-1"))).unwrap();
        fs::rename(&tree.path, repo.dir.join("elsewhere")).unwrap();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        let link = repo.repo().join(format!(".git/worktrees/{name}/gitdir"));
        fs::write(link, format!("../../../../trees/{name}/.git")).unwrap();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save), "a relative path");
    }

    #[test]
    fn a_removal_that_was_cut_short_goes_on() {
        let repo = Repo::new();
        let tree = repo.thread("Cut short");
        fs::write(tree.path.join("staged"), "x").unwrap();
        git(&tree.path, ["add", "staged"]).unwrap();
        assert!(snapshot::save(&repo.repo(), &tree).unwrap());
        keep_where_it_ended(&repo.repo(), &tree).unwrap();
        let left = format!("{LEAVING}{}-{}", own_name(&tree.branch), now_ms() + 1);
        fs::rename(&tree.path, tree.path.with_file_name(left)).unwrap();
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        restore(&repo.repo(), &tree).unwrap();
        assert!(tree.path.join("staged").exists());
    }

    #[test]
    fn a_worktree_on_a_disk_thats_away_is_never_taken_for_deleted() {
        let repo = Repo::new();
        let tree = repo.thread("Away");
        let trees = tree.path.parent().unwrap();
        fs::rename(trees, repo.dir.join("away")).unwrap();
        assert!(look(&repo.repo(), &tree).is_err());
        assert!(put_away(&repo.repo(), &tree, OnUnsaved::GoAnyway, false).is_err());
        fs::rename(repo.dir.join("away"), trees).unwrap();
        assert!(!look(&repo.repo(), &tree).unwrap().unsaved.uncommitted);
    }

    #[test]
    fn a_locked_worktree_stays_until_its_archived() {
        let repo = Repo::new();
        let tree = repo.thread("Locked");
        let path = tree.path.to_str().unwrap();
        git(&repo.repo(), ["worktree", "lock", path]).unwrap();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        assert!(repo.puts_away(&tree, OnUnsaved::SaveSome));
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
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            let own = main.join(".git/worktrees").join(own_name(&tree.branch));
            if stopped_at == "snapshot" {
                add_again(&main, &tree).unwrap();
            } else {
                let path = tree.path.to_str().unwrap();
                let add = ["worktree", "add", "--quiet", "--no-checkout", path];
                git(&main, add.into_iter().chain([&*tree.branch])).unwrap();
                fs::write(own.join("locked"), IS_BEING_ADDED).unwrap();
            }
            for _ in 0..2 {
                restore(&main, &tree).unwrap();
                let read = |file: &str| fs::read_to_string(tree.path.join(file)).unwrap();
                assert_eq!(
                    (read("README.md"), read("new")),
                    ("changed".into(), "new".into())
                );
            }
            assert_eq!(commit_at(&main, &uncommitted(&tree.branch)), None);
        }
    }
}
