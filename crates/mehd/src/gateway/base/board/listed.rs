use meh_link::api::{Index, Listed, Threads};
use meh_proto::id::{ProfileId, ProjectId, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

const ARCHIVED_STAYS_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const MOST_ARCHIVED: usize = 1000;
const TOO_MANY: usize = 5000;

type PutAway = (u64, ThreadId);

fn put_away(thread: ThreadId, listed: &Listed) -> Option<PutAway> {
    let summary = &listed.summary;
    let at_ms = summary.archived_at_ms.unwrap_or(summary.last_active_ms);
    summary.archived.is_some().then_some((at_ms, thread))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Belongs {
    parent: Option<ThreadId>,
    starts_like: Option<(ProjectId, ProfileId)>,
}

impl Belongs {
    fn of(listed: &Listed) -> Self {
        let parent = listed.summary.parent;
        let alike = (listed.project, listed.summary.profile);
        Self {
            parent,
            starts_like: parent.is_none().then_some(alike),
        }
    }
}

#[derive(Debug)]
pub struct ForApps {
    most_archived: usize,
    listed: BTreeSet<ThreadId>,
    below: BTreeMap<ThreadId, BTreeSet<ThreadId>>,
    alike: BTreeMap<(ProjectId, ProfileId), BTreeSet<ThreadId>>,
    archived: BTreeSet<PutAway>,
    oldest: Option<PutAway>,
    are_too_many: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    pub came: Vec<ThreadId>,
    pub left: Vec<ThreadId>,
}

impl ForApps {
    pub fn of(index: &Index, now_ms: u64) -> Self {
        Self::with(MOST_ARCHIVED, index, now_ms)
    }

    fn with(most_archived: usize, index: &Index, now_ms: u64) -> Self {
        let mut all = Self {
            most_archived,
            listed: BTreeSet::new(),
            below: BTreeMap::new(),
            alike: BTreeMap::new(),
            archived: BTreeSet::new(),
            oldest: None,
            are_too_many: false,
        };
        for (thread, listed) in &index.threads {
            all.joins(*thread, Belongs::of(listed));
            all.archived.extend(put_away(*thread, listed));
        }
        all.oldest = all.oldest_that_stays();
        all.settle(index, index.threads.keys().copied(), now_ms);
        all
    }

    pub fn has(&self, thread: ThreadId) -> bool {
        self.listed.contains(&thread)
    }

    pub fn only(&self, all: &Threads) -> Threads {
        let its = self.listed.iter();
        its.filter_map(|id| Some((*id, all.get(id)?.clone())))
            .collect()
    }

    pub fn family(&self, all: &Threads, thread: ThreadId) -> Vec<ThreadId> {
        let above = |id: &ThreadId| {
            let parent = all.get(id)?.summary.parent?;
            all.contains_key(&parent).then_some(parent)
        };
        let top = std::iter::successors(Some(thread), above).take(all.len() + 1);
        let mut family: Vec<_> = top.last().into_iter().collect();
        let mut next = 0;
        while let Some(id) = family.get(next).filter(|_| next < all.len()) {
            family.extend(self.below.get(id).into_iter().flatten());
            next += 1;
        }
        family.retain(|id| all.contains_key(id));
        family
    }

    pub fn is_put(
        &mut self,
        thread: ThreadId,
        was: Option<&Listed>,
        is: Option<&Listed>,
    ) -> Vec<ThreadId> {
        let was_put_away = was.and_then(|its| put_away(thread, its));
        let is_put_away = is.and_then(|its| put_away(thread, its));
        let moved = self.is_put_away(was_put_away, is_put_away);
        let (was, is) = (was.map(Belongs::of), is.map(Belongs::of));
        let mut around = vec![thread];
        around.extend(moved);
        if was != is {
            let both = || was.into_iter().chain(is);
            around.extend(both().filter_map(|its| its.parent));
            around.extend(self.below.get(&thread).into_iter().flatten());
            let alike: Vec<_> = both().filter_map(|its| its.starts_like).collect();
            around.extend(alike.iter().filter_map(|its| self.newest(*its)));
            if let Some(was) = was {
                self.leaves(thread, was);
            }
            if let Some(is) = is {
                self.joins(thread, is);
            }
            around.extend(alike.iter().filter_map(|its| self.newest(*its)));
        }
        around
    }

    fn oldest_that_stays(&self) -> Option<PutAway> {
        self.archived
            .iter()
            .rev()
            .nth(self.most_archived - 1)
            .copied()
    }

    fn is_put_away(&mut self, was: Option<PutAway>, is: Option<PutAway>) -> Vec<ThreadId> {
        if was == is {
            return vec![];
        }
        if let Some(was) = was {
            self.archived.remove(&was);
        }
        self.archived.extend(is);
        let before = self.oldest;
        self.oldest = self.oldest_that_stays();
        let either = before.into_iter().chain(self.oldest);
        either.map(|(_, thread)| thread).collect()
    }

    pub fn settle(
        &mut self,
        index: &Index,
        around: impl IntoIterator<Item = ThreadId>,
        now_ms: u64,
    ) -> Changed {
        let (mut seen, mut changed) = (BTreeSet::new(), Changed::default());
        for thread in around {
            if !index.threads.contains_key(&thread) {
                self.listed.remove(&thread);
                continue;
            }
            if seen.contains(&thread) {
                continue;
            }
            let family = self.family(&index.threads, thread);
            let stays = family.iter().any(|id| self.is_wanted(index, *id, now_ms));
            for id in family {
                if !seen.insert(id) {
                    continue;
                }
                if stays && self.listed.insert(id) {
                    changed.came.push(id);
                } else if !stays && self.listed.remove(&id) {
                    changed.left.push(id);
                }
            }
        }
        let are_too_many = self.listed.len() > TOO_MANY;
        if are_too_many && !self.are_too_many {
            let listed = self.listed.len();
            tracing::error!(listed, "every app gets far more threads than anyone reads");
        }
        self.are_too_many = are_too_many;
        changed
    }

    pub fn settle_all(&mut self, index: &Index, now_ms: u64) -> Changed {
        self.settle(index, self.listed.clone(), now_ms)
    }

    fn is_wanted(&self, index: &Index, thread: ThreadId, now_ms: u64) -> bool {
        let Some(listed) = index.threads.get(&thread) else {
            return false;
        };
        let Some(put_away) = put_away(thread, listed) else {
            return true;
        };
        let is_recent = put_away.0.saturating_add(ARCHIVED_STAYS_MS) > now_ms;
        listed.summary.pinned
            || (is_recent && self.oldest.is_none_or(|oldest| put_away >= oldest))
            || index.notifications.unread.contains_key(&thread)
            || self.is_what_new_ones_start_like(thread, listed)
    }

    fn is_what_new_ones_start_like(&self, thread: ThreadId, listed: &Listed) -> bool {
        let alike = Belongs::of(listed).starts_like;
        alike.is_some_and(|its| self.newest(its) == Some(thread))
    }

    fn newest(&self, alike: (ProjectId, ProfileId)) -> Option<ThreadId> {
        self.alike.get(&alike)?.last().copied()
    }

    fn joins(&mut self, thread: ThreadId, its: Belongs) {
        if let Some(parent) = its.parent {
            self.below.entry(parent).or_default().insert(thread);
        }
        if let Some(alike) = its.starts_like {
            self.alike.entry(alike).or_default().insert(thread);
        }
    }

    fn leaves(&mut self, thread: ThreadId, its: Belongs) {
        if let Some(parent) = its.parent {
            takes_out(&mut self.below, parent, thread);
        }
        if let Some(alike) = its.starts_like {
            takes_out(&mut self.alike, alike, thread);
        }
    }
}

fn takes_out<K: Ord>(all: &mut BTreeMap<K, BTreeSet<ThreadId>>, of: K, thread: ThreadId) {
    if let Some(its) = all.get_mut(&of) {
        its.remove(&thread);
        if its.is_empty() {
            all.remove(&of);
        }
    }
}

#[cfg(test)]
mod tests;
