use super::Worktree;
use crate::{
    git::{self, Result, git},
    repository::{Heads, descends, heads},
};
use meh_proto::event::FileChange;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, BufRead as _, BufReader},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, PoisonError},
    time::SystemTime,
};

type ReflogStamp = Option<(u64, Option<SystemTime>)>;
type Started = (String, Heads, ReflogStamp);

static SINCE: LazyLock<Mutex<HashMap<PathBuf, (Started, String)>>> = LazyLock::new(Mutex::default);

fn head_reflog_stamp(dir: &Path) -> ReflogStamp {
    let dot_git = dir.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = fs::read_to_string(&dot_git).ok()?;
        let raw = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        let path = PathBuf::from(raw);
        match path.is_absolute() {
            true => path,
            false => dir.join(path),
        }
    };
    let meta = fs::metadata(git_dir.join("logs/HEAD")).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

fn since(tree: &Worktree) -> String {
    let started = &tree.base;
    let Some(heads) = heads(&tree.path) else {
        return started.clone();
    };
    let stamp = head_reflog_stamp(&tree.path);
    let of = (started.clone(), heads, stamp);
    let known = || SINCE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((known_for, since)) = known().get(&tree.path)
        && *known_for == of
    {
        return since.clone();
    }
    let Some((since, is_sure)) = find_since(&tree.path, started, &of.1) else {
        return started.clone();
    };
    if is_sure && (stamp.is_some() || since != of.1.own) {
        known().insert(tree.path.clone(), (of, since.clone()));
    }
    since
}

fn find_since(dir: &Path, started: &str, heads: &Heads) -> Option<(String, bool)> {
    let own = &heads.own;
    let mut is_sure = true;
    let mut is_older = |older: &str, newer: &str| {
        let is = descends(dir, older, newer);
        is_sure &= is.is_some();
        is == Some(true)
    };
    let main = heads.main(&mut is_older);
    let missing = format!("{own}..{main}");
    let missing = git(dir, ["rev-list", "--first-parent", &missing]).ok()?;
    let joined = match missing.lines().last() {
        Some(oldest) => format!("{oldest}^1"),
        None => main.to_owned(),
    };
    let joined = git(dir, ["rev-parse", "--verify", "--quiet", &joined]).ok()?;
    let since = match is_older(started, &joined) || !is_older(started, own) {
        true => joined,
        false => started.to_owned(),
    };
    let since = if since == *own {
        base_from_reflog(dir, own, &mut is_older).unwrap_or(since)
    } else {
        since
    };
    Some((since, is_sure))
}

fn base_from_reflog(
    dir: &Path,
    own: &str,
    is_older: &mut impl FnMut(&str, &str) -> bool,
) -> Option<String> {
    let log = git(dir, ["log", "--walk-reflogs", "--format=%H %gs", "HEAD"]).ok()?;
    let mut walked = false;
    for line in log.lines() {
        let Some((commit, msg)) = line.split_once(' ') else {
            continue;
        };
        if is_own_commit_step(msg) {
            walked = true;
            continue;
        }
        if msg.starts_with("merge ")
            && !msg.ends_with(": Fast-forward")
            && let Ok(merged) = git(
                dir,
                ["rev-parse", "--verify", "--quiet", &format!("{commit}^2")],
            )
            && is_older(&merged, own)
        {
            return Some(merged);
        }
        return (walked && commit != own && is_older(commit, own)).then(|| commit.to_owned());
    }
    None
}

fn is_own_commit_step(msg: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "commit: ",
        "commit (amend): ",
        "commit (initial): ",
        "commit (merge): ",
        "cherry-pick: ",
        "revert: ",
        "rebase (finish): ",
        "rebase (pick): ",
        "rebase (squash): ",
        "rebase (fixup): ",
        "rebase (reword): ",
        "rebase (edit): ",
        "rebase (continue): ",
        "rebase (skip): ",
    ];
    PREFIXES.iter().any(|prefix| msg.starts_with(prefix))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeState {
    pub branch: Option<String>,
    pub files: Vec<ChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub uncommitted: bool,
    pub untracked: bool,
}

