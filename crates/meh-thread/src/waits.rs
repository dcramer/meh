use crate::{
    Approval, Fact, PrNews, SeenPr, approval::needs_another,
    pull_request::has_ended_without_failures,
};
use meh_proto::{
    event::{Awaited, Checks, EventKind, Wait, WaitEnd},
    id::{ThreadId, WaitId},
    thread::{Mark, Summary, WaitsForYou},
    words,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MOST_WAITS: usize = 8;
const NO_CHECKS_MS: u64 = 90_000;
const TELL_THEM: &str = "Only the person may approve it: tell them now, with the link. If you wait \
for it again, you hear what comes next.";

pub type Others = BTreeMap<ThreadId, Other>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Other {
    Deleted,
    There {
        title: String,
        line: u64,
        goes_on: bool,
        needs_you: bool,
        is: String,
    },
}

impl Other {
    pub fn there(summary: &Summary, is: String) -> Self {
        let goes_on = summary.goes_on_by_itself();
        let waits_for_you = summary.waits_for_you;
        let needs_you = summary.mark() == Mark::NeedsYou
            || (summary.pause().is_some() && !goes_on)
            || waits_for_you.is_some_and(WaitsForYou::needs_a_person);
        Self::There {
            title: summary.title.clone(),
            line: summary.seq,
            goes_on,
            needs_you,
            is,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Seen {
    pub line: u64,
    pub needs_you: bool,
}

impl Seen {
    pub const DELETED: Self = Self {
        line: u64::MAX,
        needs_you: true,
    };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unheard {
    pub id: Option<String>,
    pub ends_a_wait: bool,
    pub is: News,
}

impl Unheard {
    pub fn is_a_try(&self) -> bool {
        match &self.is {
            News::ItsPullRequest(news) => {
                !self.ends_a_wait && news.iter().any(|news| news.is_a_try)
            }
            News::Another { .. } => false,
        }
    }

    pub(crate) fn of_its_own(&self, is_it: impl Fn(&PrNews) -> bool) -> Option<Vec<PrNews>> {
        match &self.is {
            News::ItsPullRequest(news) if news.iter().all(is_it) => Some(news.clone()),
            News::ItsPullRequest(_) | News::Another { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Looked {
    pub at_ms: u64,
    pub waits: Vec<WaitId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    ItsPullRequest(Vec<PrNews>),
    Another {
        thread: ThreadId,
        line: Option<u64>,
        needs_you: bool,
        was_stopped: bool,
        words: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Over {
    pub waits: Vec<Wait>,
    pub end: WaitEnd,
    pub note: String,
    pub detail: String,
    pub covers: BTreeMap<ThreadId, Seen>,
    pub takes_in: Vec<String>,
    pub news: Vec<PrNews>,
}

impl Over {
    fn happened(waits: Vec<Wait>, note: String, detail: &str) -> Self {
        let texts: Vec<_> = waits.iter().map(|wait| wait.text.clone()).collect();
        Self {
            detail: format!("You were waiting for {}.\n{detail}", words::all(&texts)),
            waits,
            end: WaitEnd::Happened,
            note,
            covers: BTreeMap::new(),
            takes_in: vec![],
            news: vec![],
        }
    }

    pub(crate) fn says(wait: &Wait, news: PrNews) -> Self {
        let (note, words) = (news.news.clone(), news.words());
        Self {
            news: vec![news],
            ..Self::happened(vec![wait.clone()], note, &words)
        }
    }

    pub(crate) fn also_says(&mut self, news: PrNews) {
        if self.news.iter().any(PrNews::is_for_the_agent) {
            return;
        }
        self.note = format!("{} {}", self.note, news.news);
        self.detail = format!("{}\n{}", self.detail, news.words());
        self.news.push(news);
    }

    pub(crate) fn tells(&self, is_it: fn(&Awaited) -> bool) -> bool {
        self.end == WaitEnd::Happened && self.waits.iter().any(|wait| is_it(&wait.what))
    }
}

pub fn begins(waits: &[Wait], new: Wait) -> Option<(Vec<Wait>, Vec<EventKind>)> {
    let is_replaced = |old: &Wait| old.what.is_same_as(&new.what);
    let (replaced, mut now): (Vec<_>, Vec<_>) = waits.iter().cloned().partition(is_replaced);
    if now.len() >= MOST_WAITS {
        return None;
    }
    let over = replaced.into_iter().map(|old| EventKind::WaitOver {
        id: old.id,
        end: WaitEnd::Cancelled,
        note: String::new(),
    });
    now.push(new.clone());
    let events = [EventKind::Waiting(new)].into_iter().chain(over);
    Some((now, events.collect()))
}

pub fn look_again_at(waits: &[Wait]) -> Option<u64> {
    waits.iter().map(|wait| wait.until_ms).min()
}

pub(crate) fn over(
    waits: &[&Wait],
    mut unheard: Vec<Unheard>,
    approvals: &[Approval],
    fact: Option<&Fact>,
    now_ms: u64,
) -> Vec<Over> {
    let others = |wait: &Wait| match fact {
        Some(Fact::Others { waits, are }) if waits.contains(&wait.id) => Some(are),
        _ => None,
    };
    let all = unheard.clone();
    let ends = waits.iter().filter_map(|wait| {
        others(wait)
            .and_then(|others| about(wait, others, &all, &mut unheard))
            .or_else(|| has_been_built(wait, approvals, fact?))
            .or_else(|| cant_be_seen(wait, fact?))
            .or_else(|| its_time_is_up(wait, now_ms))
    });
    ends.collect()
}

fn has_waited(since_ms: u64, looked_ms: u64) -> bool {
    looked_ms >= since_ms + NO_CHECKS_MS
}

fn has_been_built(wait: &Wait, approvals: &[Approval], fact: &Fact) -> Option<Over> {
    let Fact::Built { at_ms, is } = fact else {
        return None;
    };
    if !wait.what.is_the_build(&is.of) {
        return None;
    }
    let detail = if needs_another(approvals, is) {
        format!("{} {TELL_THEM}", is.says_where())
    } else if is.is_over(has_waited(wait.id.created_ms(), *at_ms)) {
        is.says_where()
    } else {
        return None;
    };
    Some(Over::happened(vec![wait.clone()], is.says(), &detail))
}

fn cant_be_seen(wait: &Wait, fact: &Fact) -> Option<Over> {
    if *fact != Fact::GitHubIsOff || !wait.what.is_on_github() {
        return None;
    }
    let what = &wait.text;
    Some(Over {
        end: WaitEnd::Cancelled,
        note: format!("GitHub was removed, so it stopped waiting for {what}."),
        detail: format!(
            "You were waiting for {what}. The wait is over, since GitHub was removed from meh. \
             It can't see or open pull requests until the person adds it again."
        ),
        ..Over::happened(vec![wait.clone()], String::new(), "")
    })
}

fn its_time_is_up(wait: &Wait, now_ms: u64) -> Option<Over> {
    if now_ms < wait.until_ms {
        return None;
    }
    let what = &wait.text;
    if wait.what == Awaited::Time {
        let lasted = wait.lasts();
        let mut letters = lasted.chars();
        let first = letters.next().map(|first| first.to_ascii_uppercase());
        let passed: String = first.into_iter().chain(letters).collect();
        let passed = format!("{passed} passed.");
        let detail = match wait.reason() {
            None => passed.clone(),
            Some(_) => format!("{passed} Look whether it has happened."),
        };
        return Some(Over::happened(vec![wait.clone()], passed, &detail));
    }
    Some(Over {
        end: WaitEnd::TooLate,
        note: format!("Still nothing from {what}, so it stopped waiting."),
        detail: format!(
            "You were waiting for {what}. It took longer than you allowed, so the wait is over. \
             Decide whether to wait again."
        ),
        ..Over::happened(vec![wait.clone()], String::new(), "")
    })
}

pub(crate) fn over_for_its<'a>(
    waits: impl Iterator<Item = &'a Wait>,
    unheard: Vec<(Option<String>, Vec<PrNews>)>,
    seen: &SeenPr,
    is_settled: bool,
) -> Option<Over> {
    let (pr, is_current) = (&*seen.pr, seen.says_checks_are_current());
    let (ids, news): (Vec<_>, Vec<_>) = unheard.into_iter().unzip();
    let mut news = news.concat();
    let is_reviewed = news.iter().any(|news| news.is_a_review);
    let has_a_result = news
        .iter()
        .any(|news| news.is_a_result || news.is_for_the_agent());
    let checks = pr.checks_state();
    let has_none = is_current && pr.is_open() && checks == Checks::None;
    let cannot_run = has_none && pr.has_conflicts();
    let is_new_trouble = seen.at_ms.is_some() && !is_settled;
    let has_failed = pr.has_failed() && is_settled;
    let has_results = is_current && (has_failed || has_ended_without_failures(pr));
    let is_over = |wait: &&Wait| {
        let looked = seen
            .looked
            .as_ref()
            .filter(|looked| looked.waits.contains(&wait.id));
        let was_looked_for = looked.is_some();
        let is_new = was_looked_for || has_a_result;
        let has_ended = is_new && !pr.is_open();
        let never_come = looked.is_some_and(|it| has_waited(wait.id.created_ms(), it.at_ms));
        match wait.what {
            Awaited::Checks { .. } => {
                let is_stuck = cannot_run && (is_new || is_new_trouble);
                has_ended || (is_new && has_results) || is_stuck || (has_none && never_come)
            }
            Awaited::Review { .. } => has_ended || is_reviewed,
            Awaited::Threads { .. } | Awaited::Build { .. } | Awaited::Time | Awaited::Unknown => {
                false
            }
        }
    };
    let ended: Vec<_> = waits.filter(is_over).cloned().collect();
    if ended.is_empty() {
        return None;
    }
    let is_for_checks = |wait: &Wait| matches!(wait.what, Awaited::Checks { .. });
    let is_for_a_result = !is_reviewed || ended.iter().any(is_for_checks);
    let is_told = match has_none {
        true => news.iter().any(|news| news.conflicts),
        false => has_a_result,
    };
    let result = PrNews::result_of(pr);
    if is_for_a_result && !is_told && news.iter().all(|told| told.news != result.news) {
        news.push(result);
    }
    let notes: Vec<_> = news.iter().map(|news| news.news.as_str()).collect();
    let words: Vec<_> = news.iter().map(PrNews::words).collect();
    let over = Over::happened(ended, notes.join(" "), &words.join("\n"));
    Some(Over {
        takes_in: ids.into_iter().flatten().collect(),
        news,
        ..over
    })
}

pub fn would_end(waits: &[Wait], others: &Others, unheard: &[Unheard]) -> bool {
    let mut waits = waits.iter();
    waits.any(|wait| ends_with(wait, others, unheard).is_some())
}

fn ends_with(wait: &Wait, others: &Others, unheard: &[Unheard]) -> Option<Others> {
    let Awaited::Threads { threads } = &wait.what else {
        return None;
    };
    let its = threads.iter();
    let its = its.map(|id| Some((*id, others.get(id)?.clone())));
    let mut its: Others = its.collect::<Option<_>>()?;
    let mut asked = BTreeMap::new();
    for item in unheard {
        if let News::Another {
            thread, needs_you, ..
        } = &item.is
        {
            asked.insert(*thread, *needs_you);
        }
    }
    for (thread, other) in &mut its {
        if let Other::There {
            goes_on: false,
            needs_you,
            ..
        } = other
        {
            *needs_you |= asked.get(thread) == Some(&true);
        }
    }
    let goes_on = |other: &Other| matches!(other, Other::There { goes_on: true, .. });
    let needs_you = |other: &Other| match other {
        Other::Deleted => true,
        Other::There { needs_you, .. } => *needs_you,
    };
    let is_over = its.values().any(needs_you) || !its.values().any(goes_on);
    is_over.then_some(its)
}

fn about(
    wait: &Wait,
    others: &Others,
    all: &[Unheard],
    unheard: &mut Vec<Unheard>,
) -> Option<Over> {
    let its = ends_with(wait, others, all)?;
    let is_deleted = its.values().any(|other| *other == Other::Deleted);
    let mut covers = BTreeMap::new();
    let (mut lines, mut needs) = (vec![], None);
    for (id, other) in &its {
        match other {
            Other::Deleted => {
                covers.insert(*id, Seen::DELETED);
            }
            Other::There { .. } if is_deleted => {}
            Other::There {
                title,
                line,
                goes_on,
                needs_you,
                is,
            } => {
                lines.push(is.clone());
                needs = needs.or(needs_you.then_some(title));
                if !goes_on {
                    let (line, needs_you) = (*line, *needs_you);
                    covers.insert(*id, Seen { line, needs_you });
                }
            }
        }
    }
    let what = &wait.text;
    let note = match needs {
        _ if is_deleted => {
            let gone = format!("{what} can't be waited for: it was deleted.");
            lines.push(gone.clone());
            gone
        }
        Some(title) => format!("\"{title}\" needs you."),
        None if its.len() == 1 => format!("{what} is finished."),
        None => format!("{what} are finished."),
    };
    let mut over = Over::happened(vec![wait.clone()], note, &lines.join("\n"));
    over.covers = covers;
    unheard.retain(|item| !over.takes(item));
    Some(over)
}

impl Over {
    fn takes(&mut self, item: &Unheard) -> bool {
        let News::Another {
            thread,
            line,
            was_stopped,
            words,
            ..
        } = &item.is
        else {
            return false;
        };
        let Some(seen) = self.covers.get(thread) else {
            return false;
        };
        if line.is_some_and(|line| line > seen.line) {
            return false;
        }
        self.takes_in.extend(item.id.clone());
        if *seen != Seen::DELETED || !was_stopped {
            self.detail.push('\n');
            self.detail.push_str(words);
        }
        true
    }
}
