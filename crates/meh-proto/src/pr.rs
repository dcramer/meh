use crate::{
    event::{Checks, PrState, PrStatus, PullRequest},
    remote::{Repository, are_at_one_site, is_on_github, parts_of_a_link, site_of},
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, fmt, str::FromStr};

pub mod display;

pub const PULL_REQUEST_PANEL: &str = "pull_request";
pub const ONLY_ITS_OWN: &str =
    "Fix only the failures this pull request caused, and never skip a check.";
pub const RESOLVE: &str = "Bring the branch up to date with its base branch, keep what both sides \
meant, see that it still works, and push.";
pub const FIND_OUT_WHY: &str = "Find out why, and fix it if this pull request caused it.";
pub const READ_THE_REVIEWS: &str = "Read the reviews and comments with meh's pr_status tool, make \
the changes, then push.";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrId {
    repository: Repository,
    number: u64,
}

#[derive(Debug, thiserror::Error)]
#[error("that isn't a pull request, such as acme/api#482")]
pub struct NotAPr;

impl PrId {
    pub fn new(repository: &str, number: u64) -> Result<Self, NotAPr> {
        let repository = repository.parse().map_err(|_| NotAPr)?;
        if number == 0 {
            return Err(NotAPr);
        }
        Ok(Self { repository, number })
    }

    pub fn of_url(url: &str) -> Option<Self> {
        match parts_of_a_link(url)?[..] {
            [owner, name, "pull", number, ..] => {
                Self::new(&format!("{owner}/{name}"), number.parse().ok()?).ok()
            }
            _ => None,
        }
    }

    pub fn repository(&self) -> &Repository {
        &self.repository
    }

    pub fn number(&self) -> u64 {
        self.number
    }
}

impl fmt::Display for PrId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.repository, self.number)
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
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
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
    Approve {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<String>,
    },
    #[serde(alias = "reply")]
    Comment {
        text: String,
    },
    Merge {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<String>,
    },
    MergeWhenReady {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<String>,
    },
    DontMerge,
    UpdateBranch,
}

