use crate::event::{PrState, PrStatus, PullRequest};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Quiet,
    Open,
    Failed,
    Queued,
    Merged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "typescript",
    derive(ts_rs::TS),
    ts(rename = "PullRequestDrawn")
)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(rename = "PullRequest")
)]
pub struct PrDisplay {
    pub number: u64,
    pub title: String,
    pub is_open: bool,
    pub url: String,
    pub icon: &'static str,
    pub tone: Tone,
    pub status: String,
    pub says: String,
}

impl PrDisplay {
    pub fn is_called(&self, words: &str) -> bool {
        let name = format!("#{} {}", self.number, self.title).to_lowercase();
        let words = words.to_lowercase();
        words.split_whitespace().all(|word| name.contains(word))
    }
}

impl From<&PullRequest> for PrDisplay {
    fn from(pr: &PullRequest) -> Self {
        Self {
            number: pr.number,
            title: match pr.title.as_str() {
                "" => format!("Pull request #{}", pr.number),
                title => title.to_owned(),
            },
            is_open: pr.is_open(),
            url: pr.url.clone(),
            icon: icon_of(pr),
            tone: tone(pr.status),
            status: status(pr),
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

fn status(pr: &PullRequest) -> String {
    let is_draft_too = pr.state == PrState::Draft && pr.status != PrStatus::Draft;
    match is_draft_too {
        true => format!("Draft, {}", in_a_sentence(pr.status.words())),
        false => pr.status.words().to_owned(),
    }
}

fn says(pr: &PullRequest) -> String {
    let status = in_a_sentence(&status(pr));
    format!("Pull request #{}, {status}", pr.number)
}

fn in_a_sentence(words: &str) -> String {
    let (first, rest) = words.split_at(1);
    first.to_lowercase() + rest
}

#[cfg(any(test, feature = "typescript"))]
pub mod samples {
    use super::*;
    use crate::event::Checks;

    pub fn every() -> Vec<PullRequest> {
        let is = |status| PullRequest {
            node: String::new(),
            title: String::new(),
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
}

#[cfg(test)]
mod tests {
    use super::{samples::every, *};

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
        let drawn: Vec<_> = drafts.map(|pr| PrDisplay::from(&pr)).collect();
        let icons: Vec<_> = drawn.iter().map(|it| it.icon).collect();
        let draft = "git-pull-request-draft";
        assert_eq!(icons, [draft, draft, "git-merge-conflict"]);
        assert_eq!(drawn[0].says, "Pull request #482, draft");
        assert_eq!(drawn[1].says, "Pull request #482, draft, checks failed");
    }

    #[test]
    fn it_says_where_to_open_it() {
        for pr in every() {
            let drawn = serde_json::to_value(PrDisplay::from(&pr)).unwrap();
            assert_eq!(drawn["url"], "https://example.com/482");
        }
    }
}
