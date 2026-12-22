use super::{Worktree, kept, own_branch};
use crate::{
    git::{Result, commit_at, git},
    repository::one_at_a_time,
};
use std::{collections::HashMap, path::Path};

const MAIN: &str = "refs/remotes/origin/HEAD";

pub struct PutAwayTree {
    pub tree: Worktree,
    pub merged_at: Option<String>,
}

struct End {
    commit: String,
    is_in_main: bool,
    is_checked_out: bool,
}

pub fn drop_merged(repo: &Path, put_away: &[PutAwayTree]) -> Result<usize> {
    if !repo.try_exists()? {
        return Ok(0);
    }
    one_at_a_time(repo, || {
        let ends = ends(repo)?;
        let goes = |its: &&PutAwayTree| {
            let branch = ends.get(&own_branch(&its.tree.branch));
            let ended = ends.get(&kept(&its.tree.branch));
            branch.zip(ended).is_some_and(|(branch, ended)| {
                let is_merged = branch.is_in_main || its.merged_at.as_ref() == Some(&branch.commit);
                is_merged && branch.commit == ended.commit && !branch.is_checked_out
            })
        };
        let goes = put_away.iter().filter(goes);
        let goes: Vec<_> = goes.map(|its| &*its.tree.branch).collect();
        if !goes.is_empty() {
            let drop = ["branch", "--quiet", "-D", "--"].into_iter();
            git(repo, drop.chain(goes.iter().copied()))?;
        }
        Ok(goes.len())
    })
}

fn ends(repo: &Path) -> Result<HashMap<String, End>> {
    let ask = |only: &[&str], format: &str| {
        let ask = ["for-each-ref", format].into_iter();
        let those = ["refs/heads", "refs/meh"];
        git(repo, ask.chain(only.iter().copied()).chain(those))
    };
    let mut ends = HashMap::new();
    let all = ask(&[], "--format=%(objectname) %(refname) %(worktreepath)")?;
    for line in all.lines() {
        let mut parts = line.splitn(3, ' ');
        if let (Some(commit), Some(name)) = (parts.next(), parts.next()) {
            let end = End {
                commit: commit.to_owned(),
                is_in_main: false,
                is_checked_out: parts.next().is_some_and(|at| !at.is_empty()),
            };
            ends.insert(name.to_owned(), end);
        }
    }
    if commit_at(repo, MAIN).is_some() {
        for name in ask(&["--merged", MAIN], "--format=%(refname)")?.lines() {
            if let Some(end) = ends.get_mut(name) {
                end.is_in_main = true;
            }
        }
    }
    Ok(ends)
}

#[cfg(test)]
mod tests {
    use super::{super::restore, *};
    use crate::{
        habitat::OnUnsaved,
        repository::fixture::{Repo, commit},
    };

    fn put_away(tree: &Worktree) -> PutAwayTree {
        PutAwayTree {
            tree: tree.clone(),
            merged_at: None,
        }
    }

    #[test]
    fn a_local_branch_goes_once_all_of_it_is_in_the_remotes_main() {
        let repo = Repo::new();
        let main = repo.repo();
        let run = |args: &str| git(&main, args.split(' ')).unwrap();
        let trees = ["Merged", "Only-here", "Moved-on", "In-use"].map(|title| {
            let tree = repo.thread(title);
            commit(&tree.path, title);
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            tree
        });
        let [merged, _, moved_on, in_use] = &trees;
        let all = trees.each_ref().map(put_away);
        let drops = || drop_merged(&main, &all).unwrap();
        let there = || {
            let end = |tree: &Worktree| commit_at(&main, &own_branch(&tree.branch));
            trees.each_ref().map(|tree| end(tree).is_some())
        };
        run(&format!(
            "push --quiet origin {0}:{0}",
            own_branch(&merged.branch)
        ));
        for tree in [merged, moved_on, in_use] {
            run(&format!(
                "merge --quiet --no-edit {}",
                own_branch(&tree.branch)
            ));
        }
        run("remote set-head origin main");
        run(&format!("branch --force {} main", moved_on.branch));
        restore(&main, in_use).unwrap();
        assert_eq!((drops(), there()), (0, [true; 4]), "main isn't pushed yet");

        run("push --quiet origin main");
        assert_eq!((drops(), there()), (1, [false, true, true, true]));
        assert_eq!(drops(), 0);
        let on_the_remote = run(&format!("ls-remote --heads origin {}", merged.branch));
        assert!(on_the_remote.contains(&merged.branch), "{on_the_remote}");

        restore(&main, merged).unwrap();
        assert!(merged.path.join("Merged").exists());
        assert_eq!(there(), [true; 4]);
    }

    #[test]
    fn a_branch_goes_where_its_pull_request_was_merged_as_it_is() {
        let repo = Repo::new();
        let main = repo.repo();
        let tree = repo.thread("Work");
        commit(&tree.path, "work");
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        let ended = commit_at(&main, &kept(&tree.branch)).unwrap();
        let older = commit_at(&main, "main").unwrap();
        assert!(!repo.drops_branch(&tree, &older));
        assert!(repo.drops_branch(&tree, &ended));
        std::fs::remove_dir_all(&main).unwrap();
        assert!(!repo.drops_branch(&tree, &ended));
    }
}
