use crate::{
    Approval, Hold, ItsPullRequest, MOST_TRIES, Over, PrNews, RetryCounts,
    approval::now_told,
    pull_request::{Report, UnheardReport, hears, is_about, waits_for, what_is_left},
    waits::{Looked, Others, Unheard, over, over_for_its},
};
use meh_proto::{
    ci_watch::BuildStatus,
    event::{Awaited, EventKind, EventOutcome, PullRequest, Wait},
    id::{ThreadId, WaitId},
    pr::PrDetail,
    thread::Summary,
};

#[derive(Clone, Debug, PartialEq)]
pub enum ExternalUpdate {
    PullRequests(Vec<PrSnapshot>),
    Others { waits: Vec<WaitId>, are: Others },
    Built { at_ms: u64, is: Box<BuildStatus> },
    GitHubIsOff,
    EventHappened { wait: WaitId, outcome: EventOutcome },
    AutoFixIsOff,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PrSnapshot {
    pub pr: Box<PrDetail>,
    pub outdated: Option<String>,
    pub at_ms: Option<u64>,
    pub looked: Option<Looked>,
}

impl PrSnapshot {
    fn covers(&self, older: &Self) -> bool {
        let has_looked = match (&self.looked, &older.looked) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(its), Some(older)) => older.waits.iter().all(|wait| its.waits.contains(wait)),
        };
        has_looked && self.pr.is_the_same_as(&older.pr)
    }

    pub(crate) fn says_checks_are_current(&self) -> bool {
        self.outdated.as_ref() != Some(&self.pr.head)
    }
}

impl ExternalUpdate {
    pub fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::PullRequests(newer), Self::PullRequests(older)) => older
                .iter()
                .all(|older| newer.iter().any(|newer| newer.covers(older))),
            (Self::Others { .. }, Self::Others { .. })
            | (Self::GitHubIsOff, Self::GitHubIsOff)
            | (Self::AutoFixIsOff, Self::AutoFixIsOff) => true,
            (Self::Built { is, .. }, Self::Built { is: older, .. }) => {
                is.of == older.of && (is.is_over(true) || !older.is_over(true))
            }
            _ => false,
        }
    }
}

