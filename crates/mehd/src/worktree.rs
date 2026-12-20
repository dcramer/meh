mod chat;
mod first_commit;
mod for_agents;
mod moved;
mod off_branch;
mod submodules;

use crate::{git, passage::Passage, scratch::Scratch};
use meh_link::{api::Commits, pairing::Bytes};
use meh_proto::{event::FileChange, remote::github_repository};
use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
    time::UNIX_EPOCH,
};

pub use chat::{commit_all, start_chat, start_chat_over};
pub use first_commit::{LooseFilesError, has_no_commits, init, loose_files, make_the_first_commit};
pub use for_agents::{ForAgents, Source};
pub use moved::{can_move, has_any_of, is_free, move_to, was_moved};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("couldn't run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("{0}")]
    Git(String),
}

type Result<T> = std::result::Result<T, GitError>;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
    pub base: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unsaved {
    pub uncommitted: bool,
    pub unpushed: u32,
}

pub const DEVICES: &str = "devices";
const MOST_PACKED: usize = 32 * 1024 * 1024;

pub enum Toward {
    Fetching,
    Pushing,
    Url(String),
}

#[derive(Debug, PartialEq)]
pub struct Remote {
    pub written: String,
    pub repository: String,
}

fn git<S: AsRef<OsStr>>(dir: &Path, args: impl IntoIterator<Item = S>) -> Result<String> {
    Ok(String::from_utf8_lossy(&git_bytes(dir, args)?)
        .trim_end()
        .to_owned())
}

static CHANGING: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = LazyLock::new(Mutex::default);

fn one_at_a_time<T>(repo: &Path, change: impl FnOnce() -> T) -> T {
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_owned());
    let turn = {
        let mut changing = CHANGING.lock().unwrap_or_else(PoisonError::into_inner);
        changing.retain(|_, turn| turn.strong_count() > 0);
        let known = changing.get(&repo).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let turn = Arc::default();
            changing.insert(repo, Arc::downgrade(&turn));
            turn
        })
    };
    let _only_one = turn.lock().unwrap_or_else(PoisonError::into_inner);
    change()
}

fn verb<S: AsRef<OsStr>>(args: &[S]) -> String {
    let mut args = args.iter().map(|arg| arg.as_ref().to_string_lossy());
    while let Some(arg) = args.next() {
        if arg == "-c" {
            args.next();
        } else if !arg.starts_with('-') {
            return arg.into_owned();
        }
    }
    String::new()
}

fn git_bytes<S: AsRef<OsStr>>(dir: &Path, args: impl IntoIterator<Item = S>) -> Result<Vec<u8>> {
    git_with(dir, args, None)
}

fn git_with<S: AsRef<OsStr>>(
    dir: &Path,
    args: impl IntoIterator<Item = S>,
    passage: Option<&Passage>,
) -> Result<Vec<u8>> {
    run(through(passage), dir, args)
}

fn through(passage: Option<&Passage>) -> Command {
    let mut git = git::command();
    if let Some(passage) = passage {
        let (name, key) = passage.key();
        git.args(passage.settings()).env(name, key);
    }
    git
}

fn run<S: AsRef<OsStr>>(
    mut git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    let args: Vec<S> = args.into_iter().collect();
    let verb = verb(&args);
    let span = meh_telemetry::process("git", &verb);
    let out = git
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .output()?;
    let code = out.status.code();
    if is_an_answer(&verb, code) {
        meh_telemetry::answered(&span, code);
    } else {
        meh_telemetry::exited(&span, code);
    }
    if !out.status.success() {
        return Err(GitError::Git(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
    }
    Ok(out.stdout)
}

fn is_an_answer(verb: &str, code: Option<i32>) -> bool {
    match code {
        Some(1) => ["config", "diff", "ls-files", "merge-base", "rev-parse"].contains(&verb),
        Some(2) => verb == "remote",
        _ => false,
    }
}

pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 40 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "thread".to_owned()
    } else {
        out.to_owned()
    }
}

pub fn create(repo: &Path, root: &Path, title: &str, from: &str) -> Result<Worktree> {
    one_at_a_time(root, || {
        one_at_a_time(repo, || add(repo, root, title, from))
    })
}

fn add(repo: &Path, root: &Path, title: &str, from: &str) -> Result<Worktree> {
    let base = git(
        repo,
        [
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{from}^{{commit}}"),
        ],
    )?;
    let slug = slug(title);
    for n in 1.. {
        let name = if n == 1 {
            slug.clone()
        } else {
            format!("{slug}-{n}")
        };
        let (branch, path) = (format!("meh/{name}"), root.join(&name));
        let taken = git(
            repo,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        );
        if taken.is_ok() || path.exists() {
            continue;
        }
        let args: [&OsStr; 7] = [
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "-b".as_ref(),
            branch.as_ref(),
            path.as_ref(),
            base.as_ref(),
        ];
        git(repo, args)?;
        return Ok(Worktree { path, branch, base });
    }
    unreachable!("the loop only ends by returning")
}

fn descends(dir: &Path, older: &str, newer: &str) -> Option<bool> {
    match git(dir, ["merge-base", "--is-ancestor", older, newer]) {
        Ok(_) => Some(true),
        Err(GitError::Git(why)) if why.is_empty() => Some(false),
        Err(_) => None,
    }
}

fn is_ancestor(dir: &Path, older: &str, newer: &str) -> bool {
    descends(dir, older, newer) == Some(true)
}

#[derive(Clone, Debug, PartialEq)]
struct Heads {
    own: String,
    remote: String,
    local: Option<String>,
}

