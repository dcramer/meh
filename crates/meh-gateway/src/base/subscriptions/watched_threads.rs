use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

const MAX_WATCHED_THREADS: usize = 2000;

#[derive(Debug, Default)]
pub struct WatchedThreads {
    threads: BTreeMap<ThreadId, u64>,
    next_seq: u64,
}

impl WatchedThreads {
    pub fn contains(&self, thread: ThreadId) -> bool {
        self.threads.contains_key(&thread)
    }

    pub fn insert_all(&mut self, threads: &[ThreadId]) {
        self.next_seq += 1;
        let now = threads.iter().map(|thread| (*thread, self.next_seq));
        self.threads.extend(now);
        let overflow = self.threads.len().saturating_sub(MAX_WATCHED_THREADS);
        if overflow > 0 {
            let mut oldest: Vec<_> = self.threads.iter().map(|(id, at)| (*at, *id)).collect();
            oldest.sort_unstable();
            for (_, thread) in oldest.into_iter().take(overflow) {
                self.threads.remove(&thread);
            }
        }
    }

    pub fn remove(&mut self, thread: ThreadId) {
        self.threads.remove(&thread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_oldest_watched_threads_when_over_limit() {
        let thread = |at: usize| ThreadId::made_at(at as u64);
        let all: Vec<_> = (0..=MAX_WATCHED_THREADS).map(thread).collect();
        let mut watched = WatchedThreads::default();
        watched.insert_all(&all[..1]);
        watched.insert_all(&all[1..2]);
        watched.insert_all(&all[..1]);
        watched.insert_all(&all[2..]);
        assert!(watched.contains(all[0]), "it was opened again since");
        assert!(!watched.contains(all[1]));
        assert!(watched.contains(all[MAX_WATCHED_THREADS]));
        watched.remove(all[0]);
        assert!(!watched.contains(all[0]));
        assert_eq!(watched.threads.len(), MAX_WATCHED_THREADS - 1);
    }
}
