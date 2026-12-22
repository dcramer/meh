use super::{
    Worktree,
    look::{a_snapshot_misses, has_too_much_new, path_in, status},
    submodules, uncommitted,
};
use crate::git::{self, GitError, Result, commit_at, git, git_bytes, run};
use std::{
    collections::HashSet,
    ffi::OsString,
    path::{Path, PathBuf},
};

const WHY: &str = "Not committed when its folder was deleted";

pub fn save(repo: &Path, tree: &Worktree) -> Result<bool> {
    let staged = git(&tree.path, ["write-tree"])?;
    let copy = IndexCopy::of(tree)?;
    if let Err(error) = copy.git(&["add", "--all"]) {
        tracing::warn!("exception.message" = %error, "couldn't take all of a worktree into a snapshot");
        return Ok(false);
    }
    match copy.git(&["diff", "--quiet", "--no-ext-diff"]) {
        Err(GitError::Git(why)) if why.is_empty() => return Ok(false),
        has_the_same => has_the_same?,
    };
    keep(repo, tree, Some(&staged), &copy.files()?)?;
    Ok(true)
}

pub fn save_some(repo: &Path, tree: &Worktree, is_chat: bool) -> Result<()> {
    let staged = git(&tree.path, ["write-tree"]).ok();
    let copy = IndexCopy::of(tree)?;
    let entries = status(&tree.path)?;
    let is_missed = |entry: &&String| !entry.starts_with("u ") && a_snapshot_misses(entry);
    let missed = entries
        .iter()
        .filter(is_missed)
        .filter_map(|it| path_in(it));
    let but = missed.map(|path| format!(":(top,exclude,literal){path}"));
    let which: Vec<_> = [":/".to_owned()].into_iter().chain(but).collect();
    let list = copy.index.with_file_name("meh-paths");
    std::fs::write(&list, which.join("\0"))?;
    let from = format!("--pathspec-from-file={}", list.display());
    let what = match is_chat || !has_too_much_new(tree, &entries) {
        true => "--all",
        false => "--update",
    };
    let before = copy.files().ok();
    let is_sparse = ["config", "--type=bool", "core.sparseCheckout"];
    let is_sparse = git(&tree.path, is_sparse).is_ok_and(|is| is == "true");
    let also_outside: &[&str] = if is_sparse { &["--sparse"] } else { &[] };
    let add = ["add", what, "--ignore-errors", &from, "--pathspec-file-nul"];
    let added = copy.git(&[&add, also_outside].concat());
    let files = copy.files()?;
    if let Err(error) = added {
        if before.as_ref() == Some(&files) {
            return Err(error);
        }
        tracing::warn!("exception.message" = %error, "a snapshot misses some of a worktree");
    }
    keep(repo, tree, staged.as_deref(), &files)
}

fn keep(repo: &Path, tree: &Worktree, staged: Option<&str>, files: &str) -> Result<()> {
    let committed = git(&tree.path, ["rev-parse", "HEAD^{tree}"])?;
    let commit = match staged.filter(|staged| *staged != committed) {
        Some(staged) => {
            let staged = commit_of(tree, staged, &["HEAD"], WHY)?;
            commit_of(tree, files, &["HEAD", &staged], WHY)?
        }
        None if files != committed => commit_of(tree, files, &["HEAD"], WHY)?,
        None => return Ok(()),
    };
    git(repo, ["update-ref", &uncommitted(&tree.branch), &commit]).map(drop)
}

struct IndexCopy<'a> {
    tree: &'a Worktree,
    index: PathBuf,
}

impl<'a> IndexCopy<'a> {
    fn of(tree: &'a Worktree) -> Result<Self> {
        let own = submodules::folder_of(&tree.path)?;
        let (index, copy) = (own.join("index"), own.join("meh-index"));
        let _ = std::fs::remove_file(own.join("meh-index.lock"));
        std::fs::copy(&index, &copy)?;
        let written = std::fs::metadata(&index)?.modified()?;
        let opened = std::fs::File::options().write(true).open(&copy)?;
        opened.set_modified(written)?;
        Ok(Self { tree, index: copy })
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut git = git::command();
        git.env("GIT_INDEX_FILE", &self.index);
        run(git, &self.tree.path, args)
    }

    fn files(&self) -> Result<String> {
        let files = self.git(&["write-tree"])?;
        Ok(String::from_utf8_lossy(&files).trim_end().to_owned())
    }
}

