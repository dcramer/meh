use super::*;
use crate::{
    habitat::worktree::{OnUnsaved, last_worked_in_ms, look, look::Look, restore},
    repository::fixture::{Repo, commit, give_identity},
};
use meh_testing::Folder;
use std::{fs, os::unix::fs::PermissionsExt as _};

pub(crate) struct Project {
    pub repo: Repo,
}

pub struct Thread<'a> {
    project: &'a Project,
    pub tree: Worktree,
}

fn run(dir: &Path, line: &str) {
    let of_a_file = ["-c", "protocol.file.allow=always"];
    git(dir, of_a_file.into_iter().chain(line.split(' '))).unwrap();
}

impl Project {
    pub fn new() -> Self {
        let project = Self { repo: Repo::new() };
        project.publish("inner", |_| {});
        project.publish("sub", |sub| {
            let inner = project.remote("inner");
            run(sub, &format!("submodule --quiet add {inner} inner"));
        });
        let repo = project.repo.repo();
        let sub = project.remote("sub");
        run(&repo, &format!("submodule --quiet add {sub} libs/sub"));
        commit(&repo, "with-submodules");
        run(&repo, "push --quiet origin main");
        project
    }

    fn remote(&self, name: &str) -> String {
        self.repo.dir.join(name).display().to_string() + ".git"
    }

    fn publish(&self, name: &str, add: impl FnOnce(&Path)) {
        let (dir, remote) = (self.repo.dir.join(name), self.remote(name));
        let init = "init --quiet --initial-branch=main";
        run(&self.repo.dir, &format!("{init} --bare {remote}"));
        run(&self.repo.dir, &format!("{init} {name}"));
        give_identity(&dir);
        add(&dir);
        commit(&dir, "file");
        run(&dir, &format!("remote add origin {remote}"));
        run(&dir, "push --quiet origin main");
    }

    fn thread(&self, title: &str) -> Thread<'_> {
        let tree = self.repo.thread(title);
        Thread {
            project: self,
            tree,
        }
    }

    pub fn with_submodules(&self, title: &str) -> Thread<'_> {
        let thread = self.thread(title);
        run(
            &thread.tree.path,
            "submodule --quiet update --init --recursive",
        );
        for at in ["libs/sub", "libs/sub/inner"] {
            give_identity(&thread.at(at));
        }
        thread
    }
}

impl Thread<'_> {
    fn at(&self, path: &str) -> PathBuf {
        self.tree.path.join(path)
    }

    fn write(&self, path: &str) {
        fs::write(self.at(path), "work").unwrap();
    }

    fn look(&self) -> Look {
        look(&self.project.repo.repo(), &self.tree).unwrap()
    }

    fn can_be_saved(&self) -> bool {
        self.look().may_go(OnUnsaved::Save, false)
    }

    fn says_it_has_work(&self) -> bool {
        self.look().unsaved.uncommitted
    }

    fn goes_if(&self, on_unsaved: OnUnsaved) -> bool {
        self.project.repo.puts_away(&self.tree, on_unsaved)
    }

    fn is_gone(&self) -> bool {
        let git = self.project.repo.repo().join(".git/worktrees");
        !self.tree.path.exists() && !git.join(self.tree.path.file_name().unwrap()).exists()
    }
}

fn goes(project: &Project, change: impl FnOnce(&Thread)) {
    let thread = project.with_submodules("Goes");
    change(&thread);
    assert!(!thread.says_it_has_work());
    assert!(thread.goes_if(OnUnsaved::Save));
    assert!(thread.is_gone());
}

fn stays(project: &Project, change: impl FnOnce(&Thread)) {
    let thread = project.with_submodules("Stays");
    change(&thread);
    let left = thread.look().unsaved;
    assert!(left.uncommitted, "the thread says so");
    assert!(!thread.can_be_saved());
    assert!(!thread.goes_if(OnUnsaved::Save), "while its thread is open");
    assert!(thread.tree.path.exists());
    assert!(thread.goes_if(OnUnsaved::SaveSome));
    assert!(thread.is_gone(), "once it's archived");
    restore(&project.repo.repo(), &thread.tree).unwrap();
}

#[test]
fn a_worktree_with_submodules_goes_like_any_other() {
    let project = Project::new();
    goes(&project, |_| {});
}

#[test]
fn what_a_submodule_pushed_isnt_lost() {
    let project = Project::new();
    goes(&project, |thread| {
        let sub = thread.at("libs/sub");
        run(&sub, "switch --quiet -c work");
        commit(&sub, "work");
        run(&sub, "push --quiet origin work");
        run(&thread.tree.path, "add --all");
        commit(&thread.tree.path, "bump");
    });
}

