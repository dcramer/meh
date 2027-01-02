#[cfg(test)]
mod tests;

use crate::{
    git::{self, GitError, Result, run, run_within},
    git_proxy::{GitProxy, ProxyUse},
    repository::{Toward, on_github},
};
use meh_daemon_common::git_command::{probe, without_display, without_prompts, without_traces};
use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

pub const GIVES_UP: [&str; 4] = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=10"];
const PROBED_WITHIN: Duration = Duration::from_secs(30);
const REMEMBERED_FOR: Duration = Duration::from_secs(60 * 60);
const NO_ANSWER: &str =
    "git on this computer didn't answer. Its credential helper may be waiting for something.";
const NO_SIGN_IN: &str =
    "git on this computer has no sign-in for this repository. Sign in with git there.";
const NO_SIGN_IN_ANYWHERE: &str = "git on this computer has no sign-in for this repository. \
     Sign in with git there, or to GitHub in meh.";

type NeedsSignIn = HashMap<(PathBuf, String), Instant>;

static NEEDS_SIGN_IN: LazyLock<Mutex<NeedsSignIn>> = LazyLock::new(Mutex::default);

const REF_WAS_REFUSED: &str = "failed to push some refs";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushedWith {
    TheComputersGit { new_at: Vec<String> },
    SignIn,
}

fn needs_sign_in<T>(work: impl FnOnce(&mut NeedsSignIn) -> T) -> T {
    work(&mut NEEDS_SIGN_IN.lock().unwrap_or_else(PoisonError::into_inner))
}

fn is_ssh(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    ["ssh", "ssh.exe"].map(|ssh| name.eq_ignore_ascii_case(ssh)) != [false; 2]
}

fn in_batch_mode(ssh: &str) -> Option<String> {
    let ssh = ssh.trim_start();
    let quote = ssh.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let end = match quote {
        Some(quote) => ssh[1..].find(quote)? + 2,
        None => ssh.find(char::is_whitespace).unwrap_or(ssh.len()),
    };
    let (program, options) = ssh.split_at(end);
    let is_whole = options.is_empty() || options.starts_with(char::is_whitespace);
    let is_ssh = is_whole && is_ssh(program.trim_matches(['\'', '"']));
    is_ssh.then(|| format!("{program} -o BatchMode=yes{options}"))
}

fn ssh_command(command: Option<String>, program: Option<String>) -> Option<String> {
    let quoted = |program: String| {
        let is_plain = !program.contains('\'');
        is_plain.then(|| format!("'{program}'"))
    };
    match (command, program) {
        (Some(command), _) => in_batch_mode(&command),
        (None, Some(program)) => in_batch_mode(&quoted(program)?),
        (None, None) => in_batch_mode("ssh"),
    }
}

fn ssh_command_in(dir: &Path) -> Option<String> {
    let command = env::var("GIT_SSH_COMMAND").ok();
    let command = command.or_else(|| git::git(dir, ["config", "--get", "core.sshCommand"]).ok());
    let program = env::var_os("GIT_SSH").map(|its| its.to_string_lossy().into_owned());
    ssh_command(command, program)
}

fn quiet_git() -> Command {
    without_traces(without_prompts(git::command()))
}

fn computers_git(ssh: Option<&str>) -> Command {
    let mut git = quiet_git();
    if let Some(ssh) = ssh {
        git.env("GIT_SSH_COMMAND", ssh);
    }
    git
}

fn computer_gets_in(
    limit: Duration,
    dir: &Path,
    ssh: Option<&str>,
    args: &[&str],
) -> std::result::Result<(), String> {
    let args = [&GIVES_UP[..], args].concat();
    match probe(limit, without_display(computers_git(ssh)), dir, args) {
        Ok(_) => Ok(()),
        Err(GitError::Spawn(error)) if error.kind() == ErrorKind::TimedOut => {
            Err(NO_ANSWER.to_owned())
        }
        Err(error) => Err(said_by_git(error).to_string()),
    }
}

fn in_our_words(line: &str) -> &str {
    const ASKS_FOR_ONE: [&str; 3] = [
        "fatal: could not read Username",
        "fatal: could not read Password",
        "fatal: unable to get password from user",
    ];
    match line {
        _ if ASKS_FOR_ONE.iter().any(|asks| line.starts_with(asks)) => NO_SIGN_IN,
        _ if line.starts_with("fatal: credential helper ") => {
            "fatal: a credential helper told git to quit"
        }
        _ => line,
    }
}