pub fn state(tree: &Worktree) -> Result<WorktreeState> {
    let branch = super::checked_out(tree)?;
    let mut files: BTreeMap<String, ChangedFile> = changes(tree)?
        .into_iter()
        .map(|change| {
            let file = ChangedFile {
                path: change.path,
                uncommitted: false,
                untracked: false,
            };
            (file.path.clone(), file)
        })
        .collect();
    for entry in super::status::porcelain_status(&tree.path)? {
        let Some(path) = super::status::entry_path(&entry) else {
            continue;
        };
        let file = files.entry(path.to_owned()).or_insert_with(|| ChangedFile {
            path: path.to_owned(),
            uncommitted: false,
            untracked: false,
        });
        if entry.starts_with("? ") {
            file.untracked = true;
        } else {
            file.uncommitted = true;
        }
    }
    Ok(WorktreeState {
        branch,
        files: files.into_values().collect(),
    })
}

pub fn changes(tree: &Worktree) -> Result<Vec<FileChange>> {
    let numstat = git(
        &tree.path,
        [
            "-c",
            "core.quotePath=off",
            "diff",
            "--numstat",
            "--no-renames",
            &since(tree),
        ],
    )?;
    let mut changes: Vec<_> = numstat
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let mut count = || parts.next().map(|n| n.parse().unwrap_or(0));
            let (added, removed) = (count()?, count()?);
            Some(FileChange {
                path: parts.next()?.to_owned(),
                added,
                removed,
            })
        })
        .collect();
    for path in untracked(tree)? {
        let added = lines_in(&tree.path.join(&path)).unwrap_or(1);
        changes.push(FileChange {
            path,
            added,
            removed: 0,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
}

fn lines_in(file: &Path) -> io::Result<u32> {
    if file.is_symlink() {
        return Ok(1);
    }
    let mut file = BufReader::new(File::open(file)?);
    let (mut ended, mut last) = (0, b'\n');
    loop {
        let read = file.fill_buf()?;
        let Some(end) = read.last() else {
            return Ok(ended + u32::from(last != b'\n'));
        };
        if read.contains(&0) {
            return Ok(0);
        }
        last = *end;
        ended += read.iter().filter(|byte| **byte == b'\n').count() as u32;
        let length = read.len();
        file.consume(length);
    }
}

fn untracked(tree: &Worktree) -> Result<Vec<String>> {
    let args = ["ls-files", "--others", "--exclude-standard", "-z"];
    let names = git(&tree.path, args)?;
    Ok(names
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect())
}

pub fn diff(tree: &Worktree, path: &str) -> Result<String> {
    let since = since(tree);
    let known = git(&tree.path, ["ls-files", "--error-unmatch", "--", path]).is_ok()
        || !git(&tree.path, ["ls-tree", "--name-only", &since, "--", path])?.is_empty();
    if known {
        return git(
            &tree.path,
            ["diff", "--no-color", "--no-ext-diff", &since, "--", path],
        );
    }
    let _span = meh_telemetry::process("git", "diff").entered();
    let output = git::command()
        .arg("-C")
        .arg(&tree.path)
        .args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-index",
            "--",
            "/dev/null",
            path,
        ])
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        habitat::worktree::{create, has_commits},
        repository::fixture::{Repo, commit},
    };
    use std::fs;

    #[test]
    fn work_taken_in_from_main_isnt_the_threads() {
        let repo = Repo::new();
        let main = repo.repo();
        git(&main, ["remote", "set-head", "origin", "main"]).unwrap();
        let paths = |tree: &Worktree| -> Vec<_> {
            let changes = changes(tree).unwrap().into_iter();
            changes.map(|change| change.path).collect()
        };
        let (merges, rebases) = (repo.thread("Merges"), repo.thread("Rebases"));
        commit(&merges.path, "merges.txt");
        commit(&rebases.path, "rebases.txt");
        let under = create(&main, &repo.dir.join("trees"), "Under", &merges.branch).unwrap();
        commit(&under.path, "under.txt");

        commit(&main, "theirs.txt");
        git(&main, ["push", "--quiet", "origin", "main"]).unwrap();
        assert_eq!(paths(&merges), ["merges.txt"], "main moving on is nothing");
        git(
            &merges.path,
            ["merge", "--quiet", "--no-edit", "origin/main"],
        )
        .unwrap();
        git(&rebases.path, ["rebase", "--quiet", "origin/main"]).unwrap();
        fs::write(merges.path.join("new.txt"), "new").unwrap();
        assert_eq!(paths(&merges), ["merges.txt", "new.txt"]);
        assert_eq!(paths(&rebases), ["rebases.txt"]);
        assert_eq!(diff(&merges, "theirs.txt").unwrap(), "");
        assert_eq!(paths(&under), ["under.txt"], "not its parent's");

        fs::remove_file(merges.path.join("new.txt")).unwrap();
        git(
            &main,
            ["merge", "--quiet", "--no-ff", "--no-edit", &merges.branch],
        )
        .unwrap();
        git(&main, ["push", "--quiet", "origin", "main"]).unwrap();
        assert_eq!(paths(&merges), ["merges.txt"]);
    }

    #[test]
    fn changes_include_committed_uncommitted_and_new_files() {
        let repo = Repo::new();
        let tree = repo.thread("Changes");
        commit(&tree.path, "committed.txt");
        fs::write(tree.path.join("README.md"), "one\ntwo\nthree\n").unwrap();
        fs::write(tree.path.join("né w.txt"), "a\nb").unwrap();
        fs::write(tree.path.join("image.bin"), [0, 1, 10, 2]).unwrap();
        let changes = changes(&tree).unwrap();
        let paths: Vec<_> = changes.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(
            paths,
            ["README.md", "committed.txt", "image.bin", "né w.txt"]
        );
        assert_eq!((changes[3].added, changes[2].added), (2, 0));
        assert!(diff(&tree, "README.md").unwrap().contains("+two"));
        assert!(diff(&tree, "né w.txt").unwrap().contains("+a"));
        assert!(has_commits(&tree).unwrap());
    }

    #[test]
    fn a_new_file_is_counted_however_big_it_is() {
        let repo = Repo::new();
        let tree = repo.thread("Big");
        let at = |name: &str| tree.path.join(name);
        let bigger_than_memory = 8 << 40;
        let model = fs::File::create(at("model")).unwrap();
        model.set_len(bigger_than_memory).unwrap();
        fs::write(at("nothing"), "").unwrap();
        fs::write(at("rows"), "a row\n".repeat(50_000)).unwrap();
        fs::write(at("rows and a bit"), "a row\n".repeat(50_000) + "a").unwrap();
        let changes = changes(&tree).unwrap();
        let added: Vec<_> = changes.iter().map(|change| change.added).collect();
        assert_eq!(added, [0, 0, 50_000, 50_001]);
    }

    #[test]
    fn a_new_link_counts_as_the_one_line_git_keeps() {
        let repo = Repo::new();
        let tree = repo.thread("Links");
        let elsewhere = repo.dir.join("elsewhere");
        fs::write(&elsewhere, "").unwrap();
        std::os::unix::fs::symlink(&elsewhere, tree.path.join("link")).unwrap();
        let added = || changes(&tree).unwrap()[0].added;
        assert_eq!(added(), 1);
        fs::write(&elsewhere, "one\ntwo\n").unwrap();
        assert_eq!(added(), 1);
        git(&tree.path, ["add", "link"]).unwrap();
        assert_eq!(added(), 1, "as git counts it");
    }

    #[test]
    fn looking_again_asks_git_only_what_can_have_changed() {
        let repo = Repo::new();
        git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
        let tree = repo.thread("Look again");
        commit(&tree.path, "own.txt");
        let asked = || {
            let spans = meh_telemetry::testing::spans(false, || {
                let _look = tracing::info_span!("look").entered();
                changes(&tree).unwrap();
            });
            let asked = spans.iter().filter(|span| span.op == "process");
            asked.map(|span| span.name.clone()).collect::<Vec<_>>()
        };
        let usual = ["git for-each-ref", "git diff", "git ls-files"];
        assert!(asked().len() > usual.len(), "nothing is known yet");
        assert_eq!(asked(), usual);
        fs::write(tree.path.join("new.txt"), "a").unwrap();
        assert_eq!(asked(), usual);
        commit(&tree.path, "another.txt");
        assert!(asked().len() > usual.len(), "it has another commit");
        assert_eq!(asked(), usual);
    }

    #[test]
    fn what_a_thread_changed_stays_right_as_branches_move() {
        let repo = Repo::new();
        git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
        let tree = repo.thread("Moves on");
        commit(&tree.path, "own.txt");
        let paths = || {
            let changes = changes(&tree).unwrap().into_iter();
            changes.map(|change| change.path).collect::<Vec<_>>()
        };
        assert_eq!(paths(), ["own.txt"]);
        commit(&repo.repo(), "theirs.txt");
        git(&repo.repo(), ["push", "--quiet", "origin", "HEAD"]).unwrap();
        assert_eq!(paths(), ["own.txt"]);
        let main = git(&repo.repo(), ["rev-parse", "HEAD"]).unwrap();
        git(&tree.path, ["merge", "--quiet", "--no-edit", &main]).unwrap();
        assert_eq!(paths(), ["own.txt"], "what it merged isn't its own");
        git(&tree.path, ["checkout", "--quiet", "--detach", &main]).unwrap();
        assert_eq!(paths(), [""; 0]);
    }

    #[test]
    fn pushed_fast_forward_and_rebased_commits_still_show_in_changes() {
        let repo = Repo::new();
        let main = repo.repo();
        git(&main, ["remote", "set-head", "origin", "main"]).unwrap();
        let paths = |tree: &Worktree| -> Vec<_> {
            changes(tree).unwrap().into_iter().map(|c| c.path).collect()
        };

        let direct = repo.thread("Direct push");
        commit(&direct.path, "own.txt");
        git(&direct.path, ["push", "--quiet", "origin", "HEAD:main"]).unwrap();
        git(&direct.path, ["fetch", "--quiet", "origin"]).unwrap();
        assert_eq!(paths(&direct), ["own.txt"]);
        assert!(diff(&direct, "own.txt").unwrap().contains("+own.txt"));

        git(&main, ["pull", "--quiet", "--ff-only", "origin", "main"]).unwrap();
        commit(&main, "theirs.txt");
        git(&main, ["push", "--quiet", "origin", "main"]).unwrap();
        git(&direct.path, ["fetch", "--quiet", "origin"]).unwrap();
        assert_eq!(paths(&direct), ["own.txt"]);

        let rebased = repo.thread("Rebase push");
        commit(&rebased.path, "rebased.txt");
        git(&main, ["pull", "--quiet", "--ff-only", "origin", "main"]).unwrap();
        commit(&main, "newer.txt");
        git(&main, ["push", "--quiet", "origin", "main"]).unwrap();
        git(&rebased.path, ["fetch", "--quiet", "origin"]).unwrap();
        git(&rebased.path, ["rebase", "--quiet", "origin/main"]).unwrap();
        git(&rebased.path, ["push", "--quiet", "origin", "HEAD:main"]).unwrap();
        git(&rebased.path, ["fetch", "--quiet", "origin"]).unwrap();
        assert_eq!(paths(&rebased), ["rebased.txt"]);
        assert_eq!(diff(&rebased, "newer.txt").unwrap(), "");

        git(
            &rebased.path,
            ["checkout", "--quiet", "--detach", "origin/main"],
        )
        .unwrap();
        assert_eq!(paths(&rebased), [""; 0]);

        let clean = repo.thread("Clean ff");
        let side = repo.thread("Other PR");
        commit(&side.path, "from-pr.txt");
        git(&main, ["pull", "--quiet", "--ff-only", "origin", "main"]).unwrap();
        git(
            &main,
            ["merge", "--quiet", "--no-ff", "--no-edit", &side.branch],
        )
        .unwrap();
        git(&main, ["push", "--quiet", "origin", "main"]).unwrap();
        git(&clean.path, ["fetch", "--quiet", "origin"]).unwrap();
        git(&clean.path, ["merge", "--quiet", "origin/main"]).unwrap();
        assert_eq!(paths(&clean), [""; 0]);
    }
}
