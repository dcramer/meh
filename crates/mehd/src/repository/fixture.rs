use crate::{
    git::git,
    habitat::{
        ArchivedWorktree, UnsavedPolicy, Worktree, create_worktree as create, drop_merged,
        prepare_removal,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Repo {
    pub dir: meh_testing::TestDir,
}

impl Repo {
    pub fn new() -> Self {
        let dir = meh_testing::TestDir::new();
        fs::create_dir_all(dir.join("repo")).unwrap();
        fs::create_dir_all(dir.join("trees")).unwrap();
        let repo = Self { dir };
        git(
            &repo.dir,
            [
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                "remote.git",
            ],
        )
        .unwrap();
        git(&repo.repo(), ["init", "--quiet", "--initial-branch=main"]).unwrap();
        give_identity(&repo.repo());
        commit(&repo.repo(), "README.md");
        let remote = repo.dir.join("remote.git");
        git(
            &repo.repo(),
            ["remote", "add", "origin", remote.to_str().unwrap()],
        )
        .unwrap();
        git(&repo.repo(), ["push", "--quiet", "origin", "main"]).unwrap();
        repo
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    pub fn thread(&self, title: &str) -> Worktree {
        create(&self.repo(), &self.dir.join("trees"), title, "main").unwrap()
    }

    pub fn puts_away(&self, tree: &Worktree, unsaved_policy: UnsavedPolicy) -> bool {
        let staged = prepare_removal(&self.repo(), tree, unsaved_policy, false).unwrap();
        staged.map(|staged| staged.delete().unwrap()).is_some()
    }

    pub fn drops_branch(&self, tree: &Worktree, merged_at: &str) -> bool {
        let its = ArchivedWorktree {
            tree: tree.clone(),
            merged_at: vec![merged_at.to_owned()],
        };
        drop_merged(&self.repo(), &[its]).unwrap() == 1
    }
}

pub fn words_in(branch: &str) -> &str {
    let name = branch.strip_prefix("meh/").unwrap();
    name.split_once('-').unwrap().1
}

const IDENTITY: &str = "[user]
name = Test
email = test@example.com
\
                        [commit]
gpgsign = false
[tag]
gpgsign = false
";

pub fn give_identity(dir: &Path) {
    let config = ["rev-parse", "--git-path", "config"];
    let config = dir.join(git(dir, config).unwrap());
    let has = fs::read_to_string(&config).unwrap();
    fs::write(config, has + IDENTITY).unwrap();
}

pub fn commit(dir: &Path, file: &str) {
    fs::write(dir.join(file), file).unwrap();
    git(dir, ["add", "--all"]).unwrap();
    git(
        dir,
        [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            file,
        ],
    )
    .unwrap();
}
