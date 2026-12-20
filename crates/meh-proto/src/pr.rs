use crate::event::{Checks, PrState, PullRequest};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrId {
    owner: String,
    repository: String,
    number: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("that isn't a pull request, such as acme/api#482")]
pub struct NotAPr;

pub(crate) fn is_plain(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !matches!(name, "" | "." | "..") && name.chars().all(plain)
}

pub fn without_a_user(remote: &str) -> &str {
    const KNOWN: [&str; 6] = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];
    let (rest, ends_a_host): (_, &[char]) = match remote.split_once("://") {
        Some((scheme, rest)) if KNOWN.contains(&&*scheme.to_ascii_lowercase()) => {
            (rest, &['/', '?', '#', '\\'])
        }
        Some(_) => return remote,
        None => (remote, &['/', ':', '\\']),
    };
    match rest.split_once('@') {
        Some((user, host)) if !user.contains(ends_a_host) => host,
        _ => rest,
    }
}

pub fn github_repository(remote: &str) -> Option<String> {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let (host, path) = without_a_user(remote).split_once(['/', ':'])?;
    let (owner, name) = path.split_once('/')?;
    let is_there = host.eq_ignore_ascii_case("github.com") && is_plain(owner) && is_plain(name);
    is_there.then(|| format!("{owner}/{name}"))
}

impl PrId {
    pub fn new(repository: &str, number: u64) -> Result<Self, NotAPr> {
        let (owner, name) = repository.split_once('/').ok_or(NotAPr)?;
        if !is_plain(owner) || !is_plain(name) || number == 0 {
            return Err(NotAPr);
        }
        Ok(Self {
            owner: owner.to_ascii_lowercase(),
            repository: name.to_ascii_lowercase(),
            number,
        })
    }

    pub fn of_url(url: &str) -> Option<Self> {
        let path = url.strip_prefix("https://github.com/")?;
        let (repository, number) = path.split_once("/pull/")?;
        Self::new(repository, number.parse().ok()?).ok()
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn repository(&self) -> &str {
        &self.repository
    }

    pub fn number(&self) -> u64 {
        self.number
    }
}

impl fmt::Display for PrId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}#{}", self.owner, self.repository, self.number)
    }
}

impl FromStr for PrId {
    type Err = NotAPr;

    fn from_str(text: &str) -> Result<Self, NotAPr> {
        let (repository, number) = text.split_once('#').ok_or(NotAPr)?;
        Self::new(repository, number.parse().map_err(|_| NotAPr)?)
    }
}

impl Serialize for PrId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PrId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    #[default]
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Merge",
            Self::Squash => "Squash and merge",
            Self::Rebase => "Rebase and merge",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPr {
    pub repository: String,
    pub from: String,
    pub branch: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum PrChange {
    Ready,
    Approve,
    Comment { text: String },
    Merge,
}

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
    pub path: Option<String>,
    pub line: Option<u64>,
    pub resolved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mergeable {
    Yes,
    Conflicts,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(rename = "PrSize"))]
pub struct Size {
    pub files: u64,
    pub added: u64,
    pub removed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PrCard {
    pub number: u64,
    pub url: String,
    pub title: String,
    pub state: PrState,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrDetail {
    #[serde(default)]
    pub node: String,
    pub number: u64,
    pub url: String,
    pub title: String,
    pub branch: String,
    pub state: PrState,
    pub checks: Vec<Check>,
    pub reviews: Vec<Review>,
    pub comments: Vec<Comment>,
    pub mergeable: Mergeable,
    pub changes_requested: bool,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default)]
    pub yours: bool,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub merges_by: MergeMethod,
    #[serde(default)]
    pub from: String,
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

    pub fn card(&self) -> PrCard {
        PrCard {
            number: self.number,
            url: self.url.clone(),
            title: self.title.clone(),
            state: self.state,
            size: self.size,
            trouble: None,
        }
    }

