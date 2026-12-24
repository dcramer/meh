use meh_proto::pr::{CheckState, Mergeable, PrDetail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const QUIET_MS: u64 = 3 * 60_000;
const LONGEST_MS: u64 = 30 * 60_000;
pub const MOST_TRIES: u32 = 3;

pub fn was_set_back(at_ms: u64, last_ms: u64) -> bool {
    at_ms + QUIET_MS < last_ms
}

pub type Tries = BTreeMap<String, u32>;

pub fn tries_of(pr: &PrDetail) -> &str {
    if pr.node.is_empty() {
        &pr.url
    } else {
        &pr.node
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    head: String,
    failed: BTreeMap<String, u32>,
    conflicts: bool,
    was_dropped: bool,
}

impl Problem {
    pub fn of(pr: &PrDetail) -> Self {
        let mut failed = BTreeMap::new();
        if pr.has_failed() {
            for name in pr.failed_checks() {
                *failed.entry(name.to_owned()).or_default() += 1;
            }
        }
        Self {
            head: pr.head.clone(),
            failed,
            conflicts: pr.has_conflicts(),
            was_dropped: pr.is_dropped(),
        }
    }

    pub fn is_any(&self) -> bool {
        !self.failed.is_empty() || self.conflicts || self.was_dropped
    }

    fn is_in(&self, told: &Self) -> bool {
        let failed_then = |(name, times)| told.failed.get(name).is_some_and(|then| times <= then);
        let is_no_more = self.failed.iter().all(failed_then)
            && self.conflicts <= told.conflicts
            && self.was_dropped <= told.was_dropped;
        !self.is_any() || (self.is_of_the_commit_of(told) && is_no_more)
    }

    fn is_of_the_commit_of(&self, told: &Self) -> bool {
        self.head == told.head || told.head.is_empty()
    }

    fn adds(&mut self, now: &Self) {
        if !now.is_of_the_commit_of(self) {
            *self = Self::default();
        }
        self.head.clone_from(&now.head);
        self.conflicts |= now.conflicts;
        self.was_dropped |= now.was_dropped;
        for (name, times) in &now.failed {
            let then = self.failed.entry(name.clone()).or_default();
            *then = (*then).max(*times);
        }
    }

    fn forgets_whats_over(&mut self, pr: &PrDetail) {
        self.conflicts &= pr.has_conflicts() || pr.mergeable == Mergeable::Unknown;
        self.was_dropped &= pr.is_dropped();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Unsettled {
    since_ms: u64,
    changed_ms: u64,
    left_to_you: Problem,
}

impl Unsettled {
    fn since(at_ms: u64) -> Self {
        Self {
            since_ms: at_ms,
            changed_ms: at_ms,
            left_to_you: Problem::default(),
        }
    }

    fn goes_on(self, has_changed: bool, at_ms: u64) -> Self {
        if was_set_back(at_ms, self.changed_ms) {
            return Self {
                left_to_you: self.left_to_you,
                ..Self::since(at_ms)
            };
        }
        let changed_ms = match has_changed {
            true => self.changed_ms.max(at_ms),
            false => self.changed_ms,
        };
        Self { changed_ms, ..self }
    }

    fn is_over(&self, at_ms: u64) -> bool {
        at_ms >= self.changed_ms + QUIET_MS || at_ms >= self.since_ms + LONGEST_MS
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Reported {
    says: Problem,
    told_before: Problem,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fixing {
    told: Problem,
    person_told: Problem,
    unheard: Option<Reported>,
    unsettled: Option<Unsettled>,
}

impl Fixing {
    pub fn told(told: Problem) -> Self {
        Self {
            told,
            ..Self::default()
        }
    }

    pub(super) fn is_told_of(&mut self, now: &Problem) {
        self.told.adds(now);
        self.unsettled = None;
    }

    pub(super) fn reports(&mut self, now: &Problem) {
        self.unheard = Some(Reported {
            says: now.clone(),
            told_before: self.told.clone(),
        });
        self.is_told_of(now);
    }

    pub(super) fn is_heard(&mut self) {
        self.unheard = None;
    }

    pub(super) fn has_told(&self, now: &Problem) -> bool {
        now.is_in(&self.told)
    }

    pub(super) fn has_told_the_person(&self, now: &Problem) -> bool {
        now.is_in(&self.person_told)
    }

    pub(super) fn person_is_told_of(&mut self, now: &Problem) {
        self.person_told.adds(now);
    }

    pub fn is_unsettled(&self) -> bool {
        self.unsettled.is_some()
    }

    pub(super) fn has_more_to_fix(&self, now: &Problem) -> bool {
        let its = self.unsettled.as_ref();
        its.is_some_and(|its| !now.is_in(&its.left_to_you))
    }

    pub(super) fn is_outdated(&mut self) {
        self.unsettled = None;
    }

    pub(super) fn reports_whats_over(&self, now: &Problem) -> bool {
        let its = self.unheard.as_ref();
        its.is_some_and(|its| !its.says.is_in(now))
    }

    pub(super) fn takes_back(&mut self) -> bool {
        let Some(its) = self.unheard.take() else {
            return false;
        };
        self.told = its.told_before;
        true
    }

    pub(super) fn follows(
        &mut self,
        known: Option<&PrDetail>,
        pr: &PrDetail,
        now: &Problem,
        (at_ms, fixes_itself): (Option<u64>, bool),
    ) -> bool {
        let Some(at_ms) = at_ms else {
            return false;
        };
        self.told.forgets_whats_over(pr);
        self.person_told.forgets_whats_over(pr);
        let has_changed = known.is_none_or(|known| stands(known) != stands(pr));
        let is_the_same_commit = known.is_some_and(|known| known.head == pr.head);
        let was_settled = self.unsettled.is_none() && !has_changed && is_the_same_commit;
        if !now.is_any() || (was_settled && self.has_told(now)) {
            self.unsettled = None;
            return true;
        }
        let before = self.unsettled.take().filter(|_| is_the_same_commit);
        let was_there = known.is_some_and(|known| now.is_in(&Problem::of(known)));
        let is_from_before = before.is_none() && was_there;
        let its = before.unwrap_or_else(|| Unsettled::since(at_ms));
        let mut its = its.goes_on(has_changed, at_ms);
        if !fixes_itself || is_from_before {
            its.left_to_you.adds(now);
        }
        let is_over = its.is_over(at_ms);
        self.unsettled = (!is_over || !self.has_told(now)).then_some(its);
        is_over
    }
}

type Stands<'a> = (Vec<(&'a str, CheckState, bool)>, bool, bool);

fn stands(pr: &PrDetail) -> Stands<'_> {
    let checks = pr.checks.iter();
    let checks = checks.map(|check| (&*check.name, check.state, check.was_cancelled));
    let mut checks: Vec<_> = checks.collect();
    checks.sort_by_key(|(name, ..)| *name);
    (checks, pr.has_conflicts(), pr.is_dropped())
}
