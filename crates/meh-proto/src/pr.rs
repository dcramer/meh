//! A pull request in full, for the Changes panel. Threads carry only the short form
//! in [`crate::event::PullRequest`].

use crate::event::{Checks, PrState, PullRequest};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Running,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub author: String,
    pub verdict: Verdict,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub body: String,
    /// Where it was left, if it's on a line of code.
    pub path: Option<String>,
    pub line: Option<u64>,
    pub resolved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeable {
    Yes,
    Conflicts,
    /// Checks or reviews the repository requires are missing.
    Blocked,
    /// GitHub is still working it out.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrDetail {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub branch: String,
    pub state: PrState,
    pub checks: Vec<Check>,
    /// Each person's latest.
    pub reviews: Vec<Review>,
    pub comments: Vec<Comment>,
    pub mergeable: Mergeable,
    pub changes_requested: bool,
    /// Opened from this computer's GitHub account, which so can't approve it.
    #[serde(default)]
    pub yours: bool,
}

impl PrDetail {
    pub fn checks_state(&self) -> Checks {
        let any = |state| self.checks.iter().any(|check| check.state == state);
        if any(CheckState::Failed) {
            Checks::Failing
        } else if any(CheckState::Running) {
            Checks::Pending
        } else if any(CheckState::Passed) {
            Checks::Passing
        } else {
            Checks::None
        }
    }

    pub fn short(&self) -> PullRequest {
        PullRequest {
            number: self.number,
            url: self.url.clone(),
            state: self.state,
            checks: self.checks_state(),
            changes_requested: self.changes_requested,
        }
    }

    /// What's new since `old`, one sentence each (FN3).
    pub fn news(&self, old: Option<&Self>) -> Vec<String> {
        let number = self.number;
        let Some(old) = old else {
            let draft = if self.state == PrState::Draft {
                "draft "
            } else {
                ""
            };
            return vec![format!("Opened {draft}pull request #{number}.")];
        };
        let mut news = vec![];
        match (old.state, self.state) {
            (before, now) if before == now => {}
            (PrState::Draft, PrState::Open) => {
                news.push(format!("#{number} is ready for review."));
            }
            (PrState::Open, PrState::Draft) => news.push(format!("#{number} is a draft again.")),
            (_, PrState::Merged) => news.push(format!("#{number} was merged.")),
            (_, PrState::Closed) => news.push(format!("#{number} was closed without merging.")),
            _ => news.push(format!("#{number} was reopened.")),
        }
        for review in self
            .reviews
            .iter()
            .filter(|review| !old.reviews.contains(review))
        {
            let author = &review.author;
            news.push(match review.verdict {
                Verdict::Approved => format!("{author} approved #{number}."),
                Verdict::ChangesRequested => format!("{author} asked for changes on #{number}."),
                // An empty one only wraps comments, which are listed below.
                Verdict::Commented if review.body.is_empty() => continue,
                Verdict::Commented => format!("{author} commented on #{number}."),
            });
        }
        let known = |comment: &&Comment| !old.comments.iter().any(|c| c.id == comment.id);
        for comment in self.comments.iter().filter(known) {
            let on = comment.path.as_deref().map_or_else(
                || format!("#{number}"),
                |path| path.rsplit('/').next().unwrap_or(path).to_owned(),
            );
            news.push(format!("{} left a comment on {on}.", comment.author));
        }
        // Said once, when they're all in, rather than check by check.
        let (before, now) = (old.checks_state(), self.checks_state());
        if before != now {
            let failed: Vec<_> = self
                .checks
                .iter()
                .filter(|check| check.state == CheckState::Failed)
                .map(|check| check.name.as_str())
                .collect();
            let passed = self
                .checks
                .iter()
                .filter(|check| check.state == CheckState::Passed)
                .count();
            match now {
                Checks::Failing => news.push(format!("Checks failed: {}.", failed.join(", "))),
                Checks::Passing if passed == 1 => news.push("The check passed.".to_owned()),
                Checks::Passing if passed == 2 => news.push("Both checks passed.".to_owned()),
                Checks::Passing => news.push(format!("All {passed} checks passed.")),
                Checks::Pending | Checks::None => {}
            }
        }
        if self.mergeable == Mergeable::Conflicts && old.mergeable != Mergeable::Conflicts {
            news.push(format!("#{number} has conflicts with its base branch."));
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr() -> PrDetail {
        PrDetail {
            number: 482,
            url: "https://github.com/acme/api/pull/482".into(),
            title: "Fix it".into(),
            branch: "meh/fix-it".into(),
            state: PrState::Open,
            checks: vec![],
            reviews: vec![],
            comments: vec![],
            mergeable: Mergeable::Unknown,
            changes_requested: false,
            yours: false,
        }
    }

    fn check(name: &str, state: CheckState) -> Check {
        Check {
            name: name.into(),
            state,
            url: None,
        }
    }

    #[test]
    fn only_what_changed_is_news() {
        let old = PrDetail {
            checks: vec![
                check("build", CheckState::Running),
                check("test", CheckState::Running),
            ],
            ..pr()
        };
        assert_eq!(old.news(Some(&old)), Vec::<String>::new());
        let mut new = old.clone();
        new.checks[0].state = CheckState::Passed;
        assert_eq!(
            new.news(Some(&old)),
            Vec::<String>::new(),
            "wait for the rest"
        );
        new.checks[1].state = CheckState::Passed;
        new.reviews.push(Review {
            id: "1".into(),
            author: "maria".into(),
            verdict: Verdict::Approved,
            body: String::new(),
        });
        new.comments.push(Comment {
            id: "2".into(),
            author: "jo".into(),
            body: "Bound it?".into(),
            path: Some("src/auth/refresh.rs".into()),
            line: Some(52),
            resolved: false,
        });
        let expected = [
            "maria approved #482.",
            "jo left a comment on refresh.rs.",
            "Both checks passed.",
        ];
        assert_eq!(new.news(Some(&old)), expected);
    }

    #[test]
    fn a_failure_names_the_check_and_marks_the_thread() {
        let mut new = pr();
        new.checks = vec![
            check("build", CheckState::Failed),
            check("test", CheckState::Running),
        ];
        assert_eq!(new.news(Some(&pr())), ["Checks failed: build."]);
        assert_eq!(new.short().checks, Checks::Failing);
        new.checks = vec![check("lint", CheckState::Skipped)];
        assert_eq!(new.short().checks, Checks::None);
    }

    #[test]
    fn merging_is_news_and_so_is_opening() {
        let draft = PrDetail {
            state: PrState::Draft,
            ..pr()
        };
        assert_eq!(draft.news(None), ["Opened draft pull request #482."]);
        let merged = PrDetail {
            state: PrState::Merged,
            ..pr()
        };
        assert_eq!(merged.news(Some(&pr())), ["#482 was merged."]);
    }
}
