use crate::{
    event::Checks,
    pr::{Check, CheckState, PrId, all_passed, cancelled_of, failed_of, state_of},
    remote::{is_plain, parts_of_a_link},
};
use serde::{Deserialize, Serialize};
use std::fmt;

const SHORT: usize = 7;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Watched"))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum WatchTarget {
    Commit { repository: String, commit: String },
    Run { repository: String, run: u64 },
    PullRequest { repository: String, number: u64 },
}

impl WatchTarget {
    pub fn commit(repository: &str, commit: &str) -> Option<Self> {
        let is_whole = matches!(commit.len(), 40 | 64);
        let is_one = is_whole && commit.bytes().all(|byte| byte.is_ascii_hexdigit());
        is_one.then_some(Self::Commit {
            repository: named(repository)?,
            commit: commit.to_ascii_lowercase(),
        })
    }

    pub fn of_url(url: &str) -> Option<Self> {
        match parts_of_a_link(url)?[..] {
            [owner, name, "commit", commit] => Self::commit(&format!("{owner}/{name}"), commit),
            [owner, name, "actions", "runs", run, ..] => Some(Self::Run {
                repository: named(&format!("{owner}/{name}"))?,
                run: run.parse().ok().filter(|run| *run > 0)?,
            }),
            _ => PrId::of_url(url).map(|pr| Self::PullRequest {
                repository: pr.repository().to_string(),
                number: pr.number(),
            }),
        }
    }

    pub fn repository(&self) -> &str {
        match self {
            Self::Commit { repository, .. }
            | Self::Run { repository, .. }
            | Self::PullRequest { repository, .. } => repository,
        }
    }

    pub fn url(&self) -> String {
        match self {
            Self::Commit { repository, commit } => {
                format!("https://github.com/{repository}/commit/{commit}")
            }
            Self::Run { repository, run } => {
                format!("https://github.com/{repository}/actions/runs/{run}")
            }
            Self::PullRequest { repository, number } => {
                format!("https://github.com/{repository}/pull/{number}")
            }
        }
    }
}