#[test]
fn a_submodule_pinned_to_a_tag_on_no_branch_isnt_work() {
    let project = Project::new();
    let sub = project.repo.dir.join("sub");
    run(&sub, "switch --quiet -c release");
    commit(&sub, "release");
    run(&sub, "tag v1");
    run(&sub, "push --quiet origin v1");
    let repo = project.repo.repo();
    run(&repo.join("libs/sub"), "fetch --quiet origin tag v1");
    run(&repo.join("libs/sub"), "checkout --quiet v1");
    run(&repo, "commit --quiet --all -m pin");
    let thread = project.with_submodules("Pinned");
    assert!(!thread.says_it_has_work());
    assert!(thread.goes_if(OnUnsaved::Save));
    assert!(thread.is_gone());
}

#[test]
fn a_submodule_that_was_never_filled_isnt_in_the_way_and_a_file_put_there_is_kept() {
    let project = Project::new();
    let thread = project.thread("Empty");
    assert!(!thread.says_it_has_work());
    thread.write("libs/sub/work");
    assert!(thread.says_it_has_work());
    assert!(!thread.can_be_saved());
    assert!(!thread.goes_if(OnUnsaved::Save));
    fs::remove_file(thread.at("libs/sub/work")).unwrap();
    assert!(thread.goes_if(OnUnsaved::Save));
}

#[test]
fn a_changed_or_new_file_in_a_submodule_is_work() {
    let project = Project::new();
    stays(&project, |thread| thread.write("libs/sub/file"));
    stays(&project, |thread| thread.write("libs/sub/new"));
    stays(&project, |thread| thread.write("libs/sub/inner/new"));
}

#[test]
fn settings_that_hide_a_submodules_files_dont_hide_work() {
    let project = Project::new();
    stays(&project, |thread| {
        let ignores = "config --file .gitmodules submodule.libs/sub.ignore all";
        run(&thread.tree.path, ignores);
        run(&thread.tree.path, "commit --quiet --all -m ignore");
        thread.write("libs/sub/new");
    });
    stays(&project, |thread| {
        run(
            &thread.at("libs/sub"),
            "config status.showUntrackedFiles no",
        );
        thread.write("libs/sub/new");
    });
    stays(&project, |thread| {
        run(&thread.at("libs/sub"), "config submodule.inner.ignore all");
        thread.write("libs/sub/inner/new");
    });
}

#[test]
fn a_stash_in_a_submodule_is_work() {
    let project = Project::new();
    stays(&project, |thread| {
        thread.write("libs/sub/file");
        run(&thread.at("libs/sub"), "stash --quiet");
    });
}

#[test]
fn commits_that_only_a_submodule_has_are_work() {
    let project = Project::new();
    let on_no_branch = |thread: &Thread, at: &str| commit(&thread.at(at), "work");
    stays(&project, |thread| on_no_branch(thread, "libs/sub"));
    stays(&project, |thread| on_no_branch(thread, "libs/sub/inner"));
    stays(&project, |thread| {
        on_no_branch(thread, "libs/sub");
        run(&thread.tree.path, "commit --quiet --all -m bump");
        run(&thread.tree.path, "push --quiet origin HEAD");
    });
    stays(&project, |thread| {
        let sub = thread.at("libs/sub");
        run(&sub, "switch --quiet -c work");
        commit(&sub, "work");
        run(&sub, "checkout --quiet --detach origin/main");
    });
    stays(&project, |thread| {
        on_no_branch(thread, "libs/sub");
        run(&thread.tree.path, "submodule --quiet update");
    });
}

#[test]
fn commits_of_a_submodule_that_was_taken_out_are_work() {
    let project = Project::new();
    stays(&project, |thread| {
        commit(&thread.at("libs/sub"), "work");
        run(
            &thread.tree.path,
            "submodule --quiet deinit --force libs/sub",
        );
    });
    stays(&project, |thread| {
        commit(&thread.at("libs/sub/inner"), "work");
        fs::remove_dir_all(thread.at("libs/sub")).unwrap();
        run(&thread.tree.path, "commit --quiet --all -m gone");
    });
}

#[test]
fn a_submodules_files_are_kept_without_its_repository() {
    let project = Project::new();
    let thread = project.with_submodules("Damaged");
    fs::remove_file(thread.at("libs/sub/.git")).unwrap();
    assert!(thread.says_it_has_work());
    assert!(!thread.goes_if(OnUnsaved::Save));
}

