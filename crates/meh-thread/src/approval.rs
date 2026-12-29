use meh_proto::ci_watch::{BuildStatus, WatchTarget};
use serde::{Deserialize, Serialize};

const MOST_REMEMBERED: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Approval {
    pub of: WatchTarget,
    pub attempt: u64,
    pub environments: Vec<String>,
}

pub(crate) fn needs_another(told: &[Approval], is: &BuildStatus) -> bool {
    let mut told = told.iter();
    let before = told.find(|told| told.of == is.of && told.attempt == is.attempt);
    is.approval.as_ref().is_some_and(|now| {
        before.is_none_or(|before| now.iter().any(|one| !before.environments.contains(one)))
    })
}

pub(crate) fn now_told(told: &[Approval], is: &BuildStatus) -> Option<Vec<Approval>> {
    let says_no_more = is.approval.as_ref().is_some_and(Vec::is_empty);
    if says_no_more && !needs_another(told, is) {
        return None;
    }
    let mut now = told.to_vec();
    now.retain(|told| told.of != is.of);
    now.extend(is.approval.clone().map(|environments| Approval {
        of: is.of.clone(),
        attempt: is.attempt,
        environments,
    }));
    now.drain(..now.len().saturating_sub(MOST_REMEMBERED));
    let has_changed = now.len() != told.len() || now.iter().any(|one| !told.contains(one));
    has_changed.then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(run: u64, approval: Option<&[&str]>) -> BuildStatus {
        let environments = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect();
        BuildStatus {
            of: WatchTarget::Run {
                repository: "acme/api".into(),
                run,
            },
            name: "Release".into(),
            checks: vec![],
            ended: None,
            approval: approval.map(environments),
            attempt: 1,
        }
    }

    #[test]
    fn each_approval_is_told_once_until_the_run_has_gone_on() {
        let mut told = vec![];
        let again = BuildStatus {
            attempt: 2,
            ..run(3, Some(&[]))
        };
        for (case, is, tells) in [
            ("it runs", run(1, None), false),
            ("it stops", run(1, Some(&["release", "site"])), true),
            ("it still waits", run(1, Some(&["release", "site"])), false),
            ("it says no more for which", run(1, Some(&[])), false),
            (
                "it says so again",
                run(1, Some(&["release", "site"])),
                false,
            ),
            ("one was approved", run(1, Some(&["site"])), false),
            ("another came", run(1, Some(&["site", "store"])), true),
            ("another run stops", run(2, Some(&["store"])), true),
            ("the first still waits", run(1, Some(&["site"])), false),
            ("it went on", run(1, None), false),
            ("it stops for the same again", run(1, Some(&["site"])), true),
            ("it says no environment", run(3, Some(&[])), true),
            ("it still says none", run(3, Some(&[])), false),
            ("it was run again", again, true),
        ] {
            assert_eq!(needs_another(&told, &is), tells, "{case}");
            told = now_told(&told, &is).unwrap_or(told);
        }
        for at in 4..60 {
            told = now_told(&told, &run(at, Some(&["release"]))).unwrap();
        }
        assert_eq!(told.len(), MOST_REMEMBERED);
        assert!(!needs_another(&told, &run(59, Some(&["release"]))));
    }
}