pub struct ThreadContext<'a> {
    pub thread: ThreadId,
    pub summary: &'a Summary,
    pub hold: &'a Hold,
    pub waits: &'a [Wait],
    pub its: Vec<ItsPullRequest>,
    pub approvals: &'a [Approval],
    pub fixes_itself: bool,
    pub tries: &'a RetryCounts,
    pub unheard: Vec<Unheard>,
    pub now_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrNotification {
    pub news: PrNews,
    pub shown_by: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct ReconcileResult {
    pub events: Vec<EventKind>,
    pub its: Vec<ItsPullRequest>,
    pub over: Vec<Over>,
    pub approvals: Option<Vec<Approval>>,
    pub news: Vec<PrNotification>,
    pub withdraws: Vec<String>,
    pub only_go_along: Vec<String>,
    pub tries: Option<RetryCounts>,
    pub asks_you: Option<String>,
}

impl ReconcileResult {
    fn asks(&mut self, because: String) {
        self.asks_you = Some(match self.asks_you.take() {
            Some(before) => format!("{before} {because}"),
            None => because,
        });
    }

    fn hears_of(&mut self, seen: &PrSnapshot, thread: &ThreadContext<'_>) {
        let (pr, short) = (&*seen.pr, seen.pr.short());
        let its = thread.its.iter().find(|its| its.known.is_the_same_as(pr));
        let unheard = thread.unheard_report_of(&short);
        let mut heard = hears(
            seen,
            its,
            unheard.as_ref(),
            thread.fixes_itself,
            thread.summary,
        );
        if let Some(its) = unheard.filter(|_| heard.takes_back) {
            self.withdraws.push(its.id);
            if its.is_a_try {
                self.tries(thread, pr, |tries| tries.saturating_sub(1));
            }
        }
        let awaits_checks = thread.waits.iter().any(|wait| {
            matches!(wait.what, Awaited::Checks { .. })
                && waits_for(&wait.what, &short, thread.summary)
        });
        let may_tell = heard.is_settled
            && (!thread.summary.now().is_in_a_turn() || (awaits_checks && pr.has_failed()));
        let is_to_fix = thread.fixes_itself && heard.its.has_more_to_fix();
        let untold = heard.its.whats_untold();
        let mut report = may_tell.then(|| heard.its.reports()).flatten();
        let news = heard.news.iter();
        let news = news.chain(report.as_ref().map(|report| &report.news));
        let mut over = self.ends_waits_for(seen, heard.is_settled, news.cloned().collect(), thread);
        let is_for_checks = |what: &Awaited| matches!(what, Awaited::Checks { .. });
        let its_checks = over.as_mut().filter(|over| over.tells(is_for_checks));
        if let Some((over, untold)) = its_checks.zip(untold) {
            over.also_says(untold);
        }
        let ends =
            |is_it: fn(&Awaited) -> bool| over.as_ref().is_some_and(|over| over.tells(is_it));
        let shown_by = self.events.len();
        self.events.extend(heard.events);
        if ends(|what| matches!(what, Awaited::Review { .. })) {
            heard.asks_you = None;
        }
        if ends(is_for_checks) {
            heard.its.is_told_of_it();
        }
        if ends(|what| matches!(what, Awaited::Checks { .. } | Awaited::Review { .. })) {
            heard.news = None;
            self.events.extend(report.take().map(|report| report.event));
        }
        self.news
            .extend(heard.news.map(|news| PrNotification { news, shown_by }));
        let is_new = report.is_some();
        let is_a_try = is_new
            && is_to_fix
            && self.tries_of(thread, pr) < MOST_TRIES
            && self.tries(thread, pr, |tries| tries + 1);
        let says = report.as_ref().map(|report| report.news.news.clone());
        if let Some(Report { event, news }) = report {
            let shown_by = self.events.len();
            self.events.push(event);
            let news = PrNews { is_a_try, ..news };
            self.news.push(PrNotification { news, shown_by });
        }
        let has_looked = seen.looked.is_some() && seen.says_checks_are_current();
        let is_left = is_new || (has_looked && thread.waits.is_empty());
        if is_left && !is_a_try && heard.its.gives_up(is_new, thread.summary, thread.hold) {
            let left = || what_is_left(pr, self.tries_of(thread, pr));
            heard
                .asks_you
                .get_or_insert_with(|| says.unwrap_or_else(left));
        }
        if its != Some(&heard.its) {
            self.its.push(heard.its);
        }
        self.over.extend(over);
        if let Some(because) = heard.asks_you {
            self.asks(because);
        }
    }

    fn starts_no_fix(&mut self, thread: &ThreadContext<'_>) {
        for item in thread.unheard.iter().filter(|item| item.is_a_try()) {
            self.only_go_along.push(item.id.clone());
            let is_about = |its: &&ItsPullRequest| {
                let short = its.known.short();
                item.of_its_own(|news| thread.is_its(news, &short))
                    .is_some()
            };
            if let Some(its) = thread.its.iter().find(is_about) {
                self.tries(thread, &its.known, |tries| tries.saturating_sub(1));
            }
        }
    }

    fn tries_of(&self, thread: &ThreadContext<'_>, pr: &PrDetail) -> u32 {
        let tries = self.tries.as_ref().unwrap_or(thread.tries);
        tries.get(&*pr.lasting_name()).copied().unwrap_or_default()
    }

    fn tries(&mut self, thread: &ThreadContext<'_>, pr: &PrDetail, now: fn(u32) -> u32) -> bool {
        let tries = self.tries.get_or_insert_with(|| thread.tries.clone());
        let its = tries.entry(pr.lasting_name().into_owned()).or_default();
        *its = now(*its);
        true
    }

    fn ends_waits_for(
        &self,
        seen: &PrSnapshot,
        is_settled: bool,
        news: Vec<PrNews>,
        thread: &ThreadContext<'_>,
    ) -> Option<Over> {
        let (summary, short) = (thread.summary, seen.pr.short());
        let is_over = |wait: &Wait| self.over.iter().any(|over| over.waits.contains(wait));
        let waits = thread.waits.iter();
        let waits = waits.filter(|wait| waits_for(&wait.what, &short, summary) && !is_over(wait));
        let unheard = thread.unheard.iter();
        let unheard = unheard.filter(|item| !self.withdraws.contains(&item.id));
        let unheard = unheard.filter_map(|item| {
            let its = item.of_its_own(|news| thread.is_its(news, &short))?;
            Some((Some(item.id.clone()), its))
        });
        let unheard = unheard.chain(news.into_iter().map(|news| (None, vec![news])));
        over_for_its(waits, unheard.collect(), seen, is_settled)
    }

    fn says_what_failed_by_then(&mut self, thread: &ThreadContext<'_>) {
        let waits = thread.waits.iter();
        let waits = waits.filter(|wait| {
            matches!(wait.what, Awaited::Checks { .. }) && thread.now_ms >= wait.until_ms
        });
        for wait in waits {
            if self.over.iter().any(|over| over.waits.contains(wait)) {
                continue;
            }
            let newer = |its: &&ItsPullRequest| {
                let mut newer = self.its.iter();
                newer.all(|newer| !newer.known.is_the_same_as(&its.known))
            };
            let all = self.its.iter().chain(thread.its.iter().filter(newer));
            let mut all =
                all.filter(|its| waits_for(&wait.what, &its.known.short(), thread.summary));
            let found = all.find_map(|its| Some((its.clone(), its.failed_so_far()?)));
            let Some((mut its, news)) = found else {
                continue;
            };
            its.is_told_of_it();
            self.over.push(Over::says(wait, news));
            self.its
                .retain(|older| !older.known.is_the_same_as(&its.known));
            self.its.push(its);
        }
    }
}

impl ThreadContext<'_> {
    fn is_its(&self, news: &PrNews, pr: &PullRequest) -> bool {
        match &news.pr {
            Some(of) => is_about(of, pr, self.summary),
            None => {
                let leading = self.summary.pr.as_ref();
                leading.is_none_or(|its| its.is_the_same_as(pr))
            }
        }
    }

    fn unheard_report_of(&self, pr: &PullRequest) -> Option<UnheardReport> {
        let mut unheard = self.unheard.iter().filter(|item| !item.ends_a_wait);
        unheard.find_map(|item| {
            let its = item.of_its_own(|news| news.is_for_the_agent() && self.is_its(news, pr))?;
            Some(UnheardReport {
                id: item.id.clone(),
                is_a_try: self.fixes_itself && its.iter().any(|news| news.is_a_try),
            })
        })
    }
}