fn or_in_meh(error: GitError, dir: &Path, toward: &Toward) -> GitError {
    match error {
        GitError::Git(said) if said.contains(NO_SIGN_IN) && on_github(dir, toward).is_some() => {
            GitError::Git(said.replace(NO_SIGN_IN, NO_SIGN_IN_ANYWHERE))
        }
        error => error,
    }
}

pub fn says_what_to_do(error: &GitError) -> bool {
    let ours = [NO_ANSWER, NO_SIGN_IN, NO_SIGN_IN_ANYWHERE];
    matches!(error, GitError::Git(said) if ours.contains(&&**said))
}

fn said_by_git(error: GitError) -> GitError {
    const LINES: usize = 10;
    const FROM_GIT: [&str; 4] = ["fatal: ", "error: ", "remote: ", "ERROR: "];
    const FROM_SSH: [&str; 9] = [
        "ssh: ",
        "Bad owner or permissions",
        "Connection closed by ",
        "Connection reset by ",
        "Host key verification failed",
        "Load key ",
        "Unable to negotiate with ",
        "kex_exchange_identification: ",
        "sign_and_send_pubkey: ",
    ];
    let GitError::Git(said) = error else {
        return error;
    };
    let is_known = |line: &&str| {
        let mut starts = FROM_GIT.iter().chain(&FROM_SSH);
        starts.any(|start| line.starts_with(start)) || line.contains(": Permission denied (")
    };
    let known = said.lines().filter(is_known).map(in_our_words);
    let mut known: Vec<&str> = known.take(LINES).collect();
    known.dedup();
    GitError::Git(match known.is_empty() {
        true => "git failed without saying why".to_owned(),
        false => known.join("\n"),
    })
}

fn in_a_new_clone<T>(remote: &str, to: &Path, look: impl FnOnce(&Path) -> T) -> Option<T> {
    if to.symlink_metadata().is_ok() {
        return None;
    }
    let init = ["init", "--quiet", "--"].map(OsStr::new);
    let init = [&init[..], &[to.as_os_str()]].concat();
    let made = run(quiet_git(), Path::new("/"), init);
    let settings = ["config", "remote.origin.url", remote];
    let made = made.and_then(|_| run(quiet_git(), to, settings));
    let looked = made.is_ok().then(|| look(to));
    let _ = fs::remove_dir_all(to);
    looked
}

fn without_its_address(error: GitError, git_proxy: &GitProxy) -> GitError {
    let GitError::Git(said) = error else {
        return error;
    };
    let address = git_proxy.address();
    let is_only_that =
        |line: &&str| line.starts_with("fatal: unable to access ") && line.contains(address);
    let others: Vec<&str> = said.lines().filter(|line| !is_only_that(line)).collect();
    let said = match others.is_empty() {
        true => said,
        false => others.join("\n"),
    };
    GitError::Git(said.replace(address, "https://github.com"))
}

fn neither(computer: &str, sign_in: &GitError) -> GitError {
    let sign_in = sign_in.to_string();
    let sign_in = sign_in.strip_prefix("remote: ").unwrap_or(&sign_in);
    GitError::Git(format!(
        "{computer}\nmeh's GitHub sign-in also failed to authenticate: {sign_in}"
    ))
}

pub struct Read<'a> {
    pub dir: &'a Path,
    pub remote: &'a str,
    pub clones_to: Option<&'a Path>,
    pub limit: Option<Duration>,
}

