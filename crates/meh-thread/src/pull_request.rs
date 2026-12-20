use crate::{Decided, Hold};
use meh_proto::{
    event::{Checks, EventKind, PrState, PullRequest},
    pr::PrDetail,
    thread::{Doing, Summary},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct ItsPullRequest {
    pub known: PrDetail,
    pub failure_told: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrNews {
    pub news: String,
    pub fails: bool,
    #[serde(default)]
    pub is_a_review: bool,
    #[serde(default)]
    pub is_a_result: bool,
}

impl PrNews {
    pub fn words(&self) -> String {
        let news = &self.news;
        if !self.fails {
            return news.clone();
        }
        format!("{news} Fix only the failures this pull request caused, and never skip a check.")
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
            news,
        })
    }

    pub(crate) fn result_of(pr: &PrDetail) -> Self {
        let mut before = pr.clone();
        if pr.is_open() {
            before.checks.clear();
        } else {
            before.state = PrState::Open;
        }
        Self::between(&before, pr).unwrap_or_else(|| Self {
            news: format!("#{} has no checks.", pr.number),
            fails: false,
            is_a_review: false,
            is_a_result: true,
        })
    }
}

fn fails(pr: &PrDetail) -> bool {
    pr.is_open() && pr.checks_state() == Checks::Failing
}

pub(crate) fn hears(
    pr: &PrDetail,
    is_current: bool,
    its: Option<ItsPullRequest>,
    summary: &Summary,
) -> Decided {
    let its = its.filter(|its| its.known.is_the_same_as(pr));
    let known = its.as_ref().map(|its| &its.known);
    let shows_it = summary.pr.as_ref() == Some(&pr.short());
    if shows_it && known == Some(pr) {
        return Decided::default();
    }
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
    let failed = known.failed_checks().join(", ");
    Decided {
        asks_you: Some(format!("Checks still fail on #{}: {failed}.", known.number)),
        its: Some(ItsPullRequest {
            failure_told: Some(known.head.clone()),
            known,
        }),
        ..Decided::default()
    }
}

pub fn gave_up(summary: &Summary) -> bool {
    let now = summary.now();
    let is_failing = |pr: &PullRequest| {
        pr.checks == Checks::Failing && matches!(pr.state, PrState::Draft | PrState::Open)
    };
    now.doing == Doing::Over && !now.failed && summary.pr.as_ref().is_some_and(is_failing)
}

impl ItsPullRequest {
    pub fn has_been_given_up(&self, summary: &Summary, hold: &Hold) -> bool {
        let is_told = self.failure_told.as_ref() == Some(&self.known.head);
        fails(&self.known) && !is_told && hold.why().is_none() && gave_up(summary)
    }
}
