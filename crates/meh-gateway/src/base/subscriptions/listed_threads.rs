use meh_link::api::{Index, Listed, Threads, ancestors, descendants};
use meh_proto::{
    id::{ProfileId, ThreadId},
    thread::ThreadTarget,
};
use std::collections::{BTreeMap, BTreeSet};

const ARCHIVED_RETENTION_MS: u64 = 30 * 24 * 60 * 60 * 1000;
const MAX_ARCHIVED_THREADS: usize = 1000;
const WARN_LISTED_THREADS: usize = 5000;

type ArchivedEntry = (u64, ThreadId);

fn archived_entry(thread: ThreadId, listed: &Listed) -> Option<ArchivedEntry> {
    if listed.is_hidden_automation() {
        return None;
    }
    let summary = &listed.summary;
    let at_ms = summary.archived_at_ms.unwrap_or(summary.last_active_ms);
    summary.archived.is_some().then_some((at_ms, thread))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThreadGroup {
    parent: Option<ThreadId>,
    root_key: Option<(ThreadTarget, ProfileId)>,
}

impl ThreadGroup {
    fn from_listed(listed: &Listed) -> Self {
        let parent = listed.summary.parent;
        let key = (listed.target, listed.summary.profile);
        Self {
            parent,
            root_key: (parent.is_none() && !listed.is_hidden_automation()).then_some(key),
        }
    }
}

#[derive(Debug)]
pub struct ListedThreads {
    max_archived: usize,
    listed: BTreeSet<ThreadId>,
    children: BTreeMap<ThreadId, BTreeSet<ThreadId>>,
    roots_by_key: BTreeMap<(ThreadTarget, ProfileId), BTreeSet<ThreadId>>,
    archived: BTreeSet<ArchivedEntry>,
    oldest_retained: Option<ArchivedEntry>,
    warned_too_many: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct ListDiff {
    pub added: Vec<ThreadId>,
    pub removed: Vec<ThreadId>,
}

impl ListedThreads {
    pub fn new(index: &Index, now_ms: u64) -> Self {
        Self::with_max_archived(MAX_ARCHIVED_THREADS, index, now_ms)
    }

    fn with_max_archived(max_archived: usize, index: &Index, now_ms: u64) -> Self {
        let mut all = Self {
            max_archived,
            listed: BTreeSet::new(),
            children: BTreeMap::new(),
            roots_by_key: BTreeMap::new(),
            archived: BTreeSet::new(),
            oldest_retained: None,
            warned_too_many: false,
        };
        for (thread, listed) in &index.threads {
            all.index_thread(*thread, ThreadGroup::from_listed(listed));
            all.archived.extend(archived_entry(*thread, listed));
        }
        all.oldest_retained = all.oldest_retained_entry();
        all.reconcile(index, index.threads.keys().copied(), now_ms);
        all
    }

    pub fn contains(&self, thread: ThreadId) -> bool {
        self.listed.contains(&thread)
    }

    pub fn filter(&self, all: &Threads) -> Threads {
        let ids = self.listed.iter();
        ids.filter_map(|id| Some((*id, all.get(id)?.clone())))
            .collect()
    }

    pub fn family(&self, all: &Threads, thread: ThreadId) -> Vec<ThreadId> {
        let parent = |id| {
            let parent = all.get(&id)?.summary.parent?;
            all.contains_key(&parent).then_some(parent)
        };
        let root = ancestors(thread, parent).last().unwrap_or(thread);
        let mut family = descendants(root, |id| self.children.get(&id).into_iter().flatten());
        family.insert(0, root);
        family.retain(|id| all.contains_key(id));
        family
    }

    pub fn update_thread(
        &mut self,
        thread: ThreadId,
        previous: Option<&Listed>,
        current: Option<&Listed>,
    ) -> Vec<ThreadId> {
        let prev_archived = previous.and_then(|entry| archived_entry(thread, entry));
        let curr_archived = current.and_then(|entry| archived_entry(thread, entry));
        let shifted = self.update_archived(prev_archived, curr_archived);
        let (previous, current) = (
            previous.map(ThreadGroup::from_listed),
            current.map(ThreadGroup::from_listed),
        );
        let mut affected = vec![thread];
        affected.extend(shifted);
        if previous != current {
            let both = || previous.into_iter().chain(current);
            affected.extend(both().filter_map(|group| group.parent));
            affected.extend(self.children.get(&thread).into_iter().flatten());
            let keys: Vec<_> = both().filter_map(|group| group.root_key).collect();
            affected.extend(keys.iter().filter_map(|key| self.newest_root(*key)));
            if let Some(previous) = previous {
                self.unindex_thread(thread, previous);
            }
            if let Some(current) = current {
                self.index_thread(thread, current);
            }
            affected.extend(keys.iter().filter_map(|key| self.newest_root(*key)));
        }
        affected
    }

    fn oldest_retained_entry(&self) -> Option<ArchivedEntry> {
        self.archived
            .iter()
            .rev()
            .nth(self.max_archived - 1)
            .copied()
    }

    fn update_archived(
        &mut self,
        previous: Option<ArchivedEntry>,
        current: Option<ArchivedEntry>,
    ) -> Vec<ThreadId> {
        if previous == current {
            return vec![];
        }
        if let Some(previous) = previous {
            self.archived.remove(&previous);
        }
        self.archived.extend(current);
        let before = self.oldest_retained;
        self.oldest_retained = self.oldest_retained_entry();
        let boundary = before.into_iter().chain(self.oldest_retained);
        boundary.map(|(_, thread)| thread).collect()
    }

    pub fn reconcile(
        &mut self,
        index: &Index,
        affected: impl IntoIterator<Item = ThreadId>,
        now_ms: u64,
    ) -> ListDiff {
        let (mut visited, mut diff) = (BTreeSet::new(), ListDiff::default());
        for thread in affected {
            if !index.threads.contains_key(&thread) {
                self.listed.remove(&thread);
                continue;
            }
            if visited.contains(&thread) {
                continue;
            }
            let family = self.family(&index.threads, thread);
            let keep = family.iter().any(|id| self.should_list(index, *id, now_ms));
            for id in family {
                if !visited.insert(id) {
                    continue;
                }
                if keep && self.listed.insert(id) {
                    diff.added.push(id);
                } else if !keep && self.listed.remove(&id) {
                    diff.removed.push(id);
                }
            }
        }
        let too_many = self.listed.len() > WARN_LISTED_THREADS;
        if too_many && !self.warned_too_many {
            let listed = self.listed.len();
            tracing::error!(listed, "every app gets far more threads than anyone reads");
        }
        self.warned_too_many = too_many;
        diff
    }

    pub fn reconcile_listed(&mut self, index: &Index, now_ms: u64) -> ListDiff {
        self.reconcile(index, self.listed.clone(), now_ms)
    }

    fn should_list(&self, index: &Index, thread: ThreadId, now_ms: u64) -> bool {
        let Some(listed) = index.threads.get(&thread) else {
            return false;
        };
        if listed.is_hidden_automation() {
            return false;
        }
        let Some(entry) = archived_entry(thread, listed) else {
            return true;
        };
        let is_recent = entry.0.saturating_add(ARCHIVED_RETENTION_MS) > now_ms;
        listed.summary.pinned
            || (is_recent && self.oldest_retained.is_none_or(|oldest| entry >= oldest))
            || index.notifications.unread.contains_key(&thread)
            || self.is_newest_root_for_group(thread, listed)
    }

    fn is_newest_root_for_group(&self, thread: ThreadId, listed: &Listed) -> bool {
        let key = ThreadGroup::from_listed(listed).root_key;
        key.is_some_and(|key| self.newest_root(key) == Some(thread))
    }

    fn newest_root(&self, key: (ThreadTarget, ProfileId)) -> Option<ThreadId> {
        self.roots_by_key.get(&key)?.last().copied()
    }

    fn index_thread(&mut self, thread: ThreadId, group: ThreadGroup) {
        if let Some(parent) = group.parent {
            self.children.entry(parent).or_default().insert(thread);
        }
        if let Some(key) = group.root_key {
            self.roots_by_key.entry(key).or_default().insert(thread);
        }
    }

    fn unindex_thread(&mut self, thread: ThreadId, group: ThreadGroup) {
        if let Some(parent) = group.parent {
            remove_from_set(&mut self.children, parent, thread);
        }
        if let Some(key) = group.root_key {
            remove_from_set(&mut self.roots_by_key, key, thread);
        }
    }
}

fn remove_from_set<K: Ord>(all: &mut BTreeMap<K, BTreeSet<ThreadId>>, key: K, thread: ThreadId) {
    if let Some(set) = all.get_mut(&key) {
        set.remove(&thread);
        if set.is_empty() {
            all.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests;