impl Heads {
    fn main(&self, mut is_older: impl FnMut(&str, &str) -> bool) -> &str {
        let ahead = self.local.as_ref();
        ahead
            .filter(|local| is_older(&self.remote, local))
            .unwrap_or(&self.remote)
    }
}

fn heads(dir: &Path) -> Option<Heads> {
    let format = "--format=%(HEAD) %(objectname) %(refname) %(symref)";
    let origin = "refs/remotes/origin/HEAD";
    let said = git(dir, ["for-each-ref", format, origin, "refs/heads"]).ok()?;
    let all = said.lines().filter_map(|line| {
        let (is_own, rest) = line.split_at_checked(2)?;
        let mut parts = rest.split(' ');
        let (commit, name) = (parts.next()?, parts.next()?);
        Some((is_own == "* ", commit, name, parts.next()))
    });
    let all: Vec<_> = all.collect();
    let (_, remote, _, points_to) = all.iter().find(|(_, _, name, _)| *name == origin)?;
    let main = points_to.and_then(|to| to.strip_prefix("refs/remotes/origin/"));
    let local = all.iter().find(|(_, _, name, _)| {
        let name = name.strip_prefix("refs/heads/");
        name.is_some() && name == main
    });
    let own = all.iter().find(|(is_own, ..)| *is_own);
    let own = match own {
        Some((_, commit, ..)) => (*commit).to_owned(),
        None => git(dir, ["rev-parse", "--verify", "--quiet", "HEAD"]).ok()?,
    };
    Some(Heads {
        own,
        remote: (*remote).to_owned(),
        local: local.map(|(_, commit, ..)| (*commit).to_owned()),
    })
}

type Started = (String, Heads);

static SINCE: LazyLock<Mutex<HashMap<PathBuf, (Started, String)>>> = LazyLock::new(Mutex::default);

