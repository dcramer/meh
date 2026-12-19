use super::Over;
use crate::store::pull_requests::ItsPullRequest;
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, Wait},
    pr::PrDetail,
    thread::{Doing, Summary},
};
use std::collections::BTreeMap;

const NO_CHECKS_MS: u64 = 90_000;

#[derive(Debug, PartialEq)]
pub struct Told {
    pub news: String,
    pub fails: bool,
}

#[derive(Default)]
pub struct Heard {
    pub events: Vec<EventKind>,
    pub over: Vec<Over>,
    pub told: Option<Told>,
    pub asks_you: Option<String>,
}

pub fn fails(pr: &PrDetail) -> bool {
    pr.is_open() && pr.checks_state() == Checks::Failing
}

pub fn is_known(pr: &PrDetail, known: Option<&PrDetail>, summary: &Summary) -> bool {
    known == Some(pr) && summary.pr.as_ref() == Some(&pr.short())
}

pub fn over_checks(pr: &PrDetail, since_ms: u64, now_ms: u64) -> Option<String> {
    let number = pr.number;
    match pr.state {
        PrState::Merged => return Some(format!("#{number} was merged.")),
        PrState::Closed => return Some(format!("#{number} was closed without merging.")),
        PrState::Draft | PrState::Open => {}
    }
    match pr.checks_state() {
        Checks::Pending => None,
        Checks::None if now_ms < since_ms + NO_CHECKS_MS => None,
        Checks::None => Some(format!("#{number} has no checks.")),
        Checks::Passing | Checks::Failing => {
            let mut old = pr.clone();
            old.checks.clear();
            Some(pr.news(Some(&old)).join(" "))
        }
    }
}

pub fn over_review(pr: &PrDetail, before: &PrDetail) -> Option<String> {
    let mut old = pr.clone();
    old.state = before.state;
    old.reviews.clone_from(&before.reviews);
    old.comments.clone_from(&before.comments);
    let news = pr.news(Some(&old));
    (!news.is_empty()).then(|| news.join(" "))
}

fn what_ends(wait: &Wait, pr: &PrDetail, its: &ItsPullRequest, now_ms: u64) -> Option<Over> {
    let said = match wait.what {
        Awaited::Checks => over_checks(pr, wait.id.created_ms(), now_ms),
        Awaited::Review => over_review(pr, its.before_review.as_ref()?),
        _ => None,
    }?;
    Some(Over::happened(wait, said.clone(), &said, BTreeMap::new()))
}

pub fn whats_new(
    pr: &PrDetail,
    its: Option<&ItsPullRequest>,
    summary: &Summary,
    now_ms: u64,
) -> Heard {
    let its = its.filter(|its| its.known.is_the_same_as(pr));
    let known = its.map(|its| &its.known);
    let mut notes = pr.news(known);
    let all = notes.join(" ");
    if notes.is_empty() && summary.pr.as_ref() != Some(&pr.short()) {
        notes.push(String::new());
    }
    let events = notes.into_iter().map(|note| {
        let pr = pr.short();
        EventKind::PrChanged { pr, note }
    });
    let events = events.collect();
    let Some(its) = its else {
        return Heard {
            events,
            ..Heard::default()
        };
    };
    let known = &its.known;
    let (mut ends_checks, mut ends_a_review, mut over) = (false, false, vec![]);
    for wait in &summary.waits {
        if let Some(ended) = what_ends(wait, pr, its, now_ms) {
            ends_checks |= wait.what == Awaited::Checks;
            ends_a_review |= wait.what == Awaited::Review;
            over.push(ended);
        }
    }
    let mut besides = known.clone();
    if ends_checks {
        besides.checks.clone_from(&pr.checks);
        besides.head.clone_from(&pr.head);
    }
    if ends_a_review {
        besides.reviews.clone_from(&pr.reviews);
        besides.comments.clone_from(&pr.comments);
    }
    if ends_a_review || (ends_checks && !pr.is_open()) {
        besides.state = pr.state;
    }
    let news = pr.news(Some(&besides));
    let is_new_failure = fails(pr) && (pr.has_new_results_since(known) || !fails(known));
    let asks_you = pr.is_open()
        && pr.asks_for_changes_since(known)
        && !ends_a_review
        && summary.archived.is_none();
    Heard {
        events,
        over,
        told: (!news.is_empty()).then(|| Told {
            news: news.join(" "),
            fails: is_new_failure && !ends_checks,
        }),
        asks_you: asks_you.then_some(all),
    }
}

pub fn untold_failure(its: Option<ItsPullRequest>, summary: &Summary) -> Option<PrDetail> {
    let its = its.filter(|its| fails(&its.known))?;
    let is_told = its.failure_told.as_ref() == Some(&its.known.head);
    (!is_told && has_given_up(summary)).then_some(its.known)
}

pub fn still_fail(pr: &PrDetail) -> String {
    let failed = pr.failed_checks().join(", ");
    format!("Checks still fail on #{}: {failed}.", pr.number)
}

fn has_given_up(summary: &Summary) -> bool {
    summary.now().doing == Doing::Over
}

#[cfg(test)]
mod tests;
