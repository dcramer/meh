use crate::{git_command, git_proxy::GitProxy, search_path};
use std::{ffi::OsStr, path::Path, process::Command, time::Duration};

pub use git_command::{GitError, Result, fed, is_full_id, limited, run, run_within};

pub fn command() -> Command {
    git_command::for_any_repository(search_path::command("git"))
}

pub fn exact() -> Command {
    git_command::exact(command())
}

pub fn without_settings() -> Command {
    git_command::without_settings(command())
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
    git_proxy: Option<&GitProxy>,
) -> Result<Vec<u8>> {
    run(command_with_proxy(git_proxy), dir, args)
}

pub fn git_within<S: AsRef<OsStr>>(
    limit: Duration,
    dir: &Path,
    args: impl IntoIterator<Item = S>,
    git_proxy: Option<&GitProxy>,
) -> Result<Vec<u8>> {
    run_within(limit, command_with_proxy(git_proxy), dir, args)
}

fn command_with_proxy(git_proxy: Option<&GitProxy>) -> Command {
    let mut git = command();
    if let Some(git_proxy) = git_proxy {
        let (name, password) = git_proxy.credential();
        git.args(git_proxy.git_config()).env(name, password);
    }
    git
}

pub fn commit_at(dir: &Path, name: &str) -> Option<String> {
    git(dir, ["rev-parse", "--verify", "--quiet", name]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::fixture::Repo;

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