fn since(tree: &Worktree) -> String {
    let started = &tree.base;
    let Some(heads) = heads(&tree.path) else {
        return started.clone();
    };
    let of = (started.clone(), heads);
    let known = || SINCE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((known_for, since)) = known().get(&tree.path)
        && *known_for == of
    {
        return since.clone();
    }
    let Some((since, is_sure)) = find_since(&tree.path, started, &of.1) else {
        return started.clone();
    };
    if is_sure {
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
    Some((since, is_sure))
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
        let text = std::fs::read(tree.path.join(&path)).unwrap_or_default();
        let lines = if text.contains(&0) {
            0
        } else {
            text.split(|&b| b == b'\n').count()
        };
        let added = lines.saturating_sub(usize::from(text.ends_with(b"\n"))) as u32;
        changes.push(FileChange {
            path,
            added,
            removed: 0,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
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
        || git(&tree.path, ["cat-file", "-e", &format!("{since}:{path}")]).is_ok();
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

pub fn has_commits(tree: &Worktree) -> Result<bool> {
    Ok(git(&tree.path, ["rev-parse", "HEAD"])? != tree.base)
}

pub fn has_nothing_saved(repo: &Path, tree: &Worktree) -> Result<bool> {
    let has_uncommitted = git(
        repo,
        ["rev-parse", "--verify", "--quiet", &uncommitted(tree)],
    );
    let ended_at = git(repo, ["rev-parse", "--verify", &kept(tree)])?;
    Ok(has_uncommitted.is_err() && ended_at == tree.base)
}

pub fn pushed(dir: &Path, branch: &str) -> Option<String> {
    let branch = format!("refs/remotes/origin/{branch}");
    git(dir, ["rev-parse", "--verify", "--quiet", &branch]).ok()
}

pub fn has_pushed_since(dir: &Path, branch: &str, commit: &str) -> bool {
    pushed(dir, branch).is_some_and(|pushed| {
        pushed != commit && has_commit(dir, commit) && !is_ancestor(dir, &pushed, commit)
    })
}

fn has_commit(repo: &Path, commit: &str) -> bool {
    let mut git = git::command();
    git.env("GIT_NO_LAZY_FETCH", "1");
    let commit = format!("{commit}^{{commit}}");
    run(git, repo, ["cat-file", "-e", &commit]).is_ok()
}

pub fn checked_out(tree: &Worktree) -> Result<Option<String>> {
    let branch = git(&tree.path, ["branch", "--show-current"])?;
    Ok(Some(branch.trim().to_owned()).filter(|branch| !branch.is_empty()))
}

fn status(folder: &Path) -> Result<Vec<String>> {
    let all = ["--untracked-files=all", "--ignore-submodules=none"];
    let ask = ["status", "--porcelain=v2", "-z", "--no-renames"];
    let said = git(folder, ask.into_iter().chain(all))?;
    let entries = said.split_terminator('\0');
    let entries = entries.filter(|entry| !entry.starts_with("# "));
    Ok(entries.map(str::to_owned).collect())
}

pub fn last_worked_in_ms(tree: &Worktree) -> Result<u64> {
    let committed = git(&tree.path, ["log", "-1", "--format=%ct", "HEAD", "--"])?;
    let committed_ms = committed.parse::<u64>().unwrap_or(0) * 1000;
    let entries = status(&tree.path)?;
    let changed_ms = entries.iter().filter_map(|entry| {
        let fields = match entry.split_once(' ')?.0 {
            "?" => 2,
            "u" => 11,
            _ => 9,
        };
        let path = entry.splitn(fields, ' ').nth(fields - 1)?;
        let changed = tree.path.join(path).symlink_metadata().ok()?.modified();
        let since = changed.ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(since.as_millis() as u64)
    });
    Ok(changed_ms.fold(committed_ms, u64::max))
}

fn is_dirty(folder: &Path) -> Result<bool> {
    Ok(!status(folder)?.is_empty())
}

fn loses_files(tree: &Worktree) -> Result<bool> {
    Ok(has_hidden_work(tree)? || is_dirty(&tree.path)?)
}

fn has_hidden_work(tree: &Worktree) -> Result<bool> {
    let own = submodules::folder_of(&tree.path)?;
    Ok(submodules::holds_changes(&own)?
        || off_branch::has_commits(tree)?
        || submodules::have_work(tree, &own)?)
}

pub fn unsaved(tree: &Worktree) -> Result<Unsaved> {
    let uncommitted = match loses_files(tree) {
        Err(error) if tree.path.is_dir() => {
            tracing::warn!("exception.message" = %error, "couldn't look for work in a worktree");
            return Ok(Unsaved {
                uncommitted: true,
                unpushed: 0,
            });
        }
        loses => loses?,
    };
    let range = format!("{}..HEAD", tree.base);
    let but = format!("--exclude={DEVICES}/*");
    let count = git(
        &tree.path,
        ["rev-list", "--count", &range, "--not", &but, "--remotes"],
    )?;
    let unpushed = count
        .parse()
        .map_err(|_| GitError::Git(format!("odd count: {count}")))?;
    Ok(Unsaved {
        uncommitted,
        unpushed,
    })
}

pub fn remove(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || {
        if loses_files(tree)? {
            let why = "it has work that isn't committed, or that only this worktree has";
            return Err(GitError::Git(why.to_owned()));
        }
        let flags: &[&str] = match submodules::are_in(tree)? {
            true => &["--force"],
            false => &[],
        };
        remove_with(repo, tree, flags)
    })
}

pub fn remove_with_unsaved(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || remove_with(repo, tree, &["--force"]))
}

fn remove_with(repo: &Path, tree: &Worktree, flags: &[&str]) -> Result<()> {
    git(&tree.path, ["update-ref", &kept(tree), "HEAD"])?;
    let args = ["worktree", "remove"].iter().chain(flags);
    let args = args.map(AsRef::<OsStr>::as_ref);
    git(repo, args.chain([tree.path.as_ref()])).map(drop)
}

pub fn can_be_saved(tree: &Worktree) -> Result<bool> {
    saves_everything(tree).or_else(|error| {
        tracing::warn!("exception.message" = %error, "couldn't tell if a worktree can be saved");
        Ok(false)
    })
}

fn saves_everything(tree: &Worktree) -> Result<bool> {
    if has_hidden_work(tree)? {
        return Ok(false);
    }
    let misses = |entry: &String| match entry.split_once(' ') {
        Some(("?", path)) => path.ends_with('/'),
        Some(("u", _)) => true,
        Some((_, change)) => change
            .split(' ')
            .nth(1)
            .is_some_and(|it| it.starts_with('S')),
        None => true,
    };
    Ok(!status(&tree.path)?.iter().any(misses))
}

pub fn remove_and_save(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || {
        if !saves_everything(tree)? {
            let why = "it has work that a snapshot would miss";
            return Err(GitError::Git(why.to_owned()));
        }
        save(repo, tree)?;
        remove_with(repo, tree, &["--force"])
    })
}

fn save(repo: &Path, tree: &Worktree) -> Result<()> {
    let why = "Not committed when its folder was deleted";
    let committed = git(&tree.path, ["rev-parse", "HEAD^{tree}"])?;
    let staged = git(&tree.path, ["write-tree"])?;
    let files = all_files(tree)?;
    let commit = if staged != committed {
        let staged = commit_of(tree, &staged, &["HEAD"], why)?;
        commit_of(tree, &files, &["HEAD", &staged], why)?
    } else if files != committed {
        commit_of(tree, &files, &["HEAD"], why)?
    } else {
        return Ok(());
    };
    git(repo, ["update-ref", &uncommitted(tree), &commit]).map(drop)
}

fn all_files(tree: &Worktree) -> Result<String> {
    let own = submodules::folder_of(&tree.path)?;
    let (index, copy) = (own.join("index"), own.join("meh-index"));
    let _ = std::fs::remove_file(own.join("meh-index.lock"));
    std::fs::copy(&index, &copy)?;
    let written = std::fs::metadata(&index)?.modified()?;
    let opened = std::fs::File::options().write(true).open(&copy)?;
    opened.set_modified(written)?;
    let with_the_copy = |args: &[&str]| {
        let mut git = git::command();
        git.env("GIT_INDEX_FILE", &copy);
        run(git, &tree.path, args)
    };
    with_the_copy(&["add", "--all"])?;
    with_the_copy(&["diff", "--quiet", "--no-ext-diff"])
        .map_err(|_| GitError::Git("a snapshot would miss some of its changes".to_owned()))?;
    let files = with_the_copy(&["write-tree"])?;
    Ok(String::from_utf8_lossy(&files).trim_end().to_owned())
}

fn commit_of(tree: &Worktree, files: &str, parents: &[&str], why: &str) -> Result<String> {
    let user = ["-c", "user.name=meh", "-c", "user.email=meh@localhost"];
    let parents = parents.iter().flat_map(|parent| ["-p", parent]);
    let commit = user.into_iter().chain(["commit-tree", files, "-m", why]);
    git(&tree.path, commit.chain(parents))
}

fn bring_back_uncommitted(repo: &Path, tree: &Worktree) -> Result<()> {
    let saved = uncommitted(tree);
    if git(repo, ["rev-parse", "--verify", "--quiet", &saved]).is_err() {
        return Ok(());
    }
    let (started, staged) = (format!("{saved}^1"), format!("{saved}^2"));
    bring_back(tree, &started, &saved, "--worktree")?;
    if git(repo, ["rev-parse", "--verify", "--quiet", &staged]).is_ok() {
        bring_back(tree, &started, &staged, "--staged")?;
    }
    git(repo, ["update-ref", "-d", &saved]).map(drop)
}

fn bring_back(tree: &Worktree, started: &str, saved: &str, to: &str) -> Result<()> {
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

pub fn drop_branch_merged_at(repo: &Path, tree: &Worktree, commit: &str) -> Result<()> {
    if git(repo, ["rev-parse", &kept(tree)])? != commit {
        return Ok(());
    }
    let args = ["branch", "--quiet", "-D", &tree.branch];
    one_at_a_time(repo, || git(repo, args)).map(drop)
}

pub fn forget(repo: &Path, tree: &Worktree) -> Result<()> {
    git(repo, ["update-ref", "-d", &uncommitted(tree)])?;
    git(repo, ["update-ref", "-d", &kept(tree)]).map(drop)
}

pub fn discard(repo: &Path, tree: &Worktree) -> Result<()> {
    let path = tree.path.as_ref();
    let _ = forget(repo, tree);
    let args: [&OsStr; 4] = [
        "worktree".as_ref(),
        "remove".as_ref(),
        "--force".as_ref(),
        path,
    ];
    if tree.path.exists() {
        one_at_a_time(repo, || git(repo, args)).map(drop)
    } else {
        Ok(())
    }
}

fn kept(tree: &Worktree) -> String {
    format!("refs/meh/{}", tree.branch.trim_start_matches("meh/"))
}

fn uncommitted(tree: &Worktree) -> String {
    format!(
        "refs/meh-uncommitted/{}",
        tree.branch.trim_start_matches("meh/")
    )
}

pub fn restore(repo: &Path, tree: &Worktree) -> Result<()> {
    one_at_a_time(repo, || add_again(repo, tree))?;
    bring_back_uncommitted(repo, tree)
}

pub fn comes_back_at(repo: &Path, tree: &Worktree) -> Result<String> {
    let there = [own_branch(tree), kept(tree)];
    let mut there = there.into_iter();
    let found = there.find(|its| git(repo, ["rev-parse", "--verify", "--quiet", its]).is_ok());
    found.ok_or_else(|| {
        let why = "its worktree was cleaned up and its branch is gone, so it can't go on";
        GitError::Git(why.to_owned())
    })
}

fn own_branch(tree: &Worktree) -> String {
    format!("refs/heads/{}", tree.branch)
}

fn add_again(repo: &Path, tree: &Worktree) -> Result<()> {
    git(repo, ["worktree", "prune"])?;
    let at = comes_back_at(repo, tree)?;
    let path: &OsStr = tree.path.as_ref();
    if at == own_branch(tree) {
        let args: [&OsStr; 5] = [
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            path,
            tree.branch.as_ref(),
        ];
        return git(repo, args).map(drop);
    }
    let args: [&OsStr; 7] = [
        "worktree".as_ref(),
        "add".as_ref(),
        "--quiet".as_ref(),
        "-b".as_ref(),
        tree.branch.as_ref(),
        path,
        at.as_ref(),
    ];
    git(repo, args).map(drop)
}

pub fn pack(repo: &Path, tree: &Worktree) -> Result<Commits> {
    let branch = tree.branch.clone();
    let own = format!("refs/heads/{branch}");
    let commit = git(
        repo,
        ["rev-parse", "--verify", &format!("{own}^{{commit}}")],
    )?;
    let theirs = "--remotes=origin";
    let new = git(repo, ["rev-list", "--count", &own, "--not", theirs])?;
    let bundle = if new == "0" {
        vec![]
    } else {
        git_bytes(
            repo,
            ["bundle", "create", "--quiet", "-", &own, "--not", theirs],
        )?
    };
    let bundle = if bundle.len() > MOST_PACKED {
        vec![]
    } else {
        bundle
    };
    Ok(Commits {
        branch,
        commit,
        bundle: Bytes(bundle),
    })
}

pub fn receive(
    repo: &Path,
    commits: &Commits,
    name: Option<&str>,
    passage: Option<&Passage>,
) -> Result<()> {
    let Commits {
        branch,
        commit,
        bundle,
    } = commits;
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(GitError::Git("that isn't a commit".to_owned()));
    }
    let known = || has_commit(repo, commit);
    if !known() {
        let _ = git_with(repo, ["fetch", "--quiet", "origin"], passage);
    }
    if !known() && !bundle.0.is_empty() {
        let scratch = Scratch::new()?;
        let file = scratch.join("commits.bundle");
        std::fs::write(&file, &bundle.0)?;
        let from = format!("refs/heads/{branch}");
        let path = file.to_string_lossy();
        let args = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            &*path,
            &from,
        ];
        git(repo, args)?;
    }
    if !known() {
        let error = format!(
            "the commits on {branch} are too big to send. Push that branch, then try again"
        );
        return Err(GitError::Git(error));
    }
    if let Some(name) = name {
        git(
            repo,
            ["update-ref", &format!("refs/remotes/{name}"), commit],
        )?;
    }
    Ok(())
}

