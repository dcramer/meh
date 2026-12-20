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
};

#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    PullRequest(Box<PrDetail>),
    Looked {
        waits: Vec<WaitId>,
        pushed: Option<String>,
    },
    Others {
        waits: Vec<WaitId>,
        are: Others,
    },
}

impl Fact {
    pub fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::PullRequest(_), Self::PullRequest(_))
            | (Self::Others { .. }, Self::Others { .. }) => true,
            (Self::Looked { waits, .. }, Self::Looked { waits: older, .. }) => {
                older.iter().all(|wait| waits.contains(wait))
            }
            _ => false,
        }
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
    let mut decided = match fact {
        Some(Fact::PullRequest(pr)) => hears(pr, its, summary),
        Some(Fact::Looked { pushed, .. }) => gives_up(its, pushed.as_deref(), summary, hold),
        Some(Fact::Others { .. }) | None => Decided::default(),
    };
    unheard.extend(decided.news.clone().map(Unheard::just_now));
    let known = decided
        .its
        .as_ref()
        .map(|its| &its.known)
        .or(known.as_ref());
    decided.over = over(waits, unheard, known, fact, now_ms);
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
