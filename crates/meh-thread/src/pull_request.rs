use crate::{Decided, Hold};
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, PrStatus},
    id::WaitId,
    pr::{Mergeable, PrDetail},
    thread::{Doing, Summary},
};
use serde::{Deserialize, Serialize};

pub const ONLY_ITS_OWN: &str =
    "Fix only the failures this pull request caused, and never skip a check.";
pub const RESOLVE: &str = "Bring the branch up to date with it, keep what both sides meant, see \
that it still works, and push.";
pub const FIND_OUT_WHY: &str = "Find out why, and fix it if this pull request caused it.";

#[derive(Clone, Debug, PartialEq)]
pub struct ItsPullRequest {
    pub known: PrDetail,
    pub failure_told: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PrNews {
    pub news: String,
    pub fails: bool,
    #[serde(default)]
    pub conflicts: bool,
    #[serde(default)]
    pub was_dropped: bool,
    #[serde(default)]
    pub is_a_review: bool,
    #[serde(default)]
    pub is_a_result: bool,
}

impl PrNews {
    pub fn words(&self) -> String {
        let what_to_do = [
            (self.conflicts, RESOLVE),
            (self.was_dropped, FIND_OUT_WHY),
            (self.fails, ONLY_ITS_OWN),
        ];
        let what_to_do = what_to_do.into_iter().filter(|(is_needed, _)| *is_needed);
        let words = [self.news.as_str()].into_iter();
        let words: Vec<_> = words.chain(what_to_do.map(|(_, what)| what)).collect();
        words.join(" ")
    }

    pub fn is_for_the_agent(&self) -> bool {
        self.fails || self.conflicts || self.was_dropped
    }

    fn between(known: &PrDetail, pr: &PrDetail) -> Option<Self> {
        let news = pr.news(Some(known)).join(" ");
        let mut besides_reviews = pr.clone();
        besides_reviews.reviews.clone_from(&known.reviews);
        besides_reviews.comments.clone_from(&known.comments);
        let has_results = matches!(pr.checks_state(), Checks::Passing | Checks::Failing);
        let is_new = pr.has_new_results_since(known) || (fails(pr) && !fails(known));
        (!news.is_empty()).then(|| Self {
            is_a_review: news != besides_reviews.news(Some(known)).join(" "),
            is_a_result: (has_results && is_new) || (known.is_open() && !pr.is_open()),
            fails: fails(pr) && is_new,
            conflicts: pr.has_new_conflicts_since(known),
            was_dropped: pr.was_dropped_since(known),
            news,
        })
    }

    pub(crate) fn result_of(pr: &PrDetail) -> Self {
        let mut before = pr.clone();
        if pr.is_open() {
            before.checks.clear();
            before.mergeable = Mergeable::Unknown;
        } else {
            before.state = PrState::Open;
        }
        Self::between(&before, pr).unwrap_or_else(|| Self {
            news: format!("#{} has no checks.", pr.number),
            fails: false,
            conflicts: false,
            was_dropped: false,
            is_a_review: false,
            is_a_result: true,
        })
    }
}

fn fails(pr: &PrDetail) -> bool {
    pr.is_open() && pr.checks_state() == Checks::Failing
}

#[must_use]
pub fn is_known(pr: &PrDetail, its: Option<&ItsPullRequest>, summary: &Summary) -> bool {
    summary.pr.as_ref() == Some(&pr.short()) && its.is_some_and(|its| its.known == *pr)
}

pub(crate) fn hears(
    pr: &PrDetail,
    is_current: bool,
    its: Option<ItsPullRequest>,
    summary: &Summary,
) -> Decided {
    if is_known(pr, its.as_ref(), summary) {
        return Decided::default();
    }
    let its = its.filter(|its| its.known.is_the_same_as(pr));
    let known = its.as_ref().map(|its| &its.known);
    let shows_it = summary.pr.as_ref() == Some(&pr.short());
    let mut notes = pr.news(known);
    if notes.is_empty() && !shows_it {
        notes.push(String::new());
    }
    let events = notes.into_iter().map(|note| {
        let pr = pr.short();
        EventKind::PrChanged { pr, note }
    });
    let news = known.and_then(|known| {
        let mut known = known.clone();
        if !is_current {
            known.checks.clone_from(&pr.checks);
            known.head.clone_from(&pr.head);
            known.mergeable = pr.mergeable;
            known.merging.clone_from(&pr.merging);
        }
        PrNews::between(&known, pr)
    });
    let asks_you = known.is_some_and(|known| pr.asks_for_changes_since(known))
        && pr.is_open()
        && summary.archived.is_none();
    Decided {
        events: events.collect(),
        asks_you: news.as_ref().filter(|_| asks_you).map(|it| it.news.clone()),
        news,
        its: Some(ItsPullRequest {
            known: pr.clone(),
            failure_told: its.and_then(|its| its.failure_told),
        }),
        ..Decided::default()
    }
}

pub(crate) fn gives_up(its: Option<ItsPullRequest>, summary: &Summary, hold: &Hold) -> Decided {
    let gave_up = its.filter(|its| its.has_been_given_up(summary, hold));
    let Some(ItsPullRequest { known, .. }) = gave_up else {
        return Decided::default();
    };
    Decided {
        asks_you: Some(what_is_left(&known)),
        its: Some(ItsPullRequest {
            failure_told: Some(known.head.clone()),
            known,
        }),
        ..Decided::default()
    }
}

fn what_is_left(pr: &PrDetail) -> String {
    let number = pr.number;
    match pr.status() {
        PrStatus::Conflicts => format!("#{number} still has conflicts with {}.", pr.goes_into()),
        PrStatus::Dropped => format!("#{number} is still out of the merge queue."),
        _ => {
            let failed = pr.failed_checks().join(", ");
            format!("Checks still fail on #{number}: {failed}.")
        }
    }
}

pub fn waits_for_its_pull_request(summary: &Summary) -> Vec<WaitId> {
    let waits = summary.waits.iter();
    let waits = waits.filter(|wait| matches!(wait.what, Awaited::Checks | Awaited::Review));
    waits.map(|wait| wait.id).collect()
}

pub fn has_to_be_looked_for(summary: &Summary) -> Option<Vec<WaitId>> {
    let waits = waits_for_its_pull_request(summary);
    let is_open = summary.archived.is_none() && summary.pr.is_some();
    let wants_to_know = is_open && (!waits.is_empty() || gave_up(summary));
    wants_to_know.then_some(waits)
}

fn gave_up(summary: &Summary) -> bool {
    let now = summary.now();
    let pr = summary.pr.as_ref();
    let is_left = pr.is_some_and(|pr| pr.status.is_for_the_agent());
    now.doing == Doing::Over && !now.failed && is_left
}

impl ItsPullRequest {
    fn has_been_given_up(&self, summary: &Summary, hold: &Hold) -> bool {
        let is_told = self.failure_told.as_ref() == Some(&self.known.head);
        self.known.status().is_for_the_agent()
            && !is_told
            && hold.why().is_none()
            && gave_up(summary)
    }
}
