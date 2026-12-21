use super::{
    super::{Look, Wanted},
    finding::Finding,
};
use crate::gateway::shared::trouble::Trouble;
use meh_proto::{
    id::{DeviceId, ThreadId, WaitId},
    known::Known,
    pr::{PrDetail, PrId},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    #[serde(flatten)]
    pub known: Known<PrDetail>,
    mark: String,
    #[serde(default)]
    changed_ms: u64,
}

pub type LookedFor = BTreeMap<ThreadId, Vec<WaitId>>;

#[derive(Clone, Debug, PartialEq)]
struct Newest {
    held: Held,
    looked_for: LookedFor,
    look: u64,
    answered: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pulls {
    held: BTreeMap<PrId, Newest>,
    pub looked: BTreeMap<PrId, u64>,
    pub soon: BTreeSet<PrId>,
    pub looks_at: BTreeSet<PrId>,
    pub to_tell: BTreeSet<(DeviceId, PrId)>,
    pub finding: Finding,
}

pub enum Answer {
    Peeked(String),
    Read(Box<PrDetail>, String),
    Failed(Trouble),
}

#[derive(Default)]
pub struct Took {
    pub news: Vec<(PrId, Held)>,
    pub to_tell: BTreeSet<PrId>,
    pub to_read: BTreeMap<PrId, String>,
}

impl Pulls {
    pub fn of(kept: BTreeMap<PrId, Held>) -> Self {
        let held = kept.into_iter();
        let held = held.map(|(id, held)| {
            let (look, answered) = (0, 0);
            (
                id,
                Newest {
                    held,
                    looked_for: LookedFor::new(),
                    look,
                    answered,
                },
            )
        });
        Self {
            held: held.collect(),
            ..Self::default()
        }
    }

    pub fn all(&self) -> Vec<(PrId, Held)> {
        let all = self.held.iter();
        all.map(|(id, its)| (id.clone(), its.held.clone()))
            .collect()
    }

    pub fn ages(&self) -> impl Iterator<Item = (&PrId, u64)> {
        let all = self.held.iter();
        all.map(|(id, its)| (id, its.held.known.as_of_ms))
    }

    pub fn changed_ms(&self, id: &PrId) -> u64 {
        self.held.get(id).map_or(0, |its| its.held.changed_ms)
    }

    pub fn known(&self, id: &PrId) -> Option<&Known<PrDetail>> {
        self.held.get(id).map(|its| &its.held.known)
    }

    pub fn looked_for(&self, id: &PrId) -> Option<&LookedFor> {
        let its = self.held.get(id)?;
        let has_failed_since = its.held.known.trouble.is_some();
        (!has_failed_since).then_some(&its.looked_for)
    }

    pub fn that_meets(&self, id: &PrId, wanted: Wanted, now_ms: u64) -> Option<Known<PrDetail>> {
        let its = self.held.get(id)?;
        let is_met = wanted.is_met_by(&its.held.known, its.look, now_ms);
        is_met.then(|| its.held.known.clone())
    }

    pub fn is_looked_at(&self, id: &PrId) -> bool {
        self.looks_at.contains(id)
    }

    pub fn went(&mut self, worker: DeviceId) {
        self.to_tell.retain(|(its, _)| *its != worker);
    }

    pub fn takes(
        &mut self,
        look: &Look,
        looked_for: &BTreeMap<PrId, LookedFor>,
        answers: BTreeMap<PrId, Answer>,
    ) -> Took {
        let mut took = Took::default();
        for (id, answer) in answers {
            let its = self.held.get(&id);
            let has_failed = matches!(answer, Answer::Failed(_));
            let (tried, answered) = its.map_or((0, 0), |its| (its.look, its.answered));
            let newest = if has_failed { tried } else { answered };
            if newest > look.number {
                continue;
            }
            let failed_since = its.filter(|_| tried > look.number);
            let failed_since = failed_since.and_then(|its| its.held.known.trouble.clone());
            let looked_for = match its.filter(|_| has_failed) {
                Some(its) => its.looked_for.clone(),
                None => looked_for.get(&id).cloned().unwrap_or_default(),
            };
            let before = its.map(|its| &its.held);
            let as_asked = |is: PrDetail, mark| Held {
                changed_ms: before
                    .filter(|before| before.known.is == is)
                    .map_or(look.asked_ms, |before| before.changed_ms),
                known: Known {
                    is,
                    as_of_ms: look.asked_ms,
                    trouble: failed_since.clone(),
                },
                mark,
            };
            let now = match (answer, before) {
                (Answer::Read(mut is, mark), before) => {
                    if let Some(before) = before {
                        is.keeps_what_github_works_out(&before.known.is);
                    }
                    as_asked(*is, mark)
                }
                (Answer::Peeked(mark), Some(before)) if before.mark == mark => {
                    as_asked(before.known.is.clone(), mark)
                }
                (Answer::Peeked(mark), _) => {
                    took.to_read.insert(id, mark);
                    continue;
                }
                (Answer::Failed(trouble), Some(before)) => {
                    let mut old = before.clone();
                    old.known.trouble = Some(trouble.to_string());
                    old
                }
                (Answer::Failed(_), None) => continue,
            };
            let is_news = before.is_none_or(|before| {
                (&before.known.is, &before.known.trouble) != (&now.known.is, &now.known.trouble)
            });
            if is_news || (!has_failed && !looked_for.is_empty()) {
                took.to_tell.insert(id.clone());
            }
            if is_news {
                took.news.push((id.clone(), now.clone()));
            }
            let newest = Newest {
                held: now,
                looked_for,
                look: tried.max(look.number),
                answered: if has_failed { answered } else { look.number },
            };
            self.held.insert(id, newest);
        }
        took
    }

    pub fn forget(&mut self, gone: &[PrId]) {
        for id in gone {
            self.held.remove(id);
        }
    }
}

#[cfg(test)]
impl Pulls {
    pub fn is_quiet(&mut self, id: &PrId) {
        self.held.get_mut(id).unwrap().held.changed_ms = 0;
    }

    pub fn is_from_long_ago(&mut self, id: &PrId) {
        let its = self.held.get_mut(id).unwrap();
        its.held.known.as_of_ms = 1;
    }
}