pub fn commit_of(tree: &Worktree, files: &str, parents: &[&str], why: &str) -> Result<String> {
    let user = ["-c", "user.name=meh", "-c", "user.email=meh@localhost"];
    let parents = parents.iter().flat_map(|parent| ["-p", parent]);
    let commit = user.into_iter().chain(["commit-tree", files, "-m", why]);
    git(&tree.path, commit.chain(parents))
}

pub fn bring_back(repo: &Path, tree: &Worktree) -> Result<()> {
    let saved = uncommitted(&tree.branch);
    if commit_at(repo, &saved).is_none() {
        return Ok(());
    }
    let (started, staged) = (format!("{saved}^1"), format!("{saved}^2"));
    put_back(tree, &started, &saved, "--worktree")?;
    if commit_at(repo, &staged).is_some() {
        put_back(tree, &started, &staged, "--staged")?;
    }
    git(repo, ["update-ref", "-d", &saved]).map(drop)
}

fn put_back(tree: &Worktree, started: &str, saved: &str, to: &str) -> Result<()> {
    let since = |commit: &str, which: &str| {
        let ask = ["diff-tree", "-r", "-z", "--name-only", "--no-renames"];
        let ask = ask.into_iter().chain([which, commit, saved, "--"]);
        git_bytes(&tree.path, ask)
    };
    let list = submodules::folder_of(&tree.path)?.join("meh-paths");
    let mut from = OsString::from("--pathspec-from-file=");
    from.push(&list);
    let source = format!("--source={saved}");
    let restore = ["-c", "index.sparse=false", "--literal-pathspecs", "restore"];
    let restore = restore.into_iter().chain([&source, to]);
    let restore = restore.chain(["--ignore-skip-worktree-bits", "--pathspec-file-nul"]);
    let restore = restore.map(OsString::from).chain([from]);
    let missing = since("HEAD", "--diff-filter=ADMT")?;
    let missing: HashSet<&[u8]> = missing.split(|byte| *byte == 0).collect();
    for deleted_then_others in ["--diff-filter=D", "--diff-filter=d"] {
        let own = since(started, deleted_then_others)?;
        let paths = own.split(|byte| *byte == 0);
        let paths: Vec<_> = paths.filter(|path| missing.contains(path)).collect();
        if paths.iter().any(|path| !path.is_empty()) {
            std::fs::write(&list, paths.join(&0))?;
            git(&tree.path, restore.clone())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        habitat::worktree::{
            look::{MOST_NEW_BYTES, Unsaved},
            *,
        },
        repository::fixture::{Repo, commit, give_identity},
    };
    use std::{ffi::OsStr, fs};

    #[test]
    fn what_wasnt_committed_comes_back_with_its_folder_once() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        commit(&tree.path, "old");
        commit(&tree.path, "changed");
        fs::remove_file(tree.path.join("old")).unwrap();
        fs::write(tree.path.join("changed"), "again").unwrap();
        fs::write(tree.path.join("new"), "x").unwrap();
        assert!(
            look(&repo.repo(), &tree)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
        );
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        assert!(!tree.path.exists());

        restore(&repo.repo(), &tree).unwrap();
        let read = |file: &str| fs::read_to_string(tree.path.join(file)).ok();
        assert_eq!(read("old"), None);
        assert_eq!(read("changed").unwrap(), "again");
        assert_eq!(read("new").unwrap(), "x");
        assert_eq!(
            look(&repo.repo(), &tree).unwrap().unsaved,
            Unsaved {
                uncommitted: true,
                unpushed: 2
            }
        );

        assert!(repo.puts_away(&tree, OnUnsaved::Lose));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(read("new"), None, "you said it could go");

        fs::write(tree.path.join("new"), "x").unwrap();
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        forget(&repo.repo(), &tree).unwrap();
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(read("new"), None, "it was too long ago");
    }

    #[test]
    fn what_was_staged_comes_back_as_it_was() {
        let repo = Repo::new();
        let status = |tree: &Worktree| git(&tree.path, ["status", "--porcelain"]).unwrap();
        let staged = |tree: &Worktree, name: &str| git(&tree.path, ["show", &format!(":{name}")]);
        let tree = repo.thread("Staged");
        for name in ["both", "gone", "same", "unstaged"] {
            fs::write(tree.path.join(name), "committed").unwrap();
        }
        commit_all(&tree, "all").unwrap();
        for name in ["both", "gone", "same", "new"] {
            fs::write(tree.path.join(name), "staged").unwrap();
        }
        git(&tree.path, ["add", "--all"]).unwrap();
        fs::write(tree.path.join("both"), "later").unwrap();
        fs::write(tree.path.join("unstaged"), "later").unwrap();
        fs::write(tree.path.join("untracked"), "later").unwrap();
        fs::remove_file(tree.path.join("gone")).unwrap();
        fs::remove_file(tree.path.join("new")).unwrap();
        let before = status(&tree);
        assert_eq!(before.lines().count(), 6, "{before}");

        assert!(
            look(&repo.repo(), &tree)
                .unwrap()
                .may_go(OnUnsaved::Save, false)
        );
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(status(&tree), before);
        for name in ["both", "gone", "same", "new"] {
            assert_eq!(staged(&tree, name).unwrap(), "staged", "{name}");
        }
        for (name, text) in [
            ("both", "later"),
            ("same", "staged"),
            ("untracked", "later"),
        ] {
            let holds = fs::read_to_string(tree.path.join(name)).unwrap();
            assert_eq!(holds, text, "{name}");
        }
        assert!(!tree.path.join("gone").exists() && !tree.path.join("new").exists());
    }

    #[test]
    fn whats_staged_comes_back_when_no_file_is_left() {
        let repo = Repo::new();
        let status = |tree: &Worktree| git(&tree.path, ["status", "--porcelain"]).unwrap();
        let empty = ["hash-object", "-t", "tree", "-w", "/dev/null"];
        let empty = git(&repo.repo(), empty).unwrap();
        let start = ["commit-tree", &empty, "-m", "empty"];
        let start = git(&repo.repo(), start).unwrap();
        let trees = repo.dir.join("trees");
        let from_nothing = create(&repo.repo(), &trees, "Empty", &start).unwrap();
        let from_files = repo.thread("Files");
        for tree in [&from_nothing, &from_files] {
            fs::write(tree.path.join("new"), "staged").unwrap();
            git(&tree.path, ["add", "new"]).unwrap();
            fs::remove_file(tree.path.join("new")).unwrap();
            assert!(repo.puts_away(tree, OnUnsaved::Save));
            restore(&repo.repo(), tree).unwrap();
            assert_eq!(status(tree), "AD new");
            assert_eq!(git(&tree.path, ["show", ":new"]).unwrap(), "staged");
        }
        git(&from_files.path, ["rm", "-r", "--quiet", "--force", "."]).unwrap();
        let before = status(&from_files);
        assert!(repo.puts_away(&from_files, OnUnsaved::Save));
        restore(&repo.repo(), &from_files).unwrap();
        assert_eq!(status(&from_files), before);
    }

    #[test]
    fn a_snapshot_brings_back_only_its_own_changes_to_a_branch_that_moved_on() {
        for is_from_an_older_mehd in [false, true] {
            let repo = Repo::new();
            let tree = repo.thread("Moved on");
            let at = |name: &str| tree.path.join(name);
            let write = |name: &str, text: &str| fs::write(at(name), text).unwrap();
            let read = |name: &str| fs::read_to_string(at(name)).ok();
            let status = || git(&tree.path, ["status", "--porcelain=v1", "-z"]).unwrap();
            let commit_everything = |why: &str| commit_all(&tree, why).unwrap();
            for name in [
                "edited",
                "gone",
                "both",
                "both-gone",
                "staged",
                "theirs",
                "theirs-gone",
                "turned",
            ] {
                write(name, "old");
            }
            commit_everything("before");
            write("staged", "ours");
            write(":(top)new", "ours");
            git(&tree.path, ["add", "--all"]).unwrap();
            for name in ["edited", "both", "*"] {
                write(name, "ours");
            }
            for name in ["gone", "both-gone", "turned"] {
                fs::remove_file(at(name)).unwrap();
            }
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            let saved = uncommitted(&tree.branch);
            if is_from_an_older_mehd {
                let files = format!("{saved}^{{tree}}");
                let started = format!("{saved}^1");
                let old = commit_of_in(&repo.repo(), &files, &started);
                git(&repo.repo(), ["update-ref", &saved, &old]).unwrap();
            }

            let args = ["worktree", "add", "--quiet"].map(AsRef::<OsStr>::as_ref);
            let args = args
                .into_iter()
                .chain([tree.path.as_ref(), tree.branch.as_ref()]);
            git(&repo.repo(), args).unwrap();
            for name in ["both", "theirs", "added"] {
                write(name, "theirs");
            }
            for name in ["both-gone", "theirs-gone", "turned"] {
                fs::remove_file(at(name)).unwrap();
            }
            fs::create_dir(at("turned")).unwrap();
            write("turned/inside", "theirs");
            commit_everything("meanwhile");
            assert!(repo.puts_away(&tree, OnUnsaved::Save));

            restore(&repo.repo(), &tree).unwrap();
            let expected = match is_from_an_older_mehd {
                false => "A  :(top)new\0 M both\0 M edited\0 D gone\0M  staged\0?? *\0",
                true => " M both\0 M edited\0 D gone\0 M staged\0?? *\0?? :(top)new\0",
            };
            assert_eq!(status(), expected);
            for name in ["edited", "both", "staged", "*", ":(top)new"] {
                assert_eq!(read(name).unwrap(), "ours", "{name}");
            }
            for name in ["theirs", "added", "turned/inside"] {
                assert_eq!(read(name).unwrap(), "theirs", "{name}");
            }
            assert_eq!(read("theirs-gone"), None);

            give_identity(&tree.path);
            let commit = ["-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "x"];
            assert_eq!(git(&tree.path, commit).is_ok(), !is_from_an_older_mehd);
            let changed = ["show", "--format=", "--name-only", "HEAD"];
            let changed = git(&tree.path, changed).unwrap();
            if !is_from_an_older_mehd {
                assert_eq!(changed, ":(top)new\nstaged");
            }
        }
    }

    fn commit_of_in(repo: &Path, files: &str, parent: &str) -> String {
        let user = ["-c", "user.name=meh", "-c", "user.email=meh@localhost"];
        let commit = ["commit-tree", files, "-p", parent, "-m", "x"];
        git(repo, user.into_iter().chain(commit)).unwrap()
    }

    #[test]
    fn a_folder_that_a_file_took_the_place_of_comes_back_as_that_file() {
        let repo = Repo::new();
        for is_staged in [false, true] {
            let tree = repo.thread("Replaced");
            let status = || git(&tree.path, ["status", "--porcelain"]).unwrap();
            for name in ["file", "link"] {
                fs::create_dir(tree.path.join(name)).unwrap();
                fs::write(tree.path.join(name).join("inside"), "old").unwrap();
            }
            commit_all(&tree, "before").unwrap();
            for name in ["file", "link"] {
                fs::remove_dir_all(tree.path.join(name)).unwrap();
            }
            fs::write(tree.path.join("file"), "new").unwrap();
            std::os::unix::fs::symlink("file", tree.path.join("link")).unwrap();
            if is_staged {
                git(&tree.path, ["add", "--all"]).unwrap();
            }
            let before = status();
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            restore(&repo.repo(), &tree).unwrap();
            assert_eq!(status(), before);
            assert_eq!(fs::read_to_string(tree.path.join("link")).unwrap(), "new");
        }
    }

    #[test]
    fn a_sparse_checkout_loses_nothing_outside_it() {
        let repo = Repo::new();
        for name in ["in", "out"] {
            fs::create_dir(repo.repo().join(name)).unwrap();
            fs::write(repo.repo().join(name).join("file"), "old").unwrap();
        }
        commit(&repo.repo(), "both");
        git(&repo.repo(), ["sparse-checkout", "set", "in"]).unwrap();

        let tree = repo.thread("Written outside");
        fs::create_dir_all(tree.path.join("out")).unwrap();
        fs::write(tree.path.join("out/file"), "new").unwrap();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        let written = || fs::read_to_string(tree.path.join("out/file")).unwrap();
        assert_eq!(written(), "new");
        assert!(repo.puts_away(&tree, OnUnsaved::SaveSome));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(written(), "new");

        let tree = repo.thread("Staged outside");
        let status = || git(&tree.path, ["status", "--porcelain"]).unwrap();
        git(
            &tree.path,
            ["rm", "--quiet", "--sparse", "--cached", "out/file"],
        )
        .unwrap();
        fs::write(tree.path.join("in/file"), "new").unwrap();
        let before = status();
        assert!(repo.puts_away(&tree, OnUnsaved::Save));
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(status(), before);
    }

    #[test]
    fn an_archived_worktree_always_goes_and_brings_back_what_a_snapshot_can_hold() {
        let repo = Repo::new();
        let tree = repo.thread("Everything");
        let at = |name: &str| tree.path.join(name);
        let read = |name: &str| fs::read_to_string(at(name)).ok();
        for name in ["edited", "fought over"] {
            fs::write(at(name), "old").unwrap();
        }
        commit_all(&tree, "before").unwrap();
        git(&tree.path, ["switch", "--quiet", "-c", "theirs"]).unwrap();
        fs::write(at("fought over"), "theirs").unwrap();
        commit_all(&tree, "theirs").unwrap();
        git(&tree.path, ["switch", "--quiet", &tree.branch]).unwrap();
        fs::write(at("fought over"), "ours").unwrap();
        commit_all(&tree, "ours").unwrap();
        assert!(git(&tree.path, ["merge", "--quiet", "theirs"]).is_err());
        fs::write(at("edited"), "new").unwrap();
        fs::write(at("untracked"), "new").unwrap();
        fs::create_dir(at("nested")).unwrap();
        git(&at("nested"), ["init", "--quiet"]).unwrap();
        fs::write(at("nested/file"), "new").unwrap();

        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        assert!(repo.puts_away(&tree, OnUnsaved::SaveSome));
        assert!(!tree.path.exists());
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(read("edited").unwrap(), "new");
        assert_eq!(read("untracked").unwrap(), "new");
        assert!(read("fought over").unwrap().contains("<<<<<<<"));
        assert_eq!(read("nested/file"), None, "it's a repository of its own");
    }

    #[test]
    fn too_much_that_is_new_isnt_saved_but_in_a_chat_it_is() {
        let repo = Repo::new();
        let goes = |tree: &Worktree, on_unsaved, is_chat| {
            let leaving = put_away(&repo.repo(), tree, on_unsaved, is_chat).unwrap();
            leaving.map(|leaving| leaving.delete().unwrap()).is_some()
        };
        for is_chat in [false, true] {
            let tree = repo.thread("Built");
            let built = fs::File::create(tree.path.join("built")).unwrap();
            built.set_len(MOST_NEW_BYTES + 1).unwrap();
            fs::write(tree.path.join("README.md"), "changed").unwrap();
            if !is_chat {
                assert!(!goes(&tree, OnUnsaved::Save, is_chat), "it's still open");
            }
            assert!(goes(&tree, OnUnsaved::SaveSome, is_chat));
            restore(&repo.repo(), &tree).unwrap();
            let changed = fs::read_to_string(tree.path.join("README.md")).unwrap();
            assert_eq!(changed, "changed");
            assert_eq!(tree.path.join("built").exists(), is_chat);
        }
    }

    #[test]
    fn a_snapshot_leaves_whats_staged_as_it_is_until_the_worktree_is_gone() {
        let repo = Repo::new();
        let tree = repo.thread("Twice");
        let status = || git(&tree.path, ["status", "--porcelain=v2"]).unwrap();
        fs::write(tree.path.join(".gitignore"), "ignored").unwrap();
        fs::write(tree.path.join("new"), "staged").unwrap();
        fs::write(tree.path.join("ignored"), "promised").unwrap();
        git(&tree.path, ["add", "new", ".gitignore"]).unwrap();
        git(&tree.path, ["add", "-N", "-f", "ignored"]).unwrap();
        fs::write(tree.path.join("new"), "later!").unwrap();
        let before = status();
        for _ in 0..2 {
            let own = submodules::folder_of(&tree.path).unwrap();
            fs::write(own.join("meh-index.lock"), "from a power cut").unwrap();
            save(&repo.repo(), &tree).unwrap();
            assert_eq!(status(), before);
            for (which, holds) in [
                ("^2:new", "staged"),
                (":new", "later!"),
                (":ignored", "promised"),
            ] {
                let saved = uncommitted(&tree.branch) + which;
                assert_eq!(git(&repo.repo(), ["show", &saved]).unwrap(), holds);
            }
        }

        let only = ["sparse-checkout", "set", "--no-cone", "/new"];
        git(&tree.path, only).unwrap();
        fs::write(tree.path.join("outside"), "x").unwrap();
        let before = status();
        assert!(!repo.puts_away(&tree, OnUnsaved::Save));
        assert_eq!(status(), before);
    }

    #[test]
    fn a_snapshot_that_cant_be_read_is_an_error_and_stays() {
        let repo = Repo::new();
        for unreadable in ["", "^2"] {
            let tree = repo.thread("Unreadable");
            fs::write(tree.path.join("new"), format!("staged {unreadable}")).unwrap();
            git(&tree.path, ["add", "new"]).unwrap();
            assert!(repo.puts_away(&tree, OnUnsaved::Save));
            let saved = uncommitted(&tree.branch);
            let commit = commit_at(&repo.repo(), &format!("{saved}{unreadable}")).unwrap();
            let (folder, file) = commit.split_at(2);
            let object = repo.repo().join(".git/objects").join(folder).join(file);
            let elsewhere = repo.dir.join("object");
            fs::rename(&object, &elsewhere).unwrap();
            assert!(restore(&repo.repo(), &tree).is_err(), "{unreadable}");
            fs::rename(&elsewhere, &object).unwrap();
            restore(&repo.repo(), &tree).unwrap();
            let status = git(&tree.path, ["status", "--porcelain"]).unwrap();
            assert_eq!(status, "A  new");
            assert_eq!(commit_at(&repo.repo(), &saved), None);
        }
    }
}
