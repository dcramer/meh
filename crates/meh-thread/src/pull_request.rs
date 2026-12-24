use crate::Hold;
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, PrStatus, PullRequest},
    id::WaitId,
    pr::{Mergeable, PrDetail, PrId},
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
    #[serde(default)]
    #[cfg_attr(feature = "typescript", ts(type = "string | null"))]
    pub pr: Option<PrId>,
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
            pr: pr.id(),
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
            pr: pr.id(),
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

fn shows(summary: &Summary, pr: &PrDetail) -> bool {
    let short = pr.short();
    summary.pull_requests().any(|its| {
        let mut its = its.clone();
        if !its.title.is_empty() {
            its.title.clone_from(&short.title);
        }
        its == short
    })
}

#[must_use]
pub fn is_known(pr: &PrDetail, its: Option<&ItsPullRequest>, summary: &Summary) -> bool {
    shows(summary, pr) && its.is_some_and(|its| its.known == *pr)
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Heard {
    pub events: Vec<EventKind>,
    pub its: Option<ItsPullRequest>,
    pub news: Option<PrNews>,
    pub asks_you: Option<String>,
}

pub(crate) fn hears(
    pr: &PrDetail,
    is_current: bool,
    its: Option<ItsPullRequest>,
    summary: &Summary,
) -> Heard {
    if is_known(pr, its.as_ref(), summary) {
        return Heard::default();
    }
    let known = its.as_ref().map(|its| &its.known);
    let mut notes = pr.news(known);
    if notes.is_empty() && !shows(summary, pr) {
        notes.push(String::new());
    }
    let events = notes.into_iter().map(|note| {
        let pr = pr.short();
        EventKind::PrChanged { pr, note }
    });
    let news = match known {
        Some(known) => {
            let mut known = known.clone();
            if !is_current {
                known.checks.clone_from(&pr.checks);
                known.head.clone_from(&pr.head);
                known.mergeable = pr.mergeable;
                known.merging.clone_from(&pr.merging);
            }
            PrNews::between(&known, pr)
        }
        None => {
            let was_there = summary
                .pull_requests()
                .any(|it| it.is_the_same_as(&pr.short()));
            let is_broken = is_current && (fails(pr) || pr.has_conflicts());
            (is_broken && !was_there).then(|| PrNews::result_of(pr))
        }
    };
    let asks_you = known.is_some_and(|known| pr.asks_for_changes_since(known))
        && pr.is_open()
        && summary.archived.is_none();
    Heard {
        events: events.collect(),
        asks_you: news.as_ref().filter(|_| asks_you).map(|it| it.news.clone()),
        news,
        its: Some(ItsPullRequest {
            known: pr.clone(),
            failure_told: its.and_then(|its| its.failure_told),
        }),
    }
}

impl Heard {
    pub(crate) fn gives_up(
        &mut self,
        its: Option<&ItsPullRequest>,
        summary: &Summary,
        hold: &Hold,
    ) {
        if self.news.as_ref().is_some_and(PrNews::is_for_the_agent) {
            return;
        }
        let its = self.its.as_ref().or(its);
        if let Some(gave_up) = its.filter(|its| its.has_been_given_up(summary, hold)) {
            let known = gave_up.known.clone();
            let left = what_is_left(&known);
            self.asks_you.get_or_insert(left);
            self.its = Some(ItsPullRequest {
                failure_told: Some(known.head.clone()),
                known,
            });
        }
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

pub(crate) fn is_about(id: &PrId, pr: &PullRequest, summary: &Summary) -> bool {
    match summary.pull_request(id) {
        Some(its) => its.is_the_same_as(pr),
        None => pr.id().as_ref() == Some(id),
    }
}

pub(crate) fn waits_for(what: &Awaited, pr: &PullRequest, summary: &Summary) -> bool {
    match what {
        Awaited::Checks { pr: of } | Awaited::Review { pr: of } => {
            of.as_ref().is_none_or(|of| is_about(of, pr, summary))
        }
        Awaited::Threads { .. } | Awaited::Build { .. } | Awaited::Time | Awaited::Unknown => false,
    }
}

pub fn waits_for_its_pull_request(summary: &Summary, pr: &PullRequest) -> Vec<WaitId> {
    let waits = summary.waits.iter();
    let waits = waits.filter(|wait| waits_for(&wait.what, pr, summary));
    waits.map(|wait| wait.id).collect()
}

pub fn has_to_be_looked_for(summary: &Summary, pr: &PullRequest) -> Option<Vec<WaitId>> {
    let waits = waits_for_its_pull_request(summary, pr);
    let gave_up = pr.status.is_for_the_agent() && is_at_rest(summary);
    let wants_to_know = summary.archived.is_none() && (!waits.is_empty() || gave_up);
    wants_to_know.then_some(waits)
}

fn is_at_rest(summary: &Summary) -> bool {
    let now = summary.now();
    now.doing == Doing::Over && !now.failed
}

impl ItsPullRequest {
    fn has_been_given_up(&self, summary: &Summary, hold: &Hold) -> bool {
        let is_told = self.failure_told.as_ref() == Some(&self.known.head);
        self.known.status().is_for_the_agent()
            && !is_told
            && hold.why().is_none()
            && is_at_rest(summary)
    }
}