impl PrChange {
    pub fn seen(&self) -> Option<&str> {
        match self {
            Self::Approve { seen } | Self::Merge { seen } | Self::MergeWhenReady { seen } => {
                seen.as_deref()
            }
            Self::Ready | Self::Comment { .. } | Self::DontMerge | Self::UpdateBranch => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Running,
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    #[serde(default)]
    pub took_ms: Option<u64>,
    #[serde(default)]
    pub was_cancelled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Review {
    pub id: String,
    pub author: String,
    pub verdict: Verdict,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    pub resolved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Mergeable {
    Yes,
    Conflicts,
    Blocked,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Merging {
    pub into: String,
    pub is_behind: bool,
    pub needs_review: bool,
    pub has_queue: bool,
    pub can_wait: bool,
    pub set_by: Option<String>,
    pub queued: Option<Queued>,
    pub dropped: Option<Dropped>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Queued {
    pub position: u64,
    pub by: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Dropped {
    ChecksFailed,
    ChecksTookTooLong,
    Conflicts,
    #[serde(other)]
    Unknown,
}

impl Dropped {
    pub fn why(self) -> Option<&'static str> {
        match self {
            Self::ChecksFailed => Some("its checks failed there"),
            Self::ChecksTookTooLong => Some("its checks took too long there"),
            Self::Conflicts => Some("it conflicts with what's ahead of it"),
            Self::Unknown => None,
        }
    }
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
    pub status: Option<PrStatus>,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

impl PrCard {
    pub fn is_now(&self, said: &PullRequest) -> PullRequest {
        PullRequest {
            title: self.title.clone(),
            state: self.state,
            status: self.status.unwrap_or(said.status),
            ..said.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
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
    #[serde(default)]
    pub merging: Merging,
}

pub(crate) fn all_passed(checks: usize) -> String {
    match checks {
        1 => "The check passed.".to_owned(),
        2 => "Both checks passed.".to_owned(),
        _ => format!("All {checks} checks passed."),
    }
}

fn that_failed(checks: &[Check], was_cancelled: bool) -> Vec<&str> {
    let failed = checks
        .iter()
        .filter(|check| check.state == CheckState::Failed && check.was_cancelled == was_cancelled);
    failed.map(|check| check.name.as_str()).collect()
}

pub fn failed_of(checks: &[Check]) -> Vec<&str> {
    that_failed(checks, false)
}

pub fn cancelled_of(checks: &[Check]) -> Vec<&str> {
    that_failed(checks, true)
}

pub fn state_of(checks: &[Check]) -> Checks {
    let any = |state| checks.iter().any(|check| check.state == state);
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

pub(crate) fn lasting_name<'a>(node: &'a str, url: &'a str) -> Cow<'a, str> {
    match node {
        "" => Cow::from(url),
        node if is_on_github(url) => Cow::from(node),
        node => Cow::from(format!("{}#{node}", site_of(url))),
    }
}

impl PrDetail {
    pub fn checks_state(&self) -> Checks {
        state_of(&self.checks)
    }

    pub fn status(&self) -> PrStatus {
        let merging = &self.merging;
        let known = PrStatus::of(self.state, self.checks_state(), self.changes_requested);
        if !self.is_open() {
            return known;
        }
        match known {
            _ if merging.queued.is_some() => PrStatus::Queued,
            _ if self.has_conflicts() => PrStatus::Conflicts,
            PrStatus::ChecksFail | PrStatus::ChangesRequested => known,
            _ if merging.dropped.is_some() => PrStatus::Dropped,
            PrStatus::Draft => PrStatus::Draft,
            _ if merging.set_by.is_some() => PrStatus::MergesItself,
            PrStatus::ChecksRun => PrStatus::ChecksRun,
            _ if merging.needs_review => PrStatus::InReview,
            _ if merging.is_behind => PrStatus::Behind,
            _ if self.mergeable == Mergeable::Blocked => PrStatus::Blocked,
            _ if self.mergeable == Mergeable::Yes => PrStatus::Ready,
            known => known,
        }
    }

    pub fn keeps_what_github_works_out(&mut self, before: &Self) {
        if self.mergeable == Mergeable::Unknown && self.head == before.head {
            self.mergeable = before.mergeable;
            self.merging.is_behind = before.merging.is_behind;
        }
    }

    pub fn has_conflicts(&self) -> bool {
        self.is_open() && self.mergeable == Mergeable::Conflicts
    }

    pub fn goes_into(&self) -> &str {
        match self.merging.into.as_str() {
            "" => "its base branch",
            into => into,
        }
    }

    pub fn says_it_conflicts(&self) -> String {
        format!("#{} has conflicts with {}.", self.number, self.goes_into())
    }

    pub fn says_it_dropped(&self) -> String {
        let why = self.merging.dropped.and_then(Dropped::why);
        let why = why.map_or_else(String::new, |why| format!(": {why}"));
        format!("#{} dropped out of the merge queue{why}.", self.number)
    }

    pub fn id(&self) -> Option<PrId> {
        PrId::of_url(&self.url)
    }

    pub fn short(&self) -> PullRequest {
        PullRequest {
            node: self.node.clone(),
            number: self.number,
            url: self.url.clone(),
            title: self.title.clone(),
            state: self.state,
            checks: self.checks_state(),
            changes_requested: self.changes_requested,
            status: self.status(),
        }
    }

    pub fn card(&self) -> PrCard {
        PrCard {
            number: self.number,
            url: self.url.clone(),
            title: self.title.clone(),
            state: self.state,
            status: Some(self.status()),
            size: self.size,
            trouble: None,
        }
    }

    pub fn lasting_name(&self) -> Cow<'_, str> {
        lasting_name(&self.node, &self.url)
    }

    pub fn is_the_same_as(&self, other: &Self) -> bool {
        let has_its_name = !self.node.is_empty() && self.node == other.node;
        self.url == other.url || (has_its_name && are_at_one_site(&self.url, &other.url))
    }

    pub fn is_open(&self) -> bool {
        self.state.is_open()
    }

    pub fn failed_checks(&self) -> Vec<&str> {
        failed_of(&self.checks)
    }

    pub fn says_what_failed(&self) -> String {
        let number = self.number;
        match self.failed_checks().as_slice() {
            [] => {
                let cancelled = cancelled_of(&self.checks).join(", ");
                format!("Checks were cancelled on #{number}: {cancelled}.")
            }
            failed => format!("Checks failed on #{number}: {}.", failed.join(", ")),
        }
    }

    pub fn has_new_results_since(&self, old: &Self) -> bool {
        let (before, now) = (old.checks_state(), self.checks_state());
        let has_results = matches!(now, Checks::Passing | Checks::Failing);
        before != now
            || (self.was_only_cancelled() && !old.was_only_cancelled())
            || (has_results && self.is_a_newer_commit_than(old))
    }

    pub fn needs_fixed(&self) -> Vec<PrStatus> {
        let mut all = self.short().needs_fixed();
        if self.is_dropped() && !all.contains(&PrStatus::Dropped) {
            all.push(PrStatus::Dropped);
        }
        all
    }

    pub fn is_dropped(&self) -> bool {
        self.is_open() && self.merging.dropped.is_some() && self.merging.queued.is_none()
    }

    pub fn says_whats_wrong(&self) -> Vec<String> {
        let all = [
            (self.has_failed(), Self::says_what_failed as fn(&Self) -> _),
            (self.has_conflicts(), Self::says_it_conflicts),
            (self.is_dropped(), Self::says_it_dropped),
        ];
        let wrong = all.into_iter().filter(|(is_wrong, _)| *is_wrong);
        wrong.map(|(_, says)| says(self)).collect()
    }

    pub fn has_failed(&self) -> bool {
        self.is_open() && !self.failed_checks().is_empty()
    }

    pub fn has_ended_without_failures(&self) -> bool {
        self.checks_state() == Checks::Passing || self.was_only_cancelled()
    }

    fn was_only_cancelled(&self) -> bool {
        let is_red = self.checks_state() == Checks::Failing;
        is_red && self.failed_checks().is_empty() && !self.some_still_run()
    }

    pub fn some_still_run(&self) -> bool {
        let mut checks = self.checks.iter();
        checks.any(|check| check.state == CheckState::Running)
    }

    fn is_a_newer_commit_than(&self, old: &Self) -> bool {
        !old.head.is_empty() && old.head != self.head
    }

    fn news_of_merging(&self, old: &Self) -> Option<String> {
        let number = self.number;
        let (before, now) = (&old.merging, &self.merging);
        if !self.is_open() {
            return None;
        }
        if self.is_dropped() && !old.is_dropped() {
            return None;
        }
        match (&before.queued, &now.queued) {
            (None, Some(_)) => return Some(format!("#{number} is in the merge queue.")),
            (Some(_), None) => {
                return Some(format!("#{number} was taken out of the merge queue."));
            }
            _ => {}
        }
        match (&before.set_by, &now.set_by) {
            (None, Some(who)) => Some(format!("{who} set #{number} to merge when it's ready.")),
            (Some(_), None) if now.queued.is_none() => {
                Some(format!("#{number} no longer merges by itself."))
            }
            _ => None,
        }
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
                |path| {
                    let file = path.rsplit('/').next().unwrap_or(path);
                    format!("{file} in #{number}")
                },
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
                Checks::Failing if self.was_only_cancelled() => {
                    news.push(self.says_what_failed());
                }
                Checks::Passing => {
                    let passed = all_passed(passed);
                    news.push(format!("{} on #{number}.", passed.trim_end_matches('.')));
                }
                Checks::Failing | Checks::Pending | Checks::None => {}
            }
        }
        news.extend(self.news_of_merging(old));
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            merging: Merging::default(),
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
    fn whats_the_same_pull_request_is_so_for_what_a_thread_lists_too() {
        let at = |node: &str, repository: &str| PrDetail {
            node: node.into(),
            url: format!("https://github.com/acme/{repository}/pull/482"),
            ..pr()
        };
        let known = ["N1", "N2"].into_iter();
        let known =
            known.flat_map(|node| ["api", "backend"].map(|repository| at(node, repository)));
        let known: Vec<_> = known.collect();
        for (one, other) in known
            .iter()
            .flat_map(|one| known.iter().map(move |it| (one, it)))
        {
            let is_so = one.is_the_same_as(other);
            let is_listed_so = one.short().is_the_same_as(&other.short());
            assert_eq!(is_so, is_listed_so, "{one:?} {other:?}");
        }
        let names = [at("N1", "api"), at("", "api")].map(|pr| pr.lasting_name().into_owned());
        assert_eq!(names, ["N1", "https://github.com/acme/api/pull/482"]);
        let elsewhere = PrDetail {
            url: "https://Git.acme.dev/acme/api/pull/482".into(),
            ..at("N1", "api")
        };
        let from_before = |node: &str| PrDetail {
            url: String::new(),
            ..at(node, "api")
        };
        assert!(from_before("N1").is_the_same_as(&at("N1", "api")));
        assert!(!from_before("N1").is_the_same_as(&elsewhere));
        for node in ["N1", ""] {
            let old = from_before(node).short();
            assert!(old.is_the_same_as(&at("N1", "api").short()), "{node:?}");
            assert!(!old.is_the_same_as(&elsewhere.short()), "{node:?}");
        }
        assert!(known.iter().all(|its| !its.is_the_same_as(&elsewhere)));
        let short = elsewhere.short();
        assert!(!short.is_the_same_as(&at("N1", "api").short()));
        assert!(!short.is_the_same_as(&at("", "api").short()));
        assert_eq!(elsewhere.lasting_name(), "https://git.acme.dev/#N1");
    }

    #[test]
    fn a_pull_request_has_one_name_however_its_written() {
        let id = PrId::of_url("https://github.com/Acme/API/pull/482").unwrap();
        assert_eq!(id.to_string(), "acme/api#482");
        assert_eq!("acme/api#482".parse::<PrId>().unwrap(), id);
        for rest in ["/", "/files", "/checks?check_run_id=1", "#issuecomment-1"] {
            let link = format!("https://github.com/acme/api/pull/482{rest}");
            assert_eq!(PrId::of_url(&link), Some(id.clone()), "{link}");
        }
        let elsewhere = "https://github.com.evil.example/acme/api/pull/482";
        assert_eq!(PrId::of_url(elsewhere), None);
        for no in [
            "",
            "api#1",
            "acme/api#0",
            "acme/a\"b#1",
            "acme/api/x#1",
            "acme/api#x",
            "git.acme.dev/acme/api#0",
        ] {
            assert!(no.parse::<PrId>().is_err(), "{no}");
        }
        let elsewhere = "git.acme.dev/Group/team/api#7";
        assert_eq!(elsewhere.parse::<PrId>().unwrap().to_string(), elsewhere);
    }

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
            "jo left a comment on refresh.rs in #482.",
            "Both checks passed on #482.",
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
        assert_eq!(new.says_whats_wrong(), ["Checks failed on #482: build."]);
        assert_eq!(new.short().checks, Checks::Failing);
        new.checks = vec![check("lint", CheckState::Skipped)];
        assert_eq!(new.short().checks, Checks::None);
    }

    #[test]
    fn a_cancelled_check_didnt_fail() {
        let cancelled = |name: &str| Check {
            was_cancelled: true,
            ..check(name, CheckState::Failed)
        };
        let mut new = pr();
        new.checks = vec![cancelled("build")];
        let news = new.news(Some(&pr()));
        assert_eq!(news, ["Checks were cancelled on #482: build."]);
        assert_eq!(new.says_whats_wrong(), [""; 0]);
        let mut before = new.clone();
        before.checks.push(check("test", CheckState::Running));
        assert_eq!(before.news(Some(&pr())), [""; 0], "not yet");
        assert_eq!(new.news(Some(&before)), news);
        new.checks.push(check("test", CheckState::Failed));
        assert_eq!(new.says_whats_wrong(), ["Checks failed on #482: test."]);
    }

    #[test]
    fn the_same_result_of_a_newer_commit_is_news() {
        let at = |head: &str, state| PrDetail {
            checks: vec![check("lint", state)],
            head: head.into(),
            ..pr()
        };
        let passed = CheckState::Passed;
        let new = at("b", passed);
        assert_eq!(
            new.news(Some(&at("a", passed))),
            ["The check passed on #482."]
        );
        assert_eq!(new.news(Some(&new)), [""; 0]);
        let before_heads_were_kept = at("", passed);
        assert_eq!(new.news(Some(&before_heads_were_kept)), [""; 0]);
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

    fn queued(position: u64) -> Option<Queued> {
        let by = "maria".into();
        Some(Queued { position, by })
    }

    fn with(change: impl FnOnce(&mut PrDetail)) -> PrDetail {
        let mut its = PrDetail {
            mergeable: Mergeable::Yes,
            ..pr()
        };
        its.merging.into = "main".into();
        change(&mut its);
        its
    }

    #[test]
    fn its_status_is_what_stands_in_the_way_first() {
        let blocked = |it: &mut PrDetail| it.mergeable = Mergeable::Blocked;
        let conflicts = |it: &mut PrDetail| it.mergeable = Mergeable::Conflicts;
        let fails = |it: &mut PrDetail| it.checks = vec![check("test", CheckState::Failed)];
        let runs = |it: &mut PrDetail| it.checks = vec![check("test", CheckState::Running)];
        let asked = |it: &mut PrDetail| it.changes_requested = true;
        let dropped = |it: &mut PrDetail| it.merging.dropped = Some(Dropped::Unknown);
        let draft = |it: &mut PrDetail| it.state = PrState::Draft;
        let set = |it: &mut PrDetail| it.merging.set_by = Some("maria".into());
        let review = |it: &mut PrDetail| it.merging.needs_review = true;
        let behind = |it: &mut PrDetail| it.merging.is_behind = true;
        let waits = |it: &mut PrDetail| it.merging.queued = queued(1);
        let unknown = |it: &mut PrDetail| it.mergeable = Mergeable::Unknown;
        type Change = fn(&mut PrDetail);
        let by_what_comes_first: [(Change, PrStatus); 11] = [
            (waits, PrStatus::Queued),
            (conflicts, PrStatus::Conflicts),
            (fails, PrStatus::ChecksFail),
            (asked, PrStatus::ChangesRequested),
            (dropped, PrStatus::Dropped),
            (draft, PrStatus::Draft),
            (set, PrStatus::MergesItself),
            (runs, PrStatus::ChecksRun),
            (review, PrStatus::InReview),
            (behind, PrStatus::Behind),
            (blocked, PrStatus::Blocked),
        ];
        assert_eq!(with(|_| {}).status(), PrStatus::Ready);
        assert_eq!(with(unknown).status(), PrStatus::Open);
        for (at, (first, status)) in by_what_comes_first.into_iter().enumerate() {
            assert_eq!(with(first).status(), status);
            for (later, _) in &by_what_comes_first[at + 1..] {
                let both = with(|it| {
                    later(it);
                    first(it);
                });
                assert_eq!(both.status(), status, "{both:?}");
            }
        }
        for (state, status) in [
            (PrState::Merged, PrStatus::Merged),
            (PrState::Closed, PrStatus::Closed),
        ] {
            let over = with(|it| {
                conflicts(it);
                waits(it);
                it.state = state;
            });
            assert_eq!(over.status(), status);
        }
    }

    #[test]
    fn whats_from_before_statuses_or_from_a_newer_meh_still_has_one() {
        let kept = |status: &str| {
            let kept = format!(
                r#"{{"number":1,"url":"u","state":"open","checks":"failing","changes_requested":false{status}}}"#
            );
            serde_json::from_str::<PullRequest>(&kept).unwrap().status
        };
        assert_eq!(kept(""), PrStatus::ChecksFail);
        assert_eq!(kept(r#","status":"on_fire""#), PrStatus::ChecksFail);
        assert_eq!(kept(r#","status":"queued""#), PrStatus::Queued);
    }

    #[test]
    fn the_way_to_a_merge_is_news_once() {
        let waits = |it: &mut PrDetail| it.merging.queued = queued(2);
        let set = |it: &mut PrDetail| it.merging.set_by = Some("maria".into());
        let dropped = |it: &mut PrDetail| it.merging.dropped = Some(Dropped::ChecksFailed);
        let conflicts = |it: &mut PrDetail| it.mergeable = Mergeable::Conflicts;
        let plain = with(|_| {});
        for (before, now, news) in [
            (
                &plain,
                with(set),
                "maria set #482 to merge when it's ready.",
            ),
            (
                &with(set),
                plain.clone(),
                "#482 no longer merges by itself.",
            ),
            (&with(set), with(waits), "#482 is in the merge queue."),
            (
                &with(waits),
                plain.clone(),
                "#482 was taken out of the merge queue.",
            ),
        ] {
            assert_eq!(now.news(Some(before)), [news]);
            assert_eq!(now.news(Some(&now)), [""; 0], "{news}");
        }
        for (wrong, says) in [
            (
                with(dropped),
                "#482 dropped out of the merge queue: its checks failed there.",
            ),
            (with(conflicts), "#482 has conflicts with main."),
        ] {
            assert_eq!(
                wrong.news(Some(&with(waits))).len(),
                usize::from(!wrong.is_dropped())
            );
            assert_eq!(wrong.says_whats_wrong(), [says]);
        }
        let moved_up = with(|it| it.merging.queued = queued(1));
        assert_eq!(moved_up.news(Some(&with(waits))), [""; 0]);
        let merged = with(|it| it.state = PrState::Merged);
        assert_eq!(merged.news(Some(&with(waits))), ["#482 was merged."]);
    }

    #[test]
    fn a_comment_from_a_panel_of_an_older_mehd_is_still_one() {
        let clicked = r#"{"do":"reply","text":"Looks good"}"#;
        let text = "Looks good".into();
        let change = serde_json::from_str::<PrChange>(clicked).unwrap();
        assert_eq!(change, PrChange::Comment { text });
    }

    #[test]
    fn a_click_names_the_commit_and_one_from_an_older_mehd_doesnt() {
        let read = |clicked| serde_json::from_str::<PrChange>(clicked).unwrap();
        let seen = |commit: &str| Some(commit.to_owned());
        let old = read(r#"{"do":"merge"}"#);
        assert_eq!(old, PrChange::Merge { seen: None });
        for (did, change) in [
            ("merge", PrChange::Merge { seen: seen("a") }),
            ("approve", PrChange::Approve { seen: seen("a") }),
            (
                "merge_when_ready",
                PrChange::MergeWhenReady { seen: seen("a") },
            ),
        ] {
            assert_eq!(json!(change), json!({"do": did, "seen": "a"}));
            assert_eq!(change.seen(), Some("a"));
        }
        let as_an_older_one_reads = read(r#"{"do":"dont_merge","seen":"a"}"#);
        assert_eq!(as_an_older_one_reads, PrChange::DontMerge);
    }

    #[test]
    fn conflicts_arent_over_while_github_works_them_out_again() {
        let conflicts = with(|it| {
            it.mergeable = Mergeable::Conflicts;
            it.head = "a".into();
        });
        let asked_too_soon = |head: &str| {
            let mut now = with(|it| {
                it.mergeable = Mergeable::Unknown;
                it.head = head.into();
            });
            now.keeps_what_github_works_out(&conflicts);
            now.mergeable
        };
        assert_eq!(asked_too_soon("a"), Mergeable::Conflicts);
        assert_eq!(asked_too_soon("b"), Mergeable::Unknown);
    }
}
