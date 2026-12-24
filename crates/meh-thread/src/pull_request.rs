use crate::{Hold, facts::Seen};
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState, PullRequest},
    id::WaitId,
    pr::{PrDetail, PrId},
    thread::{Doing, Later, Summary},
};
use serde::{Deserialize, Serialize};

mod settling;

pub use settling::{Fixing, MOST_TRIES, Problem, Tries, tries_of, was_set_back};

pub const ONLY_ITS_OWN: &str =
    "Fix only the failures this pull request caused, and never skip a check.";
pub const RESOLVE: &str = "Bring the branch up to date with it, keep what both sides meant, see \
that it still works, and push.";
pub const FIND_OUT_WHY: &str = "Find out why, and fix it if this pull request caused it.";

#[derive(Clone, Debug, PartialEq)]
pub struct ItsPullRequest {
    pub known: PrDetail,
    pub failure_told: Option<String>,
    pub fixing: Fixing,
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
    #[serde(default)]
    pub is_a_try: bool,
}

impl PrNews {
    fn of(pr: &PrDetail, news: String) -> Self {
        Self {
            pr: pr.id(),
            news,
            fails: false,
            conflicts: false,
            was_dropped: false,
            is_a_review: false,
            is_a_result: false,
            is_a_try: false,
        }
    }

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
        let has_results = has_ended_without_failures(pr) && pr.has_new_results_since(known);
        (!news.is_empty()).then(|| Self {
            is_a_review: news != besides_reviews.news(Some(known)).join(" "),
            is_a_result: has_results || (known.is_open() && !pr.is_open()),
            ..Self::of(pr, news)
        })
    }

    fn of_whats_wrong(pr: &PrDetail) -> Option<Self> {
        let mut news = pr.says_whats_wrong();
        if pr.has_failed() && pr.some_still_run() {
            news.push("Others still run.".into());
        }
        (!news.is_empty()).then(|| Self {
            fails: pr.has_failed(),
            conflicts: pr.has_conflicts(),
            was_dropped: pr.is_dropped(),
            is_a_result: pr.has_failed(),
            ..Self::of(pr, news.join(" "))
        })
    }

    pub(crate) fn result_of(pr: &PrDetail) -> Self {
        let mut before = pr.clone();
        if pr.is_open() {
            before.checks.clear();
        } else {
            before.state = PrState::Open;
        }
        let ended = Self::between(&before, pr);
        let wrong = Self::of_whats_wrong(pr).filter(|it| it.fails || it.conflicts);
        match (ended, wrong) {
            (Some(ended), Some(wrong)) => Self {
                news: format!("{} {}", ended.news, wrong.news),
                ..wrong
            },
            (None, Some(news)) | (Some(news), None) => news,
            (None, None) => Self {
                is_a_result: true,
                ..Self::of(pr, format!("#{} has no checks.", pr.number))
            },
        }
    }
}