pub fn clone(remote: &str, to: &Path, passage: Option<&Passage>) -> Result<()> {
    let args = [
        "clone".as_ref(),
        "--quiet".as_ref(),
        "--".as_ref(),
        remote.as_ref(),
        to.as_os_str(),
    ];
    git_with(Path::new("."), args, passage).map(drop)
}

pub fn top(path: &Path) -> Result<PathBuf> {
    git(path, ["rev-parse", "--show-toplevel"]).map(PathBuf::from)
}

pub fn push(tree: &Worktree, passage: Option<&Passage>) -> Result<()> {
    let to = format!("HEAD:refs/heads/{}", tree.branch);
    let args = ["push", "--quiet", "--set-upstream", "origin", &to];
    git_with(&tree.path, args, passage).map(drop)
}

pub fn on_github(folder: &Path, toward: &Toward) -> Option<Remote> {
    let ask = |args: &[&str]| {
        let said = git(folder, args).ok()?;
        said.lines().next().map(str::to_owned)
    };
    let fetches_from = || ask(&["config", "--get-all", "remote.origin.url"]);
    let (written, leads_to) = match toward {
        Toward::Fetching => (fetches_from()?, ask(&["ls-remote", "--get-url", "origin"])?),
        Toward::Pushing => (
            ask(&["config", "--get-all", "remote.origin.pushurl"]).or_else(fetches_from)?,
            ask(&["remote", "get-url", "--push", "origin"])?,
        ),
        Toward::Url(url) => (url.clone(), ask(&["ls-remote", "--get-url", "--", url])?),
    };
    let repository = leads_to
        .starts_with("https://")
        .then(|| github_repository(&leads_to))??;
    Some(Remote {
        written,
        repository,
    })
}