pub fn reconcile(thread: ThreadContext<'_>, fact: Option<&ExternalUpdate>) -> ReconcileResult {
    let mut decided = ReconcileResult::default();
    let seen = match fact {
        Some(ExternalUpdate::PullRequests(seen)) => seen.as_slice(),
        _ => &[],
    };
    if !thread.fixes_itself {
        decided.starts_no_fix(&thread);
    }
    for seen in seen {
        decided.hears_of(seen, &thread);
    }
    let was_seen = |its: &&ItsPullRequest| {
        let mut seen = seen.iter();
        seen.any(|seen| seen.pr.is_the_same_as(&its.known))
    };
    for its in thread.its.iter().filter(|its| !was_seen(its)) {
        let seen = PrSnapshot {
            pr: Box::new(its.known.clone()),
            outdated: Some(its.known.head.clone()),
            at_ms: None,
            looked: None,
        };
        let over = decided.ends_waits_for(&seen, false, vec![], &thread);
        decided.over.extend(over);
    }
    decided.says_what_failed_by_then(&thread);
    let is_over = |wait: &&Wait| !decided.over.iter().any(|over| over.waits.contains(wait));
    let left: Vec<_> = thread.waits.iter().filter(is_over).collect();
    let rest = over(
        thread.thread,
        &left,
        thread.unheard,
        thread.approvals,
        fact,
        thread.now_ms,
    );
    decided.over.extend(rest);
    if let Some(ExternalUpdate::Built { is, .. }) = fact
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