pub(crate) fn has_ended_without_failures(pr: &PrDetail) -> bool {
    match pr.checks_state() {
        Checks::Passing => true,
        Checks::Failing => pr.failed_checks().is_empty() && !pr.some_still_run(),
        Checks::Pending | Checks::None => false,
    }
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

#[derive(Debug, PartialEq)]
pub(crate) struct Heard {
    pub events: Vec<EventKind>,
    pub its: ItsPullRequest,
    pub news: Option<PrNews>,
    pub is_settled: bool,
    pub takes_back: bool,
    pub asks_you: Option<String>,
}

pub(crate) fn hears(
    seen: &Seen,
    its: Option<&ItsPullRequest>,
    unheard: Option<&UnheardReport>,
    fixes_itself: bool,
    summary: &Summary,
) -> Heard {
    let (pr, is_current) = (&*seen.pr, seen.says_checks_are_current());
    let known = its.map(|its| &its.known);
    let mut notes = match is_known(pr, its, summary) {
        true => vec![],
        false => pr.news(known),
    };
    if notes.is_empty() && !shows(summary, pr) {
        notes.push(String::new());
    }
    let news = known.and_then(|known| {
        let mut known = known.clone();
        if !is_current {
            known.checks.clone_from(&pr.checks);
            known.head.clone_from(&pr.head);
            known.merging.clone_from(&pr.merging);
        }
        PrNews::between(&known, pr)
    });
    let asks_you = known.is_some_and(|known| pr.asks_for_changes_since(known))
        && pr.is_open()
        && summary.archived.is_none();
    let was_there = || {
        let mut there = summary.pull_requests();
        there.any(|it| it.is_the_same_as(&pr.short()))
    };
    let mut fixing = match its {
        Some(its) => its.fixing.clone(),
        None if was_there() => Fixing::told(Problem::of(pr)),
        None => Fixing::default(),
    };
    let now = if is_current {
        Problem::of(pr)
    } else {
        Problem::default()
    };
    if !is_current {
        fixing.is_outdated();
    }
    let is_a_try = unheard.is_some_and(|it| it.is_a_try);
    if unheard.is_none() {
        fixing.is_heard();
    }
    let is_no_more = fixing.reports_whats_over(&now) || (is_a_try && !fixing.has_told(&now));
    let mut takes_back = seen.at_ms.is_some() && is_no_more && fixing.takes_back();
    let is_settled = fixing.follows(known, pr, &now, (seen.at_ms, fixes_itself));
    if is_settled && !fixing.has_told(&now) {
        takes_back |= fixing.takes_back();
    }
    if summary.archived.is_some() {
        fixing.is_told_of(&Problem::of(pr));
    }
    Heard {
        events: notes.into_iter().map(|note| changed(pr, note)).collect(),
        asks_you: news.as_ref().filter(|_| asks_you).map(|it| it.news.clone()),
        news,
        is_settled: is_current && is_settled,
        takes_back,
        its: ItsPullRequest {
            known: pr.clone(),
            failure_told: its.and_then(|its| its.failure_told.clone()),
            fixing,
        },
    }
}

fn changed(pr: &PrDetail, note: String) -> EventKind {
    let pr = pr.short();
    EventKind::PrChanged { pr, note }
}

pub(crate) struct UnheardReport {
    pub id: String,
    pub is_a_try: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Report {
    pub event: EventKind,
    pub news: PrNews,
}

impl ItsPullRequest {
    pub(crate) fn reports(&mut self) -> Option<Report> {
        let problem = Problem::of(&self.known);
        if self.fixing.has_told(&problem) {
            return None;
        }
        let news = PrNews::of_whats_wrong(&self.known)?;
        self.fixing.reports(&problem);
        self.person_may_hear_of(&problem);
        let event = changed(&self.known, news.news.clone());
        Some(Report { event, news })
    }

    pub fn is_told_of_it(&mut self) {
        let problem = Problem::of(&self.known);
        if !self.fixing.has_told(&problem) {
            self.person_may_hear_of(&problem);
        }
        self.fixing.is_told_of(&problem);
    }

    fn person_may_hear_of(&mut self, problem: &Problem) {
        if !self.fixing.has_told_the_person(problem) {
            self.failure_told = None;
        }
    }

    pub(crate) fn has_more_to_fix(&self) -> bool {
        self.fixing.has_more_to_fix(&Problem::of(&self.known))
    }

    pub(crate) fn whats_untold(&self) -> Option<PrNews> {
        let is_new = !self.fixing.has_told(&Problem::of(&self.known));
        PrNews::of_whats_wrong(&self.known).filter(|_| is_new)
    }

    pub(crate) fn failed_so_far(&self) -> Option<PrNews> {
        let is_open = self.fixing.is_unsettled() && self.known.has_failed();
        PrNews::of_whats_wrong(&self.known).filter(|_| is_open)
    }

    pub(crate) fn gives_up(&mut self, is_new: bool, summary: &Summary, hold: &Hold) -> bool {
        let known = &self.known;
        let problem = Problem::of(known);
        let is_told = self.failure_told.as_ref() == Some(&known.head);
        let gives_up = problem.is_any()
            && known.status().needs_a_fix()
            && self.fixing.has_told(&problem)
            && !self.fixing.is_unsettled()
            && !is_told
            && match is_new {
                true => is_at_rest(summary) || waits_for_something(summary),
                false => is_at_rest(summary) && hold.why().is_none(),
            };
        if gives_up {
            self.failure_told = Some(known.head.clone());
            self.fixing.person_is_told_of(&problem);
        }
        gives_up
    }
}

pub(crate) fn what_is_left(pr: &PrDetail, tries: u32) -> String {
    let number = pr.number;
    let after = match tries {
        MOST_TRIES.. => format!(" after {tries} tries"),
        _ => String::new(),
    };
    if pr.has_conflicts() {
        return format!(
            "#{number} still has conflicts with {}{after}.",
            pr.goes_into()
        );
    }
    if pr.has_failed() {
        let failed = pr.failed_checks().join(", ");
        return format!("Checks still fail on #{number}{after}: {failed}.");
    }
    format!("#{number} is still out of the merge queue{after}.")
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

pub fn has_to_be_looked_at_soon(summary: &Summary, pr: &PullRequest) -> Option<Vec<WaitId>> {
    let is_soon =
        |waits: &Vec<_>| !waits.is_empty() || (pr.status.is_for_the_agent() && is_at_rest(summary));
    has_to_be_looked_for(summary, pr).filter(is_soon)
}

pub fn has_to_be_looked_for(summary: &Summary, pr: &PullRequest) -> Option<Vec<WaitId>> {
    let waits = waits_for_its_pull_request(summary, pr);
    let is_broken = pr.status.needs_a_fix() && !summary.now().is_in_a_turn();
    let wants_to_know = summary.archived.is_none() && (!waits.is_empty() || is_broken);
    wants_to_know.then_some(waits)
}

fn waits_for_something(summary: &Summary) -> bool {
    let now = summary.now();
    matches!(now.doing, Doing::Later(Later::Waiting { .. })) && !now.failed
}

fn is_at_rest(summary: &Summary) -> bool {
    let now = summary.now();
    now.doing == Doing::Over && !now.failed
}
