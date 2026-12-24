use crate::{
    Approval, Hold, ItsPullRequest, Over, PrNews,
    approval::now_told,
    pull_request::{hears, is_about, waits_for},
    waits::{Looked, Others, Unheard, over, over_for_its},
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
    PullRequests(Vec<Seen>),
    Others { waits: Vec<WaitId>, are: Others },
    Built { at_ms: u64, is: Box<Built> },
    GitHubIsOff,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub pr: Box<PrDetail>,
    pub outdated: Option<String>,
    pub looked: Option<Looked>,
}

impl Seen {
    fn covers(&self, older: &Self) -> bool {
        let has_looked = match (&self.looked, &older.looked) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(its), Some(older)) => older.waits.iter().all(|wait| its.waits.contains(wait)),
        };
        has_looked && self.pr.is_the_same_as(&older.pr)
    }

    fn says_checks_are_current(&self) -> bool {
        self.outdated.as_ref() != Some(&self.pr.head)
    }
}

impl Fact {
    pub fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::PullRequests(newer), Self::PullRequests(older)) => older
                .iter()
                .all(|older| newer.iter().any(|newer| newer.covers(older))),
            (Self::Others { .. }, Self::Others { .. }) | (Self::GitHubIsOff, Self::GitHubIsOff) => {
                true
            }
            (Self::Built { is, .. }, Self::Built { is: older, .. }) => {
                is.of == older.of && (is.is_over(true) || !older.is_over(true))
            }
            _ => false,
        }
    }
}

pub struct Known<'a> {
    pub summary: &'a Summary,
    pub hold: &'a Hold,
    pub waits: &'a [Wait],
    pub its: Vec<ItsPullRequest>,
    pub approvals: &'a [Approval],
    pub unheard: Vec<Unheard>,
    pub now_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub news: PrNews,
    pub shown_by: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Decided {
    pub events: Vec<EventKind>,
    pub its: Vec<ItsPullRequest>,
    pub over: Vec<Over>,
    pub approvals: Option<Vec<Approval>>,
    pub news: Vec<Told>,
    pub asks_you: Option<String>,
}

impl Decided {
    fn asks(&mut self, because: String) {
        self.asks_you = Some(match self.asks_you.take() {
            Some(before) => format!("{before} {because}"),
            None => because,
        });
    }

    fn hears_of(&mut self, seen: &Seen, thread: &Known<'_>) {
        let its = thread.its.iter();
        let its = its.clone().find(|its| its.known.is_the_same_as(&seen.pr));
        let is_current = seen.says_checks_are_current();
        let mut heard = hears(&seen.pr, is_current, its.cloned(), thread.summary);
        if seen.looked.is_some() && is_current && thread.waits.is_empty() {
            heard.gives_up(its, thread.summary, thread.hold);
        }
        let over = self.ends_waits_for(
            &seen.pr,
            is_current,
            seen.looked.as_ref(),
            heard.news.as_ref(),
            thread,
        );
        let ends =
            |is_it: fn(&Awaited) -> bool| over.as_ref().is_some_and(|over| over.tells(is_it));
        if ends(|what| matches!(what, Awaited::Review { .. })) {
            heard.asks_you = None;
            heard.news = None;
        }
        if ends(|what| matches!(what, Awaited::Checks { .. })) {
            heard.news = None;
        }
        let shown_by = self.events.len();
        self.news
            .extend(heard.news.map(|news| Told { news, shown_by }));
        self.events.extend(heard.events);
        self.its.extend(heard.its);
        self.over.extend(over);
        if let Some(because) = heard.asks_you {
            self.asks(because);
        }
    }

    fn ends_waits_for(
        &self,
        pr: &PrDetail,
        is_current: bool,
        looked: Option<&Looked>,
        news: Option<&PrNews>,
        thread: &Known<'_>,
    ) -> Option<Over> {
        let (summary, short) = (thread.summary, pr.short());
        let is_leading = summary
            .pr
            .as_ref()
            .is_none_or(|its| its.is_the_same_as(&short));
        let is_its = |of: &PrNews| match &of.pr {
            Some(of) => is_about(of, &short, summary),
            None => is_leading,
        };
        let is_over = |wait: &Wait| self.over.iter().any(|over| over.waits.contains(wait));
        let waits = thread.waits.iter();
        let waits = waits.filter(|wait| waits_for(&wait.what, &short, summary) && !is_over(wait));
        let unheard = thread.unheard.iter();
        let unheard = unheard.filter_map(|item| Some((item.id.clone(), item.of_its_own(is_its)?)));
        let unheard = unheard.chain(news.map(|news| (None, vec![news.clone()])));
        over_for_its(waits, unheard.collect(), pr, is_current, looked)
    }
}

pub fn decides(thread: Known<'_>, fact: Option<&Fact>) -> Decided {
    let mut decided = Decided::default();
    let seen = match fact {
        Some(Fact::PullRequests(seen)) => seen.as_slice(),
        _ => &[],
    };
    for seen in seen {
        decided.hears_of(seen, &thread);
    }
    let was_seen = |its: &&ItsPullRequest| {
        let mut seen = seen.iter();
        seen.any(|seen| seen.pr.is_the_same_as(&its.known))
    };
    for its in thread.its.iter().filter(|its| !was_seen(its)) {
        let over = decided.ends_waits_for(&its.known, false, None, None, &thread);
        decided.over.extend(over);
    }
    let is_over = |wait: &&Wait| !decided.over.iter().any(|over| over.waits.contains(wait));
    let left: Vec<_> = thread.waits.iter().filter(is_over).collect();
    let rest = over(&left, thread.unheard, thread.approvals, fact, thread.now_ms);
    decided.over.extend(rest);
    if let Some(Fact::Built { is, .. }) = fact
        && thread
            .waits
            .iter()
            .any(|wait| wait.what.is_the_build(&is.of))
    {
        decided.approvals = now_told(thread.approvals, is);
    }
    decided
}

#[cfg(test)]
mod tests;
