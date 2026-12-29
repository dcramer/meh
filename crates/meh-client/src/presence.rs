use meh_proto::id::ThreadId;
use std::time::{Duration, Instant};

const STAYS: Duration = Duration::from_secs(10);
const SAID_FOR: Duration = Duration::from_secs(60);

struct Open {
    thread: ThreadId,
    since: Instant,
    is_used: bool,
    is_settled: bool,
    said: Option<Instant>,
}

#[derive(Default)]
pub struct PresenceTracker {
    open: Option<Open>,
    chosen: Option<ThreadId>,
}

impl PresenceTracker {
    pub fn comes_back(&mut self) {
        self.open = None;
    }

    pub fn chooses(&mut self, thread: ThreadId) {
        match self.open.as_mut().filter(|open| open.thread == thread) {
            Some(open) => open.is_used = true,
            None => self.chosen = Some(thread),
        }
    }

    pub fn shows(&mut self, thread: Option<ThreadId>, now: Instant) {
        if self.open.as_ref().map(|open| open.thread) == thread {
            return;
        }
        self.open = thread.map(|thread| Open {
            thread,
            since: now,
            is_used: self.chosen.take() == Some(thread),
            is_settled: false,
            said: None,
        });
    }

    pub fn is_used(&mut self) {
        if let Some(open) = &mut self.open {
            open.is_used = true;
        }
    }

    pub fn is_scrolled(&mut self, now: Instant) {
        if let Some(open) = &mut self.open {
            open.is_used |= now.duration_since(open.since) >= STAYS;
        }
    }

    pub fn is_written_in(&mut self, thread: ThreadId) {
        if let Some(open) = self.open.as_mut().filter(|open| open.thread == thread) {
            (open.is_used, open.is_settled) = (true, true);
        }
    }

    pub fn says_in(&self, now: Instant) -> Option<Duration> {
        let open = self.open.as_ref().filter(|open| open.is_used)?;
        let left = |since: Instant, all: Duration| all.saturating_sub(now.duration_since(since));
        let settles = match open.is_settled {
            true => Duration::ZERO,
            false => left(open.since, STAYS),
        };
        let again = open.said.map_or(Duration::ZERO, |at| left(at, SAID_FOR));
        Some(settles.max(again))
    }

    pub fn says(&mut self, now: Instant) -> Option<ThreadId> {
        self.says_in(now).filter(Duration::is_zero)?;
        let open = self.open.as_mut()?;
        (open.is_used, open.said) = (false, Some(now));
        Some(open.thread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn a_thread_counts_once_you_stayed_or_wrote_in_it() {
        let (start, mut here) = (Instant::now(), PresenceTracker::default());
        let [first, second] = [1, 2].map(ThreadId::made_at);
        here.shows(Some(first), start);
        assert_eq!(here.says_in(start), None, "it was there when it opened");
        here.chooses(first);
        assert_eq!(here.says(start + seconds(9)), None);
        assert_eq!(here.says(start + seconds(10)), Some(first));
        here.is_used();
        assert_eq!(here.says(start + seconds(69)), None, "it was just said");
        assert_eq!(here.says(start + seconds(70)), Some(first));

        here.chooses(second);
        here.shows(Some(second), start);
        assert_eq!(here.says_in(start), Some(STAYS), "you opened it");
        here.chooses(first);
        here.shows(Some(first), start + seconds(3));
        here.chooses(second);
        here.shows(Some(second), start + seconds(4));
        assert_eq!(here.says(start + seconds(12)), None, "you flicked past");
        here.is_written_in(first);
        assert_eq!(here.says(start + seconds(12)), None);
        here.is_written_in(second);
        assert_eq!(here.says(start + seconds(12)), Some(second));
    }

    #[test]
    fn what_an_app_opens_by_itself_doesnt_count_until_you_use_it() {
        let (start, mut here) = (Instant::now(), PresenceTracker::default());
        let [own, other] = [1, 2].map(ThreadId::made_at);
        let later = start + seconds(600);
        here.shows(Some(own), start);
        here.shows(Some(other), start);
        assert_eq!(here.says_in(later), None);
        here.is_scrolled(start + seconds(1));
        assert_eq!(here.says_in(later), None, "the page went to its place");
        here.is_scrolled(start + seconds(20));
        assert_eq!(here.says(later), Some(other));
        here.comes_back();
        here.shows(Some(other), later);
        assert_eq!(here.says_in(later + seconds(60)), None);
        here.comes_back();
        here.chooses(own);
        here.shows(None, later);
        here.shows(Some(own), later);
        assert_eq!(here.says_in(later), Some(STAYS), "you came back to open it");
    }
}
