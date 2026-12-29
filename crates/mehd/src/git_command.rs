use crate::{temp_dir::TempDir, timed_command::output_within};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::Duration,
};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("couldn't run git: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("{0}")]
    Git(String),
    #[error("{} can't be reached", .0.display())]
    Unreachable(PathBuf),
}

pub type Result<T> = std::result::Result<T, GitError>;

const LARGEST_IN_MEMORY: &str = "512m";
const NOTHING: &str = "/dev/null";
const NOT_A_FILE: &str = "/dev/null/none";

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
    for_any_repository(Command::new("git"))
}

pub fn for_any_repository(mut git: Command) -> Command {
    for name in SAYS_ANOTHER_REPOSITORY {
        git.env_remove(name);
    }
    git.stdin(Stdio::null());
    git
}

pub fn exact(mut git: Command) -> Command {
    git.env("GIT_GRAFT_FILE", NOT_A_FILE)
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    git
}

pub fn without_settings(git: Command) -> Command {
    let mut git = exact(git);
    for name in [
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DEFAULT_HASH",
        "GIT_DEFAULT_REF_FORMAT",
        "GIT_TEMPLATE_DIR",
    ] {
        git.env_remove(name);
    }
    for name in [
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "HOME",
        "XDG_CONFIG_HOME",
    ] {
        git.env(name, NOTHING);
    }
    git.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1");
    git
}

fn passed_to_windows(before: &str) -> String {
    let before = before.split(':').filter(|name| !name.is_empty());
    let ours = [
        "GCM_INTERACTIVE",
        "GH_PROMPT_DISABLED",
        "SSH_ASKPASS_REQUIRE",
    ];
    before.chain(ours).collect::<Vec<_>>().join(":")
}

pub fn without_traces(mut git: Command) -> Command {
    for name in [
        "GIT_TRACE",
        "GIT_TRACE2",
        "GIT_TRACE2_EVENT",
        "GIT_TRACE2_PERF",
        "GIT_TRACE_CURL",
        "GIT_TRACE_PACKET",
        "GIT_TRACE_SETUP",
    ] {
        git.env(name, "0");
    }
    git.env_remove("GIT_CURL_VERBOSE");
    git
}

pub fn without_prompts(mut git: Command) -> Command {
    if std::env::var_os("WSL_DISTRO_NAME").is_some() {
        let passed_on = std::env::var("WSLENV").unwrap_or_default();
        git.env("WSLENV", passed_to_windows(&passed_on));
    }
    git.args(["-c", "credential.interactive=false"])
        .env_remove("SSH_ASKPASS")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_ASKPASS", "")
        .env("GCM_INTERACTIVE", "never")
        .env("GH_PROMPT_DISABLED", "1");
    git
}

pub fn without_display(mut git: Command) -> Command {
    for name in ["DISPLAY", "WAYLAND_DISPLAY"] {
        git.env_remove(name);
    }
    git
}

pub fn limited(mut git: Command) -> Command {
    git.env("GIT_ALLOC_LIMIT", LARGEST_IN_MEMORY);
    git
}

pub fn is_full_id(commit: &str) -> bool {
    let is_hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    commit.len() == 40 && commit.bytes().all(is_hex)
}

pub fn fed<S: AsRef<OsStr>>(
    limit: Duration,
    mut git: Command,
    dir: &Path,
    input: &[u8],
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    let temp_dir = TempDir::new()?;
    let file = temp_dir.join("input");
    fs::write(&file, input)?;
    git.stdin(File::open(file)?);
    run_within(limit, git, dir, args)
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

pub fn probe<S: AsRef<OsStr>>(
    limit: Duration,
    git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    run_and_judge(Some(limit), git, dir, args, |_, _| true)
}

fn run_for<S: AsRef<OsStr>>(
    limit: Option<Duration>,
    git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
) -> Result<Vec<u8>> {
    run_and_judge(limit, git, dir, args, is_an_answer)
}

fn run_and_judge<S: AsRef<OsStr>>(
    limit: Option<Duration>,
    mut git: Command,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
    is_an_answer: fn(&str, Option<i32>) -> bool,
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
    let out = output(&mut git, limit).inspect_err(|_| meh_telemetry::exited(&span, None))?;
    let code = out.status.code();
    if is_an_answer(&verb, code) {
        meh_telemetry::answered(&span, code);
    } else {
        meh_telemetry::exited(&span, code);
    }
    if !out.status.success() {
        let mut said = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        for rejected in String::from_utf8_lossy(&out.stdout).lines() {
            if verb == "push" && rejected.starts_with("!\t") {
                said = format!("{rejected}\n{said}");
            }
        }
        return Err(GitError::Git(without_secrets_in_urls(&said)));
    }
    Ok(out.stdout)
}

fn without_secrets_in_urls(said: &str) -> String {
    let mut kept = String::with_capacity(said.len());
    let mut rest = said;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        kept.push_str(before);
        let ends = |c: char| c.is_whitespace() || matches!(c, '/' | '\'' | '"');
        let host = &after[..after.find(ends).unwrap_or(after.len())];
        let after = &after[host.rfind('@').map_or(0, |at| at + 1)..];
        let ends = |c: char| c.is_whitespace() || matches!(c, '\'' | '"');
        let (url, others) = after.split_at(after.find(ends).unwrap_or(after.len()));
        kept.push_str(url.split('?').next().unwrap_or_default());
        rest = others;
    }
    kept + rest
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

fn output(git: &mut Command, limit: Option<Duration>) -> io::Result<Output> {
    let Some(limit) = limit else {
        return git.output();
    };
    output_within(limit, git).unwrap_or_else(|| {
        let why = format!("it didn't finish in {} seconds", limit.as_secs());
        Err(io::Error::new(io::ErrorKind::TimedOut, why))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn what_git_said_never_has_a_name_or_a_key_from_an_address() {
        for (said, kept) in [
            (
                "fatal: could not read Password for 'https://ghp_secret@github.com': no",
                "fatal: could not read Password for 'https://github.com': no",
            ),
            (
                "'https://dana:its-secret@github.com/acme/api.git/' and ssh://git@host/a@b",
                "'https://github.com/acme/api.git/' and ssh://host/a@b",
            ),
            ("git@github.com: refused", "git@github.com: refused"),
            (
                "'https://github.com/acme/api.git/?key=its-secret' and \"http://a?b\" no?",
                "'https://github.com/acme/api.git/' and \"http://a\" no?",
            ),
            ("https://", "https://"),
        ] {
            assert_eq!(without_secrets_in_urls(said), kept);
        }
    }

    #[test]
    fn windows_programs_are_told_to_ask_nothing_too() {
        let ours = "GCM_INTERACTIVE:GH_PROMPT_DISABLED:SSH_ASKPASS_REQUIRE";
        assert_eq!(passed_to_windows(""), ours);
        assert_eq!(passed_to_windows("A/p:B"), format!("A/p:B:{ours}"));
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
}
