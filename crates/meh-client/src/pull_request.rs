use meh_proto::event::{Checks, PrState, PullRequest};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Quiet,
    Open,
    Failed,
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Drawn {
    pub number: u64,
    pub url: String,
    pub icon: &'static str,
    pub tone: Tone,
    pub says: String,
}

impl From<&PullRequest> for Drawn {
    fn from(pr: &PullRequest) -> Self {
        Self {
            number: pr.number,
            url: pr.url.clone(),
            icon: icon(pr.state),
            tone: tone(pr),
            says: says(pr),
        }
    }
}

pub fn icon(state: PrState) -> &'static str {
    match state {
        PrState::Draft => "git-pull-request-draft",
        PrState::Open => "git-pull-request",
        PrState::Merged => "git-merge",
        PrState::Closed => "git-pull-request-closed",
    }
}

fn word(state: PrState) -> &'static str {
    match state {
        PrState::Draft => "Draft",
        PrState::Open => "Open",
        PrState::Merged => "Merged",
        PrState::Closed => "Closed",
    }
}

pub fn tone(pr: &PullRequest) -> Tone {
    let needs_a_fix = pr.checks == Checks::Failing || pr.changes_requested;
    match pr.state {
        PrState::Merged => Tone::Merged,
        PrState::Closed => Tone::Quiet,
        PrState::Draft | PrState::Open if needs_a_fix => Tone::Failed,
        PrState::Draft => Tone::Quiet,
        PrState::Open => Tone::Open,
    }
}

fn says(pr: &PullRequest) -> String {
    let is_over = matches!(pr.state, PrState::Merged | PrState::Closed);
    let checks = match pr.checks {
        _ if is_over => None,
        Checks::None => None,
        Checks::Pending => Some("checks are running"),
        Checks::Passing => Some("checks pass"),
        Checks::Failing => Some("checks fail"),
    };
    let asked = (pr.changes_requested && !is_over).then_some("changes requested");
    let state = word(pr.state).to_lowercase();
    let parts = [Some(state.as_str()), checks, asked];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    format!("Pull request #{}, {}", pr.number, parts.join(", "))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn every() -> Vec<PullRequest> {
        let states = [
            PrState::Draft,
            PrState::Open,
            PrState::Merged,
            PrState::Closed,
        ];
        let checks = [
            Checks::None,
            Checks::Pending,
            Checks::Passing,
            Checks::Failing,
        ];
        let mut every = vec![];
        for state in states {
            for checks in checks {
                for changes_requested in [false, true] {
                    every.push(PullRequest {
                        number: 482,
                        url: "https://example.com/482".into(),
                        state,
                        checks,
                        changes_requested,
                    });
                }
            }
        }
        every
    }

    #[test]
    fn red_is_only_for_one_thats_still_open_and_needs_a_fix() {
        for pr in every() {
            let is_open = matches!(pr.state, PrState::Draft | PrState::Open);
            let is_wrong = pr.checks == Checks::Failing || pr.changes_requested;
            assert_eq!(tone(&pr) == Tone::Failed, is_open && is_wrong, "{pr:?}");
        }
    }

    #[test]
    fn it_says_where_to_open_it() {
        for pr in every() {
            let drawn = serde_json::to_value(Drawn::from(&pr)).unwrap();
            assert_eq!(drawn["url"], "https://example.com/482");
        }
    }

    #[test]
    fn it_says_what_its_colour_does() {
        let said = |state, checks, changes_requested| {
            Drawn::from(&PullRequest {
                number: 482,
                url: String::new(),
                state,
                checks,
                changes_requested,
            })
            .says
        };
        assert_eq!(
            said(PrState::Open, Checks::Failing, true),
            "Pull request #482, open, checks fail, changes requested"
        );
        assert_eq!(
            said(PrState::Merged, Checks::Failing, true),
            "Pull request #482, merged"
        );
        assert_eq!(
            said(PrState::Draft, Checks::None, false),
            "Pull request #482, draft"
        );
    }
}