#[test]
fn what_an_unfinished_rebase_or_patch_put_aside_is_work() {
    let project = Project::new();
    stays(&project, |thread| {
        let sub = thread.at("libs/sub");
        commit(&sub, "two");
        run(&sub, "push --quiet origin HEAD:main");
        run(&thread.tree.path, "commit --quiet --all -m bump");
        fs::write(sub.join("file"), "work").unwrap();
        let rebase = ["rebase", "--autostash", "-x", "false", "HEAD~1"];
        assert!(git(&sub, rebase).is_err());
        assert_eq!(git(&sub, ["status", "--porcelain"]).unwrap(), "");
    });
    stays(&project, |thread| {
        let sub = thread.at("libs/sub");
        fs::write(thread.project.repo.dir.join("patch"), PATCH).unwrap();
        let patch = thread.project.repo.dir.join("patch");
        assert!(git(&sub, ["am", "--quiet", patch.to_str().unwrap()]).is_err());
        assert_eq!(git(&sub, ["status", "--porcelain"]).unwrap(), "");
    });
}

const PATCH: &str = "From 0123456789012345678901234567890123456789 Mon Sep 17 00:00:00 2001
From: Dana <dana@acme.dev>
Date: Fri, 18 Dec 2026 09:00:00 +0000
Subject: [PATCH] work

---
diff --git a/none b/none
index 1111111..2222222 100644
--- a/none
+++ b/none
@@ -1 +1 @@
-one
+two
";

#[test]
fn a_file_git_was_told_not_to_look_at_is_work_once_it_changed() {
    let project = Project::new();
    for flag in ["--skip-worktree", "--assume-unchanged"] {
        let hide = |thread: &Thread| {
            run(&thread.at("libs/sub"), &format!("update-index {flag} file"));
        };
        goes(&project, hide);
        stays(&project, |thread| {
            hide(thread);
            thread.write("libs/sub/file");
        });
    }
}

#[test]
fn a_repository_kept_elsewhere_in_the_worktree_is_looked_at() {
    let project = Project::new();
    stays(&project, |thread| {
        let (sub, path) = (thread.project.remote("sub"), &thread.tree.path);
        fs::write(path.join(".gitignore"), "kept\n").unwrap();
        run(
            path,
            &format!("clone --quiet --separate-git-dir kept {sub} added"),
        );
        run(path, "add --all");
        run(path, "commit --quiet -m added");
        give_identity(&path.join("added"));
        fs::write(path.join("added/file"), "work").unwrap();
        run(&path.join("added"), "stash --quiet");
    });
}

#[test]
fn a_submodule_replaced_by_a_link_is_kept() {
    let project = Project::new();
    stays(&project, |thread| {
        fs::remove_dir_all(thread.at("libs/sub")).unwrap();
        std::os::unix::fs::symlink("..", thread.at("libs/sub")).unwrap();
    });
}

#[test]
fn a_link_to_the_worktree_itself_doesnt_make_git_go_round_forever() {
    let project = Project::new();
    let thread = project.with_submodules("Goes round");
    fs::remove_dir_all(thread.at("libs/sub")).unwrap();
    std::os::unix::fs::symlink("..", thread.at("libs/sub")).unwrap();
    let asked = Folder::new();
    let hook = asked.join("hook");
    let times = asked.join("times");
    let script = format!("#!/bin/sh\necho once >> {}\nexit 1\n", times.display());
    fs::write(&hook, script).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let monitor = format!("config core.fsmonitor {}", hook.display());
    run(&thread.tree.path, &monitor);

    assert!(thread.look().unsaved.uncommitted);
    last_worked_in_ms(&thread.tree).unwrap();
    let asked = fs::read_to_string(times).unwrap().lines().count();
    assert!(asked <= 20, "git asked {asked} times");
}

fn push_to_shared(thread: &Thread, name: &str) {
    let sub = thread.project.repo.dir.join("sub");
    run(&sub, "checkout --quiet --detach main");
    commit(&sub, name);
    run(&sub, "push --quiet --force origin HEAD:refs/heads/shared");
    run(&thread.at("libs/sub"), "fetch --quiet origin");
}

