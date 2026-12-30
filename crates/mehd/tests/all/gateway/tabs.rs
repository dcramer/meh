use super::{pacing::now_ms, *};
use meh_link::api::views::{GetPanels, Panels};
use mehd::git::{self, git};
use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs::{self, OpenOptions},
    io::Write as _,
    path::Path,
    process::Stdio,
};

const REQUESTS: usize = 200;
const FILES: usize = 3000;
const LINES: usize = 100;
const COMMITS_BEFORE: usize = 500;
const CHANGED: usize = 30;
const CHANGED_IN: usize = 5;
const NEW: usize = 10;
const LINES_IN_NEW: usize = 40;
const EDITS_AMONG: usize = 60;
const COMMITS_EACH: usize = 5;
const CHANGES: &str = "changes";
const SHOWN: [&str; 6] = [
    CHANGES,
    "pull_request",
    "terminal",
    "files",
    "info",
    "own:graph",
];
const TRACED_TO: &str = "GIT_TRACE2";

struct Work {
    tree: PathBuf,
    changed: BTreeSet<usize>,
    added: usize,
}

fn named(file: usize) -> String {
    format!("src/part{}/file{file}.rs", file / 10)
}

fn commits(dir: &Path) {
    let who = ["-c", "user.name=T", "-c", "user.email=t@example.com"];
    let how = ["-c", "commit.gpgsign=false", "commit", "-qam", "more"];
    git(dir, who.into_iter().chain(how)).unwrap();
}

fn fills(repo: &Path) {
    let text = |file: usize, commit: usize| {
        let lines = (0..LINES).map(|line| match line == commit % LINES {
            true => format!("let changed_in_{commit} = {file};\n"),
            false => format!("let line_{line} = compute({file}, {line});\n"),
        });
        lines.collect::<String>()
    };
    let mut said = String::new();
    for commit in 0..COMMITS_BEFORE {
        let from = match commit {
            0 => "from refs/heads/main^0\n",
            _ => "",
        };
        let at = 1_700_000_000 + commit;
        write!(
            said,
            "commit refs/heads/main\ncommitter T <t@example.com> {at} +0000\ndata 1\nm\n{from}"
        )
        .unwrap();
        let touched: Vec<_> = match commit {
            0 => (0..FILES).collect(),
            _ => (0..5).map(|it| (commit * 7 + it * 13) % FILES).collect(),
        };
        for file in touched {
            let text = text(file, commit);
            let (name, length) = (named(file), text.len());
            write!(said, "M 100644 inline {name}\ndata {length}\n{text}\n").unwrap();
        }
    }
    let mut import = git::command();
    let import = import.arg("-C").arg(repo).args(["fast-import", "--quiet"]);
    let mut import = import.stdin(Stdio::piped()).spawn().unwrap();
    let mut takes = import.stdin.take().unwrap();
    takes.write_all(said.as_bytes()).unwrap();
    drop(takes);
    assert!(import.wait().unwrap().success());
    git(repo, ["reset", "--quiet", "--hard", "main"]).unwrap();
}

fn has_an_origin(repo: &Path, origin: &Path) {
    let at = origin.to_str().unwrap();
    git(repo, ["init", "--quiet", "--bare", "-b", "main", at]).unwrap();
    git(repo, ["remote", "add", "origin", at]).unwrap();
    git(repo, ["push", "--quiet", "origin", "main"]).unwrap();
    git(repo, ["fetch", "--quiet", "origin"]).unwrap();
    git(repo, ["remote", "set-head", "origin", "main"]).unwrap();
}

impl Work {
    fn begins(tree: PathBuf) -> Self {
        let mut work = Self {
            tree,
            changed: BTreeSet::new(),
            added: 0,
        };
        for file in 0..CHANGED {
            work.edits(file);
            if file % (CHANGED / CHANGED_IN) == 0 {
                commits(&work.tree);
            }
        }
        for new in 0..NEW {
            let text = "a new line\n".repeat(LINES_IN_NEW);
            fs::write(work.tree.join(format!("new{new}.txt")), text).unwrap();
            work.added += LINES_IN_NEW;
        }
        work
    }

    fn edits(&mut self, file: usize) {
        let at = self.tree.join(named(file));
        let mut file_there = OpenOptions::new().append(true).open(at).unwrap();
        file_there.write_all(b"let more = 1;\n").unwrap();
        self.changed.insert(file);
        self.added += 1;
    }

    fn goes_on(&mut self, request: usize) {
        self.edits(request % EDITS_AMONG);
        if request.is_multiple_of(COMMITS_EACH) {
            commits(&self.tree);
        }
    }

    fn is_shown(&self, panels: &Panels) -> bool {
        let ids: Vec<_> = panels.tabs.iter().map(|tab| &*tab.id).collect();
        let changes = panels.tabs.iter().find(|tab| tab.id == CHANGES);
        let glance = changes.and_then(|tab| tab.glance.as_ref());
        let files = self.changed.len() + NEW;
        let others = panels.tabs.iter().filter(|tab| tab.id != CHANGES);
        let badge = changes.and_then(|tab| tab.badge);
        ids == SHOWN
            && !panels.is_away
            && badge == Some(files as u32)
            && others.into_iter().all(|tab| tab.badge.is_none())
            && glance.is_some_and(|its| {
                its.counts == Some((self.added as u32, 0)) && its.more == format!("{files} files")
            })
    }
}

fn asked_of_git() -> usize {
    let traced = std::env::var_os(TRACED_TO).and_then(|at| fs::read_to_string(at).ok());
    let traced = traced.unwrap_or_default();
    traced.lines().filter(|it| it.contains(" start ")).count()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "gives a number"]
async fn how_long_a_threads_tabs_take_while_it_works() {
    let remote = remote().await;
    remote.ready().await;
    let repo = remote.net.dir.join("repo");
    fills(&repo);
    has_an_origin(&repo, &remote.net.dir.join("origin.git"));
    change(&remote.app, [Asks::Extension(meh_bundle::package("graph"))]).await;
    let thread = remote.start("One").await;
    settled(remote.local_device.worker()).await;
    let tree = remote
        .local_device
        .worker()
        .habitat(thread)
        .unwrap()
        .work_dir();
    let mut work = Work::begins(tree);
    let asked = || GetPanels { thread, only: None };

    let (mut took, mut git_asked) = (vec![], 0);
    let (mut errors, mut wrong) = (0, 0);
    for request in 0..2 * REQUESTS {
        work.goes_on(request);
        let is_counted = request >= REQUESTS;
        let before = asked_of_git();
        let began = now_ms();
        let panels = remote.app.ask(asked()).await;
        let its = now_ms() - began;
        let asks = asked_of_git() - before;
        match panels {
            _ if !is_counted => {}
            Err(why) => {
                errors += 1;
                println!("request {request}: {why}");
            }
            Ok(panels) => {
                if !work.is_shown(&panels) {
                    wrong += 1;
                    println!("request {request}: {panels:?}");
                }
                took.push(its);
                git_asked += asks;
            }
        }
    }
    took.sort_by(f64::total_cmp);
    let at = |part: f64| took[((took.len() as f64 * part) as usize).min(took.len() - 1)];
    let (median, p95) = (at(0.5), at(0.95));
    let each = git_asked as f64 / took.len() as f64;
    println!(
        "median {median:.1} ms, p95 {p95:.1} ms, {errors} errors, {wrong} wrong, {each:.2} git each"
    );
    assert_eq!((errors, wrong), (0, 0));
}