impl fmt::Display for WatchTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Commit { commit, .. } => f.write_str(&commit[..SHORT.min(commit.len())]),
            Self::Run { run, .. } => write!(f, "run {run}"),
            Self::PullRequest { number, .. } => write!(f, "#{number}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildStatus {
    pub of: WatchTarget,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<BuildOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Vec<String>>,
    #[serde(default)]
    pub attempt: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildOutcome {
    Passed,
    Failed,
    Cancelled,
    NotFound,
}

impl BuildStatus {
    pub fn state(&self) -> Checks {
        if self.approval.is_some() {
            return Checks::Pending;
        }
        match (self.ended, &self.of) {
            (Some(BuildOutcome::Failed), _) => Checks::Failing,
            (Some(BuildOutcome::Passed), _) => Checks::Passing,
            (Some(BuildOutcome::Cancelled | BuildOutcome::NotFound), _) => Checks::None,
            (None, WatchTarget::Run { .. }) => match state_of(&self.checks) {
                Checks::Failing => Checks::Failing,
                Checks::None | Checks::Pending | Checks::Passing => Checks::Pending,
            },
            (None, WatchTarget::Commit { .. } | WatchTarget::PullRequest { .. }) => {
                state_of(&self.checks)
            }
        }
    }

    pub fn is_over(&self, waited: bool) -> bool {
        match self.state() {
            Checks::Passing | Checks::Failing => true,
            Checks::Pending => false,
            Checks::None => waited || self.ended.is_some(),
        }
    }

    pub fn says(&self) -> String {
        let of = match (&self.of, &*self.name) {
            (WatchTarget::Run { .. }, name) if !name.is_empty() => name.to_owned(),
            (of, _) => of.to_string(),
        };
        match self.approval.as_deref() {
            Some([]) => return format!("{of} is waiting for approval."),
            Some(environments) => {
                return format!("{of} is waiting for approval: {}.", environments.join(", "));
            }
            None => {}
        }
        let [failed, cancelled] = [failed_of, cancelled_of].map(|named| named(&self.checks));
        match (self.state(), &self.of) {
            (Checks::Failing, _) if failed.is_empty() && !cancelled.is_empty() => {
                format!("{of} was canceled: {}.", cancelled.join(", "))
            }
            (Checks::Failing, _) if failed.is_empty() => format!("{of} failed."),
            (Checks::Failing, _) => format!("{of} failed: {}.", failed.join(", ")),
            (Checks::Passing, WatchTarget::Run { .. }) => format!("{of} passed."),
            (Checks::Passing, WatchTarget::Commit { .. } | WatchTarget::PullRequest { .. }) => {
                let ran = self.checks.iter();
                let passed = ran.filter(|check| check.state == CheckState::Passed);
                format!("{of}: {}", all_passed(passed.count()))
            }
            (Checks::Pending, _) => format!("{of} is still running."),
            (Checks::None, _) => match self.ended {
                Some(BuildOutcome::Cancelled) => format!("{of} was canceled."),
                Some(BuildOutcome::NotFound) => format!("GitHub can't find {of}."),
                _ => format!("{of} has no checks."),
            },
        }
    }

    pub fn says_where(&self) -> String {
        format!("{} {}", self.says(), self.of.url())
    }
}

fn named(repository: &str) -> Option<String> {
    let (owner, name) = repository.split_once('/')?;
    (is_plain(owner) && is_plain(name)).then(|| repository.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, state: CheckState) -> Check {
        Check {
            name: name.into(),
            state,
            url: None,
            took_ms: None,
            was_cancelled: false,
        }
    }

    #[test]
    fn a_build_says_how_it_went() {
        use CheckState::{Failed, Passed, Running, Skipped};
        let commit = WatchTarget::commit("acme/api", &"a".repeat(40)).unwrap();
        let run = WatchTarget::of_url("https://github.com/acme/api/actions/runs/7").unwrap();
        let says = |of: &WatchTarget, ended, checks: &[(&str, CheckState)]| {
            let checks = checks.iter().map(|(name, state)| check(name, *state));
            let name = match of {
                WatchTarget::Run { .. } => "Release",
                WatchTarget::Commit { .. } | WatchTarget::PullRequest { .. } => "",
            };
            let built = BuildStatus {
                of: of.clone(),
                name: name.into(),
                checks: checks.collect(),
                ended,
                approval: None,
                attempt: 0,
            };
            (built.state(), built.says())
        };
        let is = |state, said: &str| (state, said.to_owned());
        assert_eq!(
            says(&commit, None, &[("lint", Passed), ("docs", Skipped)]),
            is(Checks::Passing, "aaaaaaa: The check passed.")
        );
        assert_eq!(
            says(&commit, None, &[("lint", Running), ("build", Failed)]),
            is(Checks::Failing, "aaaaaaa failed: build.")
        );
        assert_eq!(
            says(&commit, None, &[]),
            is(Checks::None, "aaaaaaa has no checks.")
        );
        assert_eq!(
            says(&run, None, &[("test", Passed)]),
            is(Checks::Pending, "Release is still running."),
            "its next job hasn't begun"
        );
        assert_eq!(
            says(&run, None, &[]),
            is(Checks::Pending, "Release is still running."),
            "it waits in the queue"
        );
        assert_eq!(
            says(&run, Some(BuildOutcome::Cancelled), &[("test", Passed)]),
            is(Checks::None, "Release was canceled.")
        );
        assert_eq!(
            says(&run, Some(BuildOutcome::Passed), &[("test", Passed)]),
            is(Checks::Passing, "Release passed.")
        );
        assert_eq!(
            says(&run, Some(BuildOutcome::Failed), &[]),
            is(Checks::Failing, "Release failed.")
        );
    }

    #[test]
    fn a_run_that_waits_for_an_approval_isnt_over_and_says_for_what() {
        let its = |approval: serde_json::Value| -> BuildStatus {
            let of = serde_json::json!({"is": "run", "repository": "acme/api", "run": 7});
            let its = serde_json::json!({
                "of": of, "name": "Release v0.3.0", "ended": "failed", "approval": approval,
            });
            serde_json::from_value(its).unwrap()
        };
        for (approval, said) in [
            (
                serde_json::json!(["release", "site"]),
                "Release v0.3.0 is waiting for approval: release, site.",
            ),
            (
                serde_json::json!([]),
                "Release v0.3.0 is waiting for approval.",
            ),
        ] {
            let built = its(approval);
            assert_eq!((built.is_over(true), &*built.says()), (false, said));
        }
        assert!(its(serde_json::Value::Null).is_over(true));
    }

    #[test]
    fn a_link_says_which_commit_or_run_it_is() {
        let commit = "FF9B5478c0123456789abcdef0123456789abcde";
        let run = WatchTarget::Run {
            repository: "acme/api".into(),
            run: 50_964_112_450,
        };
        let is = |path: &str| WatchTarget::of_url(&format!("https://github.com/{path}"));
        let its = is(&format!("Acme/api/commit/{commit}")).unwrap();
        assert_eq!(its.to_string(), "ff9b547");
        assert_eq!(WatchTarget::of_url(&its.url()), Some(its));
        for rest in ["", "/", "/job/12", "/attempts/2", "?pr=1", "#summary"] {
            let link = format!("acme/api/actions/runs/50964112450{rest}");
            assert_eq!(is(&link), Some(run.clone()), "{link}");
        }
        let pr = is("Acme/api/pull/482/files").unwrap();
        assert_eq!(
            (pr.to_string(), pr.repository()),
            ("#482".into(), "acme/api")
        );
        assert_eq!(WatchTarget::of_url(&pr.url()), Some(pr));
        for other in [
            "acme/api/commit/ff9b547",
            "acme/api/pull/0",
            "acme/api/actions/runs/0",
            "acme/api/actions/runs/latest",
            "acme/a b/actions/runs/1",
            "acme",
        ] {
            assert_eq!(is(other), None, "{other}");
        }
        assert_eq!(
            WatchTarget::of_url("https://example.com/acme/api/actions/runs/1"),
            None
        );
    }
}