#[test]
fn what_you_pushed_is_work_again_once_its_gone_from_the_remote() {
    let push = |thread: &Thread| {
        let sub = thread.at("libs/sub");
        commit(&sub, "yours");
        run(&sub, "push --quiet origin HEAD:refs/heads/shared");
        run(&thread.tree.path, "submodule --quiet update");
        assert!(!thread.says_it_has_work());
    };
    stays(&Project::new(), |thread| {
        push(thread);
        push_to_shared(thread, "theirs");
    });
    stays(&Project::new(), |thread| {
        push(thread);
        let force = "push --quiet --force origin HEAD:refs/heads/shared";
        run(&thread.at("libs/sub"), force);
    });
    stays(&Project::new(), |thread| {
        run(&thread.at("libs/sub"), "switch --quiet -c shared");
        push(thread);
        push_to_shared(thread, "theirs");
    });
}

#[test]
fn a_submodule_with_worktrees_of_its_own_is_kept() {
    let project = Project::new();
    stays(&project, |thread| {
        let elsewhere = thread.project.repo.dir.join("elsewhere");
        let add = format!("worktree add --quiet --detach {}", elsewhere.display());
        run(&thread.at("libs/sub"), &add);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_submodule_with_an_odd_name_is_looked_at() {
    let project = Project::new();
    stays(&project, |thread| {
        let sub = thread.project.remote("sub");
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9");
        let path = &thread.tree.path;
        run(path, &format!("clone --quiet {sub} added"));
        fs::rename(path.join("added"), path.join(name)).unwrap();
        run(path, "add --all");
        run(path, "commit --quiet -m added");
        fs::write(path.join(name).join("file"), "work").unwrap();
        run(&path.join(name), "stash --quiet");
    });
}

#[test]
fn a_repository_added_as_it_is_counts_too() {
    let project = Project::new();
    let add = |thread: &Thread| {
        let sub = thread.project.remote("sub");
        let path = &thread.tree.path;
        run(path, &format!("clone --quiet {sub} added"));
        give_identity(&thread.at("added"));
        run(path, "add --all");
        run(path, "commit --quiet -m added");
    };
    goes(&project, add);
    stays(&project, |thread| {
        add(thread);
        thread.write("added/file");
        run(&thread.at("added"), "stash --quiet");
    });
}

#[test]
fn a_merged_pull_request_says_nothing_about_a_submodules_commits() {
    let project = Project::new();
    let thread = project.with_submodules("Merged");
    commit(&thread.at("libs/sub"), "work");
    run(&thread.tree.path, "commit --quiet --all -m bump");
    let left = thread.look().unsaved;
    assert_eq!((left.uncommitted, left.unpushed), (true, 1));
}

#[test]
fn unsaved_work_beside_clean_submodules_goes_in_the_snapshot() {
    let project = Project::new();
    let repo = project.repo.repo();
    let thread = project.with_submodules("Snapshot");
    thread.write("new");
    assert!(thread.can_be_saved());
    assert!(thread.goes_if(OnUnsaved::Save));
    assert!(thread.is_gone());
    restore(&repo, &thread.tree).unwrap();
    assert_eq!(fs::read_to_string(thread.at("new")).unwrap(), "work");
    run(
        &thread.tree.path,
        "submodule --quiet update --init --recursive",
    );
    assert!(thread.at("libs/sub/inner/file").exists());
}

#[test]
fn a_submodule_moved_to_another_commit_cant_go_in_the_snapshot() {
    let project = Project::new();
    commit(&project.repo.dir.join("sub"), "newer");
    run(&project.repo.dir.join("sub"), "push --quiet origin main");
    let thread = project.with_submodules("Moved");
    run(&thread.at("libs/sub"), "fetch --quiet");
    run(&thread.at("libs/sub"), "checkout --quiet origin/main");
    assert!(thread.says_it_has_work());
    assert!(!thread.can_be_saved());
    run(&thread.tree.path, "commit --quiet --all -m bump");
    assert!(!thread.says_it_has_work());
    assert!(thread.goes_if(OnUnsaved::Save));
}

#[test]
fn a_worktree_stays_if_git_cant_read_a_submodule() {
    let project = Project::new();
    let breaks: [fn(&Path); 2] = [
        |git| fs::write(git, "gitdir: /nowhere").unwrap(),
        |git| {
            fs::remove_file(git).unwrap();
            fs::create_dir(git).unwrap();
        },
    ];
    for (n, break_it) in breaks.into_iter().enumerate() {
        let thread = project.with_submodules(&format!("Broken {n}"));
        break_it(&thread.at("libs/sub/.git"));
        assert!(thread.says_it_has_work(), "nobody can tell");
        assert!(!thread.goes_if(OnUnsaved::Save));
        assert!(thread.tree.path.exists());
    }
}