    pub fn is_the_same_as(&self, other: &Self) -> bool {
        self.url == other.url || (!self.node.is_empty() && self.node == other.node)
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, PrState::Draft | PrState::Open)
    }

    pub fn failed_checks(&self) -> Vec<&str> {
        let failed = |check: &&Check| check.state == CheckState::Failed;
        let failed = self.checks.iter().filter(failed);
        failed.map(|check| check.name.as_str()).collect()
    }

    pub fn has_new_results_since(&self, old: &Self) -> bool {
        let (before, now) = (old.checks_state(), self.checks_state());
        let is_newer_commit = !old.head.is_empty() && old.head != self.head;
        let has_results = matches!(now, Checks::Passing | Checks::Failing);
        before != now || (has_results && is_newer_commit)
    }

    pub fn asks_for_changes_since(&self, old: &Self) -> bool {
        self.reviews.iter().any(|review| {
            review.verdict == Verdict::ChangesRequested && !old.reviews.contains(review)
        })
    }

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
        if self.has_new_results_since(old) {
            let passed = self
                .checks
                .iter()
                .filter(|check| check.state == CheckState::Passed)
                .count();
            match self.checks_state() {
                Checks::Failing => {
                    news.push(format!(
                        "Checks failed: {}.",
                        self.failed_checks().join(", ")
                    ));
                }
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
            node: String::new(),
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
            size: None,
            yours: false,
            head: String::new(),
            merges_by: MergeMethod::Merge,
            from: "acme/api".into(),
        }
    }

    #[test]
    fn a_pull_request_stays_the_same_when_its_repository_is_renamed() {
        let at = |node: &str, repository: &str| PrDetail {
            node: node.into(),
            url: format!("https://github.com/acme/{repository}/pull/482"),
            ..pr()
        };
        assert!(at("N1", "api").is_the_same_as(&at("N1", "backend")));
        assert!(at("", "api").is_the_same_as(&at("N1", "api")));
        assert!(!at("", "api").is_the_same_as(&at("", "backend")));
        assert!(!at("N1", "api").is_the_same_as(&at("N2", "backend")));
    }

    #[test]
    fn a_pull_request_has_one_name_however_its_written() {
        let id = PrId::of_url("https://github.com/Acme/API/pull/482").unwrap();
        assert_eq!(id.to_string(), "acme/api#482");
        assert_eq!("acme/api#482".parse::<PrId>().unwrap(), id);
        let elsewhere = "https://github.com.evil.example/acme/api/pull/482";
        assert_eq!(PrId::of_url(elsewhere), None);
        for no in [
            "",
            "api#1",
            "acme/api#0",
            "acme/a\"b#1",
            "acme/api/x#1",
            "acme/api#x",
        ] {
            assert!(no.parse::<PrId>().is_err(), "{no}");
        }
    }

    #[test]
    fn a_remote_on_github_names_its_repository() {
        for remote in [
            "https://github.com/acme/api.git",
            "git@github.com:acme/api.git",
            "ssh://git@github.com/acme/api",
            "ssh+git://git@github.com/acme/api",
            "git+ssh://git@github.com/acme/api",
            "https://dana:secret@github.com/acme/api/",
        ] {
            assert_eq!(
                github_repository(remote).as_deref(),
                Some("acme/api"),
                "{remote}"
            );
        }
        for other in [
            "git@gitlab.com:acme/api.git",
            "/srv/api.git",
            "https://github.com/acme",
            "https://github.com/../orders",
            "https://github.com/acme/..",
            "http://evil.example/x@github.com/acme/web",
            "https://evil.example?x@github.com/acme/web",
            "https://evil.example#@github.com/acme/web",
            "https://evil.example\\@github.com/acme/web",
            "https://x@evil.example@github.com/acme/web",
            "evil.example:x@github.com/acme/web",
            "evil.example/x@github.com/acme/web",
            "file://github.com/acme/web",
            "ext::https://github.com/acme/web",
        ] {
            assert_eq!(github_repository(other), None, "{other}");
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
    fn the_same_result_of_a_newer_commit_is_news() {
        let at = |head: &str, state| PrDetail {
            checks: vec![check("lint", state)],
            head: head.into(),
            ..pr()
        };
        let (failed, passed) = (CheckState::Failed, CheckState::Passed);
        let old = at("a", failed);
        assert_eq!(at("b", failed).news(Some(&old)), ["Checks failed: lint."]);
        assert_eq!(at("a", failed).news(Some(&old)), [""; 0]);
        let new = at("b", passed);
        assert_eq!(new.news(Some(&at("a", passed))), ["The check passed."]);
        assert_eq!(new.news(Some(&new)), [""; 0]);
        let before_heads_were_kept = at("", failed);
        assert_eq!(at("b", failed).news(Some(&before_heads_were_kept)), [""; 0]);
    }

    #[test]
    fn only_a_new_review_asks_for_changes() {
        let review = |id: &str, verdict| Review {
            id: id.into(),
            author: "maria".into(),
            verdict,
            body: String::new(),
        };
        let asked = PrDetail {
            reviews: vec![review("1", Verdict::ChangesRequested)],
            changes_requested: true,
            ..pr()
        };
        assert!(asked.asks_for_changes_since(&pr()));
        assert!(!asked.asks_for_changes_since(&asked));
        let mut again = asked.clone();
        again.reviews.push(review("2", Verdict::Commented));
        assert!(!again.asks_for_changes_since(&asked));
        again.reviews[0] = review("3", Verdict::ChangesRequested);
        assert!(again.asks_for_changes_since(&asked));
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