impl Read<'_> {
    pub fn run<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        git_proxy: Option<&GitProxy>,
    ) -> Result<Vec<u8>> {
        self.run_probing_within(PROBED_WITHIN, args, git_proxy)
    }

    fn with_its_settings<T>(&self, look: impl Fn(&Path) -> T) -> T {
        let cloned = self.clones_to;
        let cloned = cloned.and_then(|to| in_a_new_clone(self.remote, to, &look));
        cloned.unwrap_or_else(|| look(self.dir))
    }

    fn run_probing_within<S: AsRef<OsStr>>(
        &self,
        probed_within: Duration,
        args: &[S],
        git_proxy: Option<&GitProxy>,
    ) -> Result<Vec<u8>> {
        let with = |git: Command| {
            let read = match self.limit {
                Some(limit) => run_within(limit, git, self.dir, args),
                None => run(git, self.dir, args),
            };
            read.map_err(said_by_git)
        };
        let by_computer =
            |ssh: Option<String>| with(without_display(computers_git(ssh.as_deref())));
        let looks = ["ls-remote", "--quiet", "--", self.remote, "HEAD"];
        let probed = || {
            self.with_its_settings(|dir| {
                let ssh = ssh_command_in(dir);
                computer_gets_in(probed_within, dir, ssh.as_deref(), &looks).map(|()| ssh)
            })
        };
        let Some(git_proxy) = git_proxy else {
            let toward = match self.clones_to {
                Some(_) => Toward::Url(self.remote.to_owned()),
                None => Toward::Fetching,
            };
            let refused = |why| or_in_meh(GitError::Git(why), self.dir, &toward);
            return by_computer(probed().map_err(refused)?);
        };
        let by_sign_in = || {
            let read = with(git_proxy.leads(quiet_git()));
            read.map_err(|error| without_its_address(error, git_proxy))
        };
        if git_proxy.used == ProxyUse::Always {
            return by_sign_in();
        }
        let key = (self.dir.to_owned(), git_proxy.repository().to_owned());
        let is_recent = |at: &Instant| at.elapsed() < REMEMBERED_FOR;
        let is_remembered = self.clones_to.is_none();
        let mut refused = None;
        if is_remembered && needs_sign_in(|its| its.get(&key).is_some_and(is_recent)) {
            match by_sign_in() {
                Ok(said) => return Ok(said),
                Err(error) => refused = Some(error),
            }
        }
        let why = match probed() {
            Ok(ssh) => {
                needs_sign_in(|its| its.remove(&key));
                return by_computer(ssh);
            }
            Err(why) => why,
        };
        let read = refused.map_or_else(by_sign_in, Err);
        needs_sign_in(|its| match is_remembered && read.is_ok() {
            true => its.insert(key, Instant::now()),
            false => its.remove(&key),
        });
        read.map_err(|error| neither(&why, &error))
    }
}

fn may_push(
    limit: Duration,
    dir: &Path,
    ssh: Option<&str>,
    refs: &str,
) -> std::result::Result<(), String> {
    let without_sending = ["push", "--dry-run", "--quiet", "--no-verify", "--no-signed"];
    let only_that = [
        "--no-follow-tags",
        "--recurse-submodules=no",
        "origin",
        refs,
    ];
    let may = computer_gets_in(
        limit,
        dir,
        ssh,
        &[&without_sending[..], &only_that].concat(),
    );
    may.or_else(|why| match why.contains(REF_WAS_REFUSED) {
        true => Ok(()),
        false => Err(why),
    })
}

fn new_at(said: &str) -> Vec<String> {
    let mut to = "";
    let mut new_at = Vec::new();
    for line in said.lines() {
        if let Some(address) = line.strip_prefix("To ") {
            to = address;
        } else if ["*\t", " \t", "+\t"]
            .iter()
            .any(|new| line.starts_with(new))
        {
            new_at.push(to.to_owned());
        }
    }
    new_at
}

pub fn push(dir: &Path, refs: &str, git_proxy: Option<&GitProxy>) -> Result<PushedWith> {
    push_probing_within(PROBED_WITHIN, dir, refs, git_proxy)
}

fn push_probing_within(
    probed_within: Duration,
    dir: &Path,
    refs: &str,
    git_proxy: Option<&GitProxy>,
) -> Result<PushedWith> {
    let options = ["--porcelain", "--no-follow-tags", "--set-upstream"];
    let args = [&["push"], &options[..], &["origin", refs]].concat();
    let ssh = ssh_command_in(dir);
    let Err(why) = may_push(probed_within, dir, ssh.as_deref(), refs) else {
        let said = run(computers_git(ssh.as_deref()), dir, args)?;
        let new_at = new_at(&String::from_utf8_lossy(&said));
        return Ok(PushedWith::TheComputersGit { new_at });
    };
    let Some(git_proxy) = git_proxy else {
        return Err(or_in_meh(GitError::Git(why), dir, &Toward::Pushing));
    };
    let pushed = run(git_proxy.leads(quiet_git()), dir, args);
    match pushed.map_err(|error| without_its_address(error, git_proxy)) {
        Ok(_) => Ok(PushedWith::SignIn),
        Err(error) if error.to_string().contains(REF_WAS_REFUSED) => Err(error),
        Err(error) => Err(neither(&why, &error)),
    }
}
