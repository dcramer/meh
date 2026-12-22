use crate::{
    Hold, ItsPullRequest, Over, PrNews,
    pull_request::{gives_up, hears},
    waits::{Others, Unheard, over},
};
use meh_proto::{
    event::{Awaited, EventKind, Wait},
    id::WaitId,
    pr::PrDetail,
    thread::Summary,
    watched::Built,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    PullRequest {
        pr: Box<PrDetail>,
        outdated: Option<String>,
    },
    Looked {
        at_ms: u64,
        waits: Vec<WaitId>,
        outdated: Option<String>,
    },
    Others {
        waits: Vec<WaitId>,
        are: Others,
    },
    Built {
        at_ms: u64,
        is: Box<Built>,
    },
    GitHubIsOff,
}

impl Fact {
    pub fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::PullRequest { .. }, Self::PullRequest { .. })
            | (Self::Others { .. }, Self::Others { .. })
            | (Self::GitHubIsOff, Self::GitHubIsOff) => true,
            (Self::Built { is, .. }, Self::Built { is: older, .. }) => is.of == older.of,
            (Self::Looked { waits, .. }, Self::Looked { waits: older, .. }) => {
                older.iter().all(|wait| waits.contains(wait))
            }
            _ => false,
        }
    }

    fn says_checks_are_current(&self, known: Option<&PrDetail>) -> bool {
        let (outdated, pr) = match self {
            Self::PullRequest { pr, outdated } => (outdated, Some(&**pr)),
            Self::Looked { outdated, .. } => (outdated, known),
            Self::Others { .. } | Self::Built { .. } | Self::GitHubIsOff => return false,
        };
        pr.is_some_and(|pr| outdated.as_ref() != Some(&pr.head))
    }
}

pub struct Known<'a> {
    pub summary: &'a Summary,
    pub hold: &'a Hold,
    pub waits: &'a [Wait],
    pub its: Option<ItsPullRequest>,
    pub unheard: Vec<Unheard>,
    pub now_ms: u64,
}

#[derive(Debug, Default, PartialEq)]
pub struct Decided {
    pub events: Vec<EventKind>,
    pub its: Option<ItsPullRequest>,
    pub over: Vec<Over>,
    pub news: Option<PrNews>,
    pub asks_you: Option<String>,
}

pub fn decides(thread: Known<'_>, fact: Option<&Fact>) -> Decided {
    let Known {
        summary,
        hold,
        waits,
        its,
        mut unheard,
        now_ms,
    } = thread;
    let known = its.as_ref().map(|its| its.known.clone());
    let is_current = fact.is_some_and(|fact| fact.says_checks_are_current(known.as_ref()));
    let mut decided = match fact {
        Some(Fact::PullRequest { pr, .. }) => hears(pr, is_current, its, summary),
        Some(Fact::Looked { .. }) if is_current && waits.is_empty() => gives_up(its, summary, hold),
        Some(
            Fact::Looked { .. } | Fact::Others { .. } | Fact::Built { .. } | Fact::GitHubIsOff,
        )
        | None => Decided::default(),
    };
    unheard.extend(decided.news.clone().map(Unheard::just_now));
    let known = decided
        .its
        .as_ref()
        .map(|its| &its.known)
        .or(known.as_ref());
    decided.over = over(waits, unheard, known, is_current, fact, now_ms);
    let ends = |what| decided.over.iter().any(|over| over.tells(what));
    if ends(&Awaited::Review) {
        decided.asks_you = None;
        decided.news = None;
    }
    if ends(&Awaited::Checks) {
        decided.news = None;
    }
    decided
}

#[cfg(test)]
mod tests;
