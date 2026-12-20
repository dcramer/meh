use meh_proto::event::{PrState, PrStatus, PullRequest};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Quiet,
    Open,
    Failed,
    Queued,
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
            icon: icon_of(pr),
            tone: tone(pr.status),
            says: says(pr),
        }
    }
}

pub fn icon(status: PrStatus) -> &'static str {
    match status {
        PrStatus::Draft => "git-pull-request-draft",
        PrStatus::Conflicts => "git-merge-conflict",
        PrStatus::MergesItself | PrStatus::Queued => "git-pull-request-arrow",
        PrStatus::Merged => "git-merge",
        PrStatus::Closed => "git-pull-request-closed",
        PrStatus::ChecksFail
        | PrStatus::ChangesRequested
        | PrStatus::Dropped
        | PrStatus::ChecksRun
        | PrStatus::InReview
        | PrStatus::Blocked
        | PrStatus::Open
        | PrStatus::Ready
        | PrStatus::Behind => "git-pull-request",
    }
}

fn icon_of(pr: &PullRequest) -> &'static str {
    match (pr.state, pr.status) {
        (PrState::Draft, status) if status != PrStatus::Conflicts => icon(PrStatus::Draft),
        (_, status) => icon(status),
    }
}

pub fn tone(status: PrStatus) -> Tone {
    match status {
        PrStatus::Conflicts
        | PrStatus::ChecksFail
        | PrStatus::ChangesRequested
        | PrStatus::Dropped => Tone::Failed,
        PrStatus::Draft
        | PrStatus::ChecksRun
        | PrStatus::InReview
        | PrStatus::Blocked
        | PrStatus::Open
        | PrStatus::Closed => Tone::Quiet,
        PrStatus::MergesItself | PrStatus::Ready | PrStatus::Behind => Tone::Open,
        PrStatus::Queued => Tone::Queued,
        PrStatus::Merged => Tone::Merged,
    }
}

fn says(pr: &PullRequest) -> String {
    let is_draft_too = pr.state == PrState::Draft && pr.status != PrStatus::Draft;
    let draft = if is_draft_too { "draft, " } else { "" };
    let status = pr.status.words();
    let (first, rest) = status.split_at(1);
    let first = first.to_lowercase();
    format!("Pull request #{}, {draft}{first}{rest}", pr.number)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_proto::event::Checks;

    pub(crate) fn every() -> Vec<PullRequest> {
        let is = |status| PullRequest {
            number: 482,
            url: "https://example.com/482".into(),
            state: match status {
                PrStatus::Draft => PrState::Draft,
                PrStatus::Merged => PrState::Merged,
                PrStatus::Closed => PrState::Closed,
                _ => PrState::Open,
            },
            checks: Checks::None,
            changes_requested: false,
            status,
        };
        let failing = PullRequest {
            state: PrState::Draft,
            ..is(PrStatus::ChecksFail)
        };
        let conflicting = PullRequest {
            state: PrState::Draft,
            ..is(PrStatus::Conflicts)
        };
        let all = PrStatus::ALL.map(is).into_iter();
        all.chain([failing, conflicting]).collect()
    }

    #[test]
    fn red_is_what_needs_a_fix_and_yellow_only_the_queue() {
        for status in PrStatus::ALL {
            let (tone, needs_a_fix) = (tone(status), status.needs_a_fix());
            assert_eq!(tone == Tone::Failed, needs_a_fix, "{status:?}");
            let is_queued = status == PrStatus::Queued;
            assert_eq!(tone == Tone::Queued, is_queued, "{status:?}");
        }
    }

    #[test]
    fn a_draft_looks_like_one_unless_it_has_conflicts() {
        let drafts = every().into_iter().filter(|pr| pr.state == PrState::Draft);
        let drawn: Vec<_> = drafts.map(|pr| Drawn::from(&pr)).collect();
        let icons: Vec<_> = drawn.iter().map(|it| it.icon).collect();
        let draft = "git-pull-request-draft";
        assert_eq!(icons, [draft, draft, "git-merge-conflict"]);
        assert_eq!(drawn[0].says, "Pull request #482, draft");
        assert_eq!(drawn[1].says, "Pull request #482, draft, checks failed");
    }

    #[test]
    fn it_says_where_to_open_it() {
        for pr in every() {
            let drawn = serde_json::to_value(Drawn::from(&pr)).unwrap();
            assert_eq!(drawn["url"], "https://example.com/482");
        }
    }
}
