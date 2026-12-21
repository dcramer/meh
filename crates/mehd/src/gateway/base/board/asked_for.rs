use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

const MOST: usize = 2000;

#[derive(Debug, Default)]
pub struct AskedFor {
    threads: BTreeMap<ThreadId, u64>,
    last: u64,
}

impl AskedFor {
    pub fn has(&self, thread: ThreadId) -> bool {
        self.threads.contains_key(&thread)
    }

    pub fn adds(&mut self, threads: &[ThreadId]) {
        self.last += 1;
        let now = threads.iter().map(|thread| (*thread, self.last));
        self.threads.extend(now);
        let too_many = self.threads.len().saturating_sub(MOST);
        if too_many > 0 {
            let mut oldest: Vec<_> = self.threads.iter().map(|(id, at)| (*at, *id)).collect();
            oldest.sort_unstable();
            for (_, thread) in oldest.into_iter().take(too_many) {
                self.threads.remove(&thread);
            }
        }
    }

    pub fn forget(&mut self, thread: ThreadId) {
        self.threads.remove(&thread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_that_opens_many_old_threads_hears_of_the_last_ones() {
        let thread = |at: usize| ThreadId::made_at(at as u64);
        let all: Vec<_> = (0..=MOST).map(thread).collect();
        let mut asked = AskedFor::default();
        asked.adds(&all[..1]);
        asked.adds(&all[1..2]);
        asked.adds(&all[..1]);
        asked.adds(&all[2..]);
        assert!(asked.has(all[0]), "it was opened again since");
        assert!(!asked.has(all[1]));
        assert!(asked.has(all[MOST]));
        asked.forget(all[0]);
        assert!(!asked.has(all[0]));
        assert_eq!(asked.threads.len(), MOST - 1);
    }
}