pub fn remote(repo: &Path) -> Option<String> {
    remote_called(repo, "origin")
}

pub fn remote_called(repo: &Path, name: &str) -> Option<String> {
    let remote = git(repo, ["remote", "get-url", name]).ok()?;
    Some(without_a_name(remote))
}

pub fn remote_in(config: &Path) -> Option<String> {
    let top = Path::new("/");
    let args = ["config", "--no-includes", "--get-all", "--file"].map(OsStr::new);
    let which = [config.as_os_str(), OsStr::new("remote.origin.url")];
    let written = git(top, [args.as_slice(), &which].concat()).ok()?;
    let first = written.lines().next()?;
    let remote = git(top, ["ls-remote", "--get-url", "--", first]).ok()?;
    Some(without_a_name(remote))
}

fn without_a_name(remote: String) -> String {
    let Some((scheme @ ("https" | "http"), rest)) = remote.split_once("://") else {
        return remote;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    format!("{scheme}://{host}/{path}")
}

const GIVES_UP: [&str; 4] = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=10"];

pub fn fetch(repo: &Path, passage: Option<&Passage>) -> Result<()> {
    let args = GIVES_UP.into_iter().chain(["fetch", "--quiet", "origin"]);
    git_with(repo, args, passage).map(drop)
}

pub fn would_start_at(repo: &Path) -> Option<String> {
    let own = || git(repo, ["rev-parse", "--verify", "--quiet", "HEAD"]).ok();
    main(repo).or_else(own)
}

fn main(repo: &Path) -> Option<String> {
    let is_older = |older: &str, newer: &str| is_ancestor(repo, older, newer);
    Some(heads(repo)?.main(is_older).to_owned())
}

pub fn start_point(repo: &Path, passage: Option<&Passage>) -> Result<String> {
    let fetched = fetch(repo, passage);
    if let Some(main) = main(repo) {
        return Ok(main);
    }
    if fetched.is_ok() || remote(repo).is_none() {
        one_at_a_time(repo, || make_the_first_commit(repo, false))?;
    }
    git(repo, ["rev-parse", "HEAD"])
}

pub fn copy(repo: &Path, to: &Path, files: &[String]) -> std::io::Result<()> {
    for file in files {
        let relative = Path::new(file);
        let inside = relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !inside {
            let error = format!("{file} isn't inside the project");
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, error));
        }
        let (from, to) = (repo.join(relative), to.join(relative));
        if !from.is_file() || to.exists() {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn git_can_say_no_without_having_failed() {
        for (verb, code, is_answer) in [
            ("merge-base", Some(1), true),
            ("merge-base", Some(128), false),
            ("remote", Some(2), true),
            ("remote", Some(1), false),
            ("push", Some(1), false),
            ("diff", None, false),
        ] {
            assert_eq!(is_an_answer(verb, code), is_answer, "{verb} {code:?}");
        }
    }

    #[test]
    fn a_report_says_that_git_failed_and_keeps_what_it_printed() {
        use crate::{log_error, worker::WorkerError};
        use meh_telemetry::testing::reports;

        let repo = Repo::new();
        let git = || {
            let refused = super::git(&repo.repo(), ["branch", "--delete", "secret-plan"]);
            WorkerError::from(refused.unwrap_err())
        };
        assert!(git().to_string().contains("secret-plan"));
        let script = || WorkerError::Agent("ran out of secret-plan\nand more".to_owned());
        for (error, kind) in [
            (&git as &dyn Fn() -> WorkerError, "Git(Git(…))"),
            (&script, "Agent(…)"),
        ] {
            let log = || {
                log_error("couldn't make a folder", Err::<(), _>(error()));
            };
            let sent = reports(false, log);
            let [report] = &sent[..] else {
                panic!("{sent:?}");
            };
            let why = &report["exception"]["values"][0];
            assert_eq!(why["type"], "couldn't make a folder");
            assert_eq!(why["value"], kind);
            let frames = why["stacktrace"]["frames"].as_array().unwrap();
            let last = frames.last().unwrap().to_string();
            assert!(last.contains("mehd") && !last.contains("sentry"), "{last}");
            assert!(!report.to_string().contains("secret"), "{report:#}");

            let full = &reports(true, log)[0]["exception"]["values"][0]["value"];
            assert!(full.as_str().unwrap().contains("secret-plan"), "{full}");
        }
    }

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
                scope.spawn(|| discard(&from, tree).unwrap());
            }
        });
        assert!(trees.iter().all(|tree| !tree.path.exists()));
    }

    #[test]
    fn a_trace_says_what_git_was_asked_for() {
        assert_eq!(
            verb(&["-c", "a=b", "-c", "c=d", "fetch", "origin"]),
            "fetch"
        );
        assert_eq!(verb(&["worktree", "add"]), "worktree");
        assert_eq!(verb(&["--git-dir=/a", "rev-list", "--all"]), "rev-list");
        assert_eq!(verb::<&str>(&[]), "");
    }

    #[test]
    fn a_commit_is_replaced_only_by_a_newer_push_from_here() {
        let repo = Repo::new();
        let tree = repo.thread("Fix it");
        let head = || {
            git(&tree.path, ["rev-parse", "HEAD"])
                .unwrap()
                .trim()
                .to_owned()
        };
        let push = |more: &str| {
            let to = format!("HEAD:refs/heads/{}", tree.branch);
            git(&tree.path, ["push", "--quiet", more, "origin", &to]).unwrap();
        };
        let is_replaced = |commit: &str| has_pushed_since(&repo.repo(), &tree.branch, commit);
        commit(&tree.path, "one");
        let first = head();
        assert!(!is_replaced(&first));
        push("--no-force");
        assert!(!is_replaced(&first));
        commit(&tree.path, "two");
        assert!(!is_replaced(&first));
        push("--no-force");
        let second = head();
        assert!(is_replaced(&first) && !is_replaced(&second));
        git(&tree.path, ["commit", "--quiet", "--amend", "-m", "again"]).unwrap();
        push("--force");
        assert!(is_replaced(&second) && !is_replaced(&head()));
        commit(&tree.path, "three");
        assert!(!is_replaced(&head()), "it was pushed by another name");
        let of_someone_else = "b".repeat(40);
        assert!(!is_replaced(&of_someone_else) && !is_replaced(""));
    }

    pub(super) struct Repo {
        pub(super) dir: meh_testing::Folder,
    }

    impl Repo {
        pub(super) fn new() -> Self {
            let dir = meh_testing::Folder::new();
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

        pub(super) fn repo(&self) -> PathBuf {
            self.dir.join("repo")
        }

        pub(super) fn thread(&self, title: &str) -> Worktree {
            create(&self.repo(), &self.dir.join("trees"), title, "main").unwrap()
        }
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

    pub(super) fn give_identity(dir: &Path) {
        let config = ["rev-parse", "--git-path", "config"];
        let config = dir.join(git(dir, config).unwrap());
        let has = fs::read_to_string(&config).unwrap();
        fs::write(config, has + IDENTITY).unwrap();
    }

    pub(super) fn commit(dir: &Path, file: &str) {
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
    fn slugs_are_short_and_safe() {
        assert_eq!(slug("Fix token refresh race!"), "fix-token-refresh-race");
        assert_eq!(slug("--upload-pack=evil ../../x"), "upload-pack-evil-x");
        assert_eq!(slug("日本語"), "thread");
        assert!(slug(&"long title ".repeat(20)).len() <= 40);
    }

    #[test]
    fn threads_with_the_same_title_get_their_own_folder_and_branch() {
        let repo = Repo::new();
        let (a, b) = (repo.thread("Fix race"), repo.thread("Fix race"));
        assert_eq!(
            (a.branch.as_str(), b.branch.as_str()),
            ("meh/fix-race", "meh/fix-race-2")
        );
        commit(&a.path, "only-in-a");
        assert!(!b.path.join("only-in-a").exists());
        assert!(!repo.repo().join("only-in-a").exists());
    }

    #[test]
    fn a_remote_never_carries_a_token() {
        let repo = Repo::new();
        for (set, told) in [
            (
                "https://dana:ghp_secret@github.com/acme/api.git",
                "https://github.com/acme/api.git",
            ),
            (
                "https://github.com/acme/@api",
                "https://github.com/acme/@api",
            ),
            ("git@github.com:acme/api.git", "git@github.com:acme/api.git"),
        ] {
            git(&repo.repo(), ["remote", "set-url", "origin", set]).unwrap();
            assert_eq!(remote(&repo.repo()).as_deref(), Some(told));
        }
    }

    #[test]
    fn commits_travel_to_another_computer_and_back() {
        let here = Repo::new();
        let there = here.dir.join("there");
        clone(here.dir.join("remote.git").to_str().unwrap(), &there, None).unwrap();
        give_identity(&there);
        let parent = here.thread("Parent");
        let nothing = pack(&here.repo(), &parent).unwrap();
        assert!(nothing.bundle.0.is_empty());
        receive(&there, &nothing, None, None).unwrap();

        commit(&parent.path, "from-parent");
        let sent = pack(&here.repo(), &parent).unwrap();
        receive(&there, &sent, None, None).unwrap();
        let trees = here.dir.join("trees-there");
        let child = create(&there, &trees, "Child", &sent.commit).unwrap();
        assert!(child.path.join("from-parent").exists());

        commit(&child.path, "from-child");
        let name = format!("{DEVICES}/gpu-01/child");
        receive(
            &here.repo(),
            &pack(&there, &child).unwrap(),
            Some(&name),
            None,
        )
        .unwrap();
        git(&parent.path, ["merge", "--quiet", &name]).unwrap();
        assert!(parent.path.join("from-child").exists());
        assert_eq!(
            unsaved(&parent).unwrap().unpushed,
            2,
            "on another device isn't pushed"
        );

        let lost = Commits {
            bundle: Bytes(vec![]),
            commit: "0123abcd".repeat(5),
            ..sent
        };
        assert!(
            receive(&there, &lost, None, None)
                .unwrap_err()
                .to_string()
                .contains("too big")
        );
        let odd = Commits {
            commit: "--upload-pack=x".into(),
            ..lost
        };
        assert!(receive(&there, &odd, None, None).is_err());
    }

    #[test]
    fn the_branch_is_the_one_an_agent_switched_to() {
        let repo = Repo::new();
        let tree = repo.thread("Fix race");
        let now = || checked_out(&tree).unwrap();
        assert_eq!(now().as_deref(), Some("meh/fix-race"));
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
    fn knows_what_would_be_lost() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        assert_eq!(unsaved(&tree).unwrap(), Unsaved::default());
        fs::write(tree.path.join("new"), "x").unwrap();
        assert_eq!(
            unsaved(&tree).unwrap(),
            Unsaved {
                uncommitted: true,
                unpushed: 0
            }
        );
        commit(&tree.path, "new");
        assert_eq!(
            unsaved(&tree).unwrap(),
            Unsaved {
                uncommitted: false,
                unpushed: 1
            }
        );
        git(&tree.path, ["push", "--quiet", "origin", "HEAD"]).unwrap();
        assert_eq!(unsaved(&tree).unwrap(), Unsaved::default());
    }

    #[test]
    fn a_name_or_a_stash_never_keeps_a_worktree() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        fs::write(repo.repo().join("README.md"), "changed").unwrap();
        git(&repo.repo(), ["stash", "--quiet"]).unwrap();
        git(&repo.repo(), ["config", "status.showStash", "true"]).unwrap();
        assert!(!unsaved(&tree).unwrap().uncommitted);
        fs::write(tree.path.join("User Story.md"), "x").unwrap();
        git(&tree.path, ["mv", "README.md", "Read Some.md"]).unwrap();
        assert!(can_be_saved(&tree).unwrap());
    }

    #[test]
    fn work_written_while_a_removal_waits_is_kept() {
        let repo = Repo::new();
        let main = repo.repo();
        let at = main.canonicalize().unwrap();
        let in_line = || CHANGING.lock().unwrap()[&at].strong_count();
        for save in [false, true] {
            let tree = repo.thread("Work");
            let nested = tree.path.join("nested");
            let removed = std::thread::scope(|scope| {
                let removing = one_at_a_time(&main, || {
                    let removing = scope.spawn(|| match save {
                        true => remove_and_save(&main, &tree),
                        false => remove(&main, &tree),
                    });
                    meh_testing::blocks_until(in_line, |in_line| *in_line == 2);
                    fs::create_dir(&nested).unwrap();
                    git(&nested, ["init", "--quiet"]).unwrap();
                    removing
                });
                removing.join().unwrap()
            });
            assert!(removed.is_err() && nested.exists(), "{save}");
        }
    }

    #[test]
    fn deleting_leaves_only_the_branch() {
        let repo = Repo::new();
        let (tree, old) = (repo.thread("Work"), repo.thread("Old"));
        fs::write(tree.path.join("new"), "x").unwrap();
        discard(&repo.repo(), &tree).unwrap();
        remove(&repo.repo(), &old).unwrap();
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
    fn a_merged_branch_can_go_and_its_folder_still_come_back_until_the_snapshot_goes() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        commit(&tree.path, "new");
        let merged = git(&tree.path, ["rev-parse", "HEAD"]).unwrap();
        let branch = format!("refs/heads/{}", tree.branch);
        let has_branch = || git(&repo.repo(), ["rev-parse", "--verify", &branch]);
        let go = || {
            remove(&repo.repo(), &tree).unwrap();
            drop_branch_merged_at(&repo.repo(), &tree, &merged).unwrap();
        };
        remove(&repo.repo(), &tree).unwrap();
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
    fn what_wasnt_committed_comes_back_with_its_folder_once() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        commit(&tree.path, "old");
        commit(&tree.path, "changed");
        fs::remove_file(tree.path.join("old")).unwrap();
        fs::write(tree.path.join("changed"), "again").unwrap();
        fs::write(tree.path.join("new"), "x").unwrap();
        assert!(can_be_saved(&tree).unwrap());
        remove_and_save(&repo.repo(), &tree).unwrap();
        assert!(!tree.path.exists());

        restore(&repo.repo(), &tree).unwrap();
        let read = |file: &str| fs::read_to_string(tree.path.join(file)).ok();
        assert_eq!(read("old"), None);
        assert_eq!(read("changed").unwrap(), "again");
        assert_eq!(read("new").unwrap(), "x");
        assert_eq!(
            unsaved(&tree).unwrap(),
            Unsaved {
                uncommitted: true,
                unpushed: 2
            }
        );

        remove_with_unsaved(&repo.repo(), &tree).unwrap();
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(read("new"), None, "you said it could go");

        fs::write(tree.path.join("new"), "x").unwrap();
        remove_and_save(&repo.repo(), &tree).unwrap();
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

        assert!(can_be_saved(&tree).unwrap());
        remove_and_save(&repo.repo(), &tree).unwrap();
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
            remove_and_save(&repo.repo(), tree).unwrap();
            restore(&repo.repo(), tree).unwrap();
            assert_eq!(status(tree), "AD new");
            assert_eq!(git(&tree.path, ["show", ":new"]).unwrap(), "staged");
        }
        git(&from_files.path, ["rm", "-r", "--quiet", "--force", "."]).unwrap();
        let before = status(&from_files);
        remove_and_save(&repo.repo(), &from_files).unwrap();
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
            remove_and_save(&repo.repo(), &tree).unwrap();
            let saved = uncommitted(&tree);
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
            remove(&repo.repo(), &tree).unwrap();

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
            remove_and_save(&repo.repo(), &tree).unwrap();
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
        assert!(remove_and_save(&repo.repo(), &tree).is_err());
        assert_eq!(
            fs::read_to_string(tree.path.join("out/file")).unwrap(),
            "new"
        );

        let tree = repo.thread("Staged outside");
        let status = || git(&tree.path, ["status", "--porcelain"]).unwrap();
        git(
            &tree.path,
            ["rm", "--quiet", "--sparse", "--cached", "out/file"],
        )
        .unwrap();
        fs::write(tree.path.join("in/file"), "new").unwrap();
        let before = status();
        remove_and_save(&repo.repo(), &tree).unwrap();
        restore(&repo.repo(), &tree).unwrap();
        assert_eq!(status(), before);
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
                let saved = uncommitted(&tree) + which;
                assert_eq!(git(&repo.repo(), ["show", &saved]).unwrap(), holds);
            }
        }

        let only = ["sparse-checkout", "set", "--no-cone", "/new"];
        git(&tree.path, only).unwrap();
        fs::write(tree.path.join("outside"), "x").unwrap();
        let before = status();
        assert!(remove_and_save(&repo.repo(), &tree).is_err());
        assert_eq!(status(), before);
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
        assert!(!can_be_saved(&nested).unwrap());

        let loose = repo.thread("Loose");
        git(&loose.path, ["checkout", "--quiet", "--detach"]).unwrap();
        assert!(can_be_saved(&loose).unwrap());
        commit(&loose.path, "on-no-branch");
        assert!(!can_be_saved(&loose).unwrap());
    }

    #[test]
    fn removing_refuses_to_lose_files_and_keeps_the_branch() {
        let repo = Repo::new();
        let tree = repo.thread("Work");
        fs::write(tree.path.join("new"), "x").unwrap();
        assert!(remove(&repo.repo(), &tree).is_err());
        assert!(tree.path.join("new").exists());
        commit(&tree.path, "new");
        remove(&repo.repo(), &tree).unwrap();
        assert!(!tree.path.exists());
        assert!(git(&repo.repo(), ["rev-parse", "--verify", &tree.branch]).is_ok());
    }

    #[test]
    fn a_bad_starting_point_is_an_error_not_an_option() {
        let repo = Repo::new();
        let trees = repo.dir.join("trees");
        assert!(create(&repo.repo(), &trees, "x", "--help").is_err());
        assert!(create(&repo.repo(), &trees, "x", "missing").is_err());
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
    fn looking_again_asks_git_only_what_can_have_changed() {
        let repo = Repo::new();
        super::git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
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
        super::git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
        let tree = repo.thread("Moves on");
        commit(&tree.path, "own.txt");
        let paths = || {
            let changes = changes(&tree).unwrap().into_iter();
            changes.map(|change| change.path).collect::<Vec<_>>()
        };
        assert_eq!(paths(), ["own.txt"]);
        commit(&repo.repo(), "theirs.txt");
        super::git(&repo.repo(), ["push", "--quiet", "origin", "HEAD"]).unwrap();
        assert_eq!(paths(), ["own.txt"]);
        let main = super::git(&repo.repo(), ["rev-parse", "HEAD"]).unwrap();
        super::git(&tree.path, ["merge", "--quiet", "--no-edit", &main]).unwrap();
        assert_eq!(paths(), ["own.txt"], "what it merged isn't its own");
        super::git(&tree.path, ["checkout", "--quiet", "--detach", &main]).unwrap();
        assert_eq!(paths(), [""; 0]);
    }

    #[test]
    fn copies_only_from_inside_the_project() {
        let repo = Repo::new();
        let tree = repo.thread("Copy");
        fs::create_dir(repo.repo().join("config")).unwrap();
        fs::write(repo.repo().join("config/.env"), "A=1").unwrap();
        copy(
            &repo.repo(),
            &tree.path,
            &["config/.env".into(), "missing".into()],
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(tree.path.join("config/.env")).unwrap(),
            "A=1"
        );
        assert!(copy(&repo.repo(), &tree.path, &["../remote.git/config".into()]).is_err());
        assert!(copy(&repo.repo(), &tree.path, &["/etc/passwd".into()]).is_err());
    }

    #[test]
    fn a_new_thread_starts_from_the_newest_default_branch() {
        let repo = Repo::new();
        let head = |rev: &str| git(&repo.repo(), ["rev-parse", rev]).unwrap();
        git(&repo.repo(), ["remote", "set-head", "origin", "main"]).unwrap();
        commit(&repo.repo(), "local.txt");
        assert_eq!(
            head(&start_point(&repo.repo(), None).unwrap()),
            head("main")
        );
        let other = repo.dir.join("other");
        clone(repo.dir.join("remote.git").to_str().unwrap(), &other, None).unwrap();
        give_identity(&other);
        commit(&other, "theirs.txt");
        git(&other, ["push", "--quiet"]).unwrap();
        git(&repo.repo(), ["reset", "--hard", "--quiet", "origin/main"]).unwrap();
        let start = start_point(&repo.repo(), None).unwrap();
        assert_eq!(head(&start), git(&other, ["rev-parse", "HEAD"]).unwrap());
    }

    #[test]
    fn a_removed_folder_comes_back_even_without_its_branch() {
        let repo = Repo::new();
        let tree = repo.thread("Back");
        commit(&tree.path, "work.txt");
        for delete_branch in [false, true] {
            remove(&repo.repo(), &tree).unwrap();
            assert!(!tree.path.exists());
            if delete_branch {
                git(&repo.repo(), ["branch", "--quiet", "-D", &tree.branch]).unwrap();
            }
            restore(&repo.repo(), &tree).unwrap();
            assert!(tree.path.join("work.txt").exists());
        }
    }
}
