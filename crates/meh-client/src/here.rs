use crate::{board::Board, drafts::Of};
use meh_link::api::Index;
use meh_proto::id::{DeviceId, ThreadId};
use std::time::{Duration, Instant};

const STAYS: Duration = Duration::from_secs(10);
const SAID_FOR: Duration = Duration::from_secs(60);
const AWAY_MS: u64 = 30 * 60 * 1000;

const WAITS: Duration = Duration::from_secs(1);

struct Open {
    thread: ThreadId,
    since: Instant,
    is_used: bool,
    is_settled: bool,
    said: Option<Instant>,
}

#[derive(Default)]
pub struct Here {
    open: Option<Open>,
    chosen: Option<ThreadId>,
}

impl Here {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Left {
    pub at_ms: u64,
    pub used_ms: u64,
}

pub fn is_a_while_ago(at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(at_ms) >= AWAY_MS
}

fn went_on(index: &Index, own: DeviceId, left: Left) -> Option<ThreadId> {
    let last = index.last_here.as_ref()?;
    let is_since = last.device != own && last.at_ms > left.used_ms;
    let listed = index.threads.get(&last.thread)?;
    (is_since && listed.summary.archived.is_none()).then_some(last.thread)
}

pub struct Returning {
    left: Left,
    is_fresh: bool,
    since: Option<Instant>,
}

impl Returning {
    pub fn after(left: Left, now_ms: u64) -> Option<Self> {
        is_a_while_ago(left.at_ms, now_ms).then_some(Self {
            left,
            is_fresh: false,
            since: None,
        })
    }

    pub fn has_a_fresh_list(&mut self) {
        self.is_fresh = true;
    }

    pub fn goes_to(
        this: &mut Option<Self>,
        board: &Board,
        own: DeviceId,
        open: Option<ThreadId>,
        now: Instant,
    ) -> Option<ThreadId> {
        let returning = this.as_mut()?;
        let since = *returning.since.get_or_insert(now);
        let writes = open.map_or(Of::New, Of::Thread);
        let drafts = board.drafts();
        let has_draft = !drafts.text(&writes).is_empty() || !drafts.attached(&writes).is_empty();
        let stays = has_draft || now.duration_since(since) >= WAITS;
        if !stays && !returning.is_fresh {
            return None;
        }
        let left = this.take()?.left;
        let went = went_on(&board.index, own, left).filter(|_| !stays);
        went.filter(|thread| open != Some(*thread))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{board::Stores, sidebar::tests::Bench};
    use meh_link::api::LastHere;
    use meh_proto::event::Archived;

    const MINUTE: u64 = 60 * 1000;
    const NOW: u64 = 1_000 * MINUTE;

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn a_thread_counts_once_you_stayed_or_wrote_in_it() {
        let (start, mut here) = (Instant::now(), Here::default());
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
        let (start, mut here) = (Instant::now(), Here::default());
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

    #[test]
    fn an_app_follows_you_only_to_what_you_used_on_another_device_since() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the login", |_| {});
        let [own, other] = [7, 8].map(DeviceId::made_at);
        let left = Left {
            at_ms: NOW - 40 * MINUTE,
            used_ms: NOW - 60 * MINUTE,
        };
        let went = |bench: &Bench| went_on(&bench.index, own, left);
        assert_eq!(went(&bench), None, "nobody said");
        let mut last = LastHere {
            thread,
            device: other,
            at_ms: NOW - 50 * MINUTE,
        };
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), Some(thread));
        last.at_ms = NOW - 70 * MINUTE;
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), None, "you used this one since");
        (last.at_ms, last.device) = (NOW - 50 * MINUTE, own);
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), None, "it was here");
        last.device = other;
        bench.index.last_here = Some(last);
        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.summary.archived = Some(Archived::ByHand);
        assert_eq!(went(&bench), None, "it's archived");
        bench.index.threads.clear();
        assert_eq!(went(&bench), None, "it's gone");
    }

    #[test]
    fn an_app_follows_you_once_and_only_right_after_a_long_while() {
        let left = |minutes| Left {
            at_ms: NOW - minutes * MINUTE,
            used_ms: 1,
        };
        assert!(Returning::after(left(29), NOW).is_none());
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the login", |_| {});
        let [own, other] = [7, 8].map(DeviceId::made_at);
        bench.index.last_here = Some(LastHere {
            thread,
            device: other,
            at_ms: NOW,
        });
        let (mut board, _happened) = Board::new(Stores::memory());
        let index = bench.index.clone();
        board.index.beneath(|its| *its = index);
        let start = Instant::now();
        let goes = |returning: &mut Option<Returning>, open, after| {
            Returning::goes_to(returning, &board, own, open, start + after)
        };
        let returns = || Returning::after(left(30), NOW);

        let mut slow = returns();
        assert_eq!(goes(&mut slow, None, Duration::ZERO), None, "an old list");
        slow.as_mut().unwrap().has_a_fresh_list();
        assert_eq!(goes(&mut slow, None, seconds(1)), None, "too late");
        assert!(slow.is_none());

        let mut quick = returns();
        assert_eq!(goes(&mut quick, None, Duration::ZERO), None);
        quick.as_mut().unwrap().has_a_fresh_list();
        let soon = Duration::from_millis(900);
        assert_eq!(goes(&mut quick, None, soon), Some(thread));
        assert_eq!(goes(&mut quick, None, soon), None, "once");

        let mut there = returns();
        there.as_mut().unwrap().has_a_fresh_list();
        assert_eq!(goes(&mut there, Some(thread), soon), None, "it's open");
        assert!(there.is_none());
    }
}
