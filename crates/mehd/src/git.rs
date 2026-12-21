use crate::{passage::Passage, search_path};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    ffi::OsStr,
    io,
    os::unix::process::CommandExt as _,
    path::Path,
    process::{Command, Output, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("couldn't run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("{0}")]
    Git(String),
}

pub type Result<T> = std::result::Result<T, GitError>;

const TIDIES_UP_WITHIN: Duration = Duration::from_secs(5);
const SAYS_ANOTHER_REPOSITORY: [&str; 8] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

pub fn command() -> Command {
    let mut git = search_path::command("git");
    for name in SAYS_ANOTHER_REPOSITORY {
        git.env_remove(name);
    }
    git.stdin(Stdio::null());
    git
}

pub fn git<S: AsRef<OsStr>>(dir: &Path, args: impl IntoIterator<Item = S>) -> Result<String> {
    Ok(String::from_utf8_lossy(&git_bytes(dir, args)?)
        .trim_end()
        .to_owned())
}

pub fn git_bytes<S: AsRef<OsStr>>(
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    git_with(dir, args, None)
}

pub fn git_with<S: AsRef<OsStr>>(
    dir: &Path,
    args: impl IntoIterator<Item = S>,
    passage: Option<&Passage>,
) -> Result<Vec<u8>> {
    run(through(passage), dir, args)
}

pub fn git_within<S: AsRef<OsStr>>(
    limit: Duration,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
    passage: Option<&Passage>,
) -> Result<Vec<u8>> {
    run_within(limit, through(passage), dir, args)
}

fn through(passage: Option<&Passage>) -> Command {
    let mut git = command();
    if let Some(passage) = passage {
        let (name, key) = passage.key();
        git.args(passage.settings()).env(name, key);
    }
    git
}

pub fn run<S: AsRef<OsStr>>(
    git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    run_for(None, git, dir, args)
}

pub fn run_within<S: AsRef<OsStr>>(
    limit: Duration,
    git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    run_for(Some(limit), git, dir, args)
}

fn run_for<S: AsRef<OsStr>>(
    limit: Option<Duration>,
    mut git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    let args: Vec<S> = args.into_iter().collect();
    let verb = verb(&args);
    let span = meh_telemetry::process("git", &verb);
    git.arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_SEQUENCE_EDITOR", "true")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C");
    let out = output(&mut git, limit)?;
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
        Some(1) => [
            "cat-file",
            "config",
            "diff",
            "grep",
            "ls-files",
            "merge-base",
            "rev-parse",
        ]
        .contains(&verb),
        Some(2) => verb == "remote",
        _ => false,
    }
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

pub fn commit_at(dir: &Path, name: &str) -> Option<String> {
    git(dir, ["rev-parse", "--verify", "--quiet", name]).ok()
}

fn output(git: &mut Command, limit: Option<Duration>) -> io::Result<Output> {
    let Some(limit) = limit else {
        return git.output();
    };
    let git = git.stdout(Stdio::piped()).stderr(Stdio::piped());
    let running = git.process_group(0).spawn()?;
    let group = Pid::from_child(&running);
    let (ended, ends) = mpsc::channel::<()>();
    thread::scope(|scope| {
        scope.spawn(move || {
            for (within, signal) in [(limit, Signal::TERM), (TIDIES_UP_WITHIN, Signal::KILL)] {
                if ends.recv_timeout(within) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
                let _ = kill_process_group(group, signal);
            }
        });
        let output = running.wait_with_output();
        drop(ended);
        output
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::Repo;

    #[test]
    fn git_can_say_no_without_having_failed() {
        for (verb, code, is_answer) in [
            ("merge-base", Some(1), true),
            ("merge-base", Some(128), false),
            ("remote", Some(2), true),
            ("remote", Some(1), false),
            ("cat-file", Some(1), true),
            ("push", Some(1), false),
            ("diff", None, false),
        ] {
            assert_eq!(is_an_answer(verb, code), is_answer, "{verb} {code:?}");
        }
    }

    #[test]
    fn git_that_hangs_is_stopped_with_what_it_started() {
        let folder = meh_testing::Folder::new();
        let hangs = ["-c", "alias.hangs=!sleep 600; :", "hangs"];
        let limit = Duration::from_millis(50);
        assert!(git_within(limit, &folder, hangs, None).is_err());
        let ends = ["-c", "alias.ends=!echo done; :", "ends"];
        let said = git_within(Duration::from_secs(60), &folder, ends, None);
        assert_eq!(said.unwrap(), b"done\n");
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
}
