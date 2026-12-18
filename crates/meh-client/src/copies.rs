use crate::link::Link;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use meh_link::api::{Index, Listed, TurnPage};
use meh_proto::{
    event::Event,
    id::ThreadId,
    outline::Turn,
    thread::{ApplyError, Mark, Summary},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    io::Write as _,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const AT_ONCE: usize = 2;
const NEWEST_TURNS: usize = 5;
pub const TURNS_AT_FIRST: usize = 30;
pub const OLDER_TURNS: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copy {
    pub summary: Summary,
    pub events: Vec<Event>,
    before: Option<u64>,
}

impl From<TurnPage> for Copy {
    fn from(page: TurnPage) -> Self {
        Self {
            summary: page.summary,
            events: events_of(page.turns),
            before: page.before,
        }
    }
}

fn events_of(turns: Vec<Turn>) -> Vec<Event> {
    turns.into_iter().flat_map(|turn| turn.events).collect()
}

impl Copy {
    pub fn starting(summary: Summary) -> Self {
        Self {
            summary,
            events: vec![],
            before: None,
        }
    }

    pub fn start(event: Event) -> Result<Self, ApplyError> {
        let summary = Summary::start(&event)?;
        Ok(Self {
            events: vec![event],
            ..Self::starting(summary)
        })
    }

    pub fn seq(&self) -> u64 {
        self.events.last().map_or(0, Event::last_seq)
    }

    pub fn before(&self) -> Option<u64> {
        self.before
    }

    pub fn add(&mut self, event: Event) -> Result<(), ApplyError> {
        if self.events.is_empty() {
            *self = Self::start(event)?;
            return Ok(());
        }
        self.summary.apply(&event)?;
        if event.seq > self.seq() {
            self.events.push(event);
        }
        Ok(())
    }

    pub fn put_older(&mut self, page: TurnPage) -> Vec<Event> {
        let older = events_of(page.turns);
        let fits = older.last().map(|event| event.last_seq() + 1)
            == self.events.first().map(|event| event.seq);
        if !fits {
            return vec![];
        }
        self.before = page.before;
        self.events.splice(0..0, older.iter().cloned());
        older
    }

    fn put_newest(&mut self, page: TurnPage) -> bool {
        let newest = Self::from(page);
        let Some(first) = newest.events.first().map(|event| event.seq) else {
            return false;
        };
        let known_from = self.events.first().map(|event| event.seq);
        let joins = first <= self.seq() + 1 && known_from.is_some_and(|known| known < first);
        if !joins {
            let is_whole = newest.before.is_none();
            if is_whole {
                *self = newest;
            }
            return is_whole;
        }
        let before_it = |event: &Event| event.seq < first;
        self.events.truncate(self.events.partition_point(before_it));
        self.events.extend(newest.events);
        self.summary = newest.summary;
        true
    }

    pub fn put_turn(&mut self, turn: Turn) -> Vec<Event> {
        let newest = self.seq();
        let whole = turn.events.into_iter();
        let whole: Vec<_> = whole.filter(|event| event.last_seq() <= newest).collect();
        let (Some(first), Some(last)) = (whole.first(), whole.last()) else {
            return vec![];
        };
        let at = |seq| self.events.partition_point(|event| event.last_seq() < seq);
        let range = at(first.seq)..at(last.last_seq() + 1);
        self.events.splice(range, whole.iter().cloned());
        whole
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub early: usize,
    pub bytes: usize,
}

#[derive(Clone)]
struct Packed {
    seq: u64,
    bytes: Box<[u8]>,
}

impl Packed {
    fn pack(copy: &Copy) -> Option<Self> {
        let mut packing = DeflateEncoder::new(vec![], Compression::new(3));
        let json = serde_json::to_vec(copy).ok()?;
        packing.write_all(&json).ok()?;
        Some(Self {
            seq: copy.seq(),
            bytes: packing.finish().ok()?.into(),
        })
    }

    fn unpack(&self) -> Option<Copy> {
        let json = std::io::read_to_string(DeflateDecoder::new(&*self.bytes)).ok()?;
        serde_json::from_str(&json).ok()
    }
}

#[derive(Default)]
struct Kept {
    limits: Limits,
    copies: HashMap<ThreadId, (Packed, u64)>,
    uses: u64,
    open: Option<ThreadId>,
    asked: HashMap<ThreadId, u64>,
    next: VecDeque<ThreadId>,
    asking: usize,
}

#[derive(Clone, Default)]
pub struct Copies(Arc<Mutex<Kept>>);

impl Copies {
    pub fn new(limits: Limits) -> Self {
        Self(Arc::new(Mutex::new(Kept {
            limits,
            ..Kept::default()
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn open(&self, thread: ThreadId) -> Option<Copy> {
        let packed = {
            let mut kept = self.lock();
            kept.open = Some(thread);
            kept.copies.remove(&thread)
        };
        packed.and_then(|(packed, _)| packed.unpack())
    }

    pub fn close(&self, thread: ThreadId, copy: Option<Copy>) {
        let copy = copy.filter(|copy| !copy.events.is_empty());
        let packed = copy.and_then(|copy| Packed::pack(&copy));
        let mut kept = self.lock();
        kept.open = kept.open.filter(|open| *open != thread);
        if let Some(packed) = packed {
            kept.keep(thread, packed);
        }
    }

    pub fn with<T>(&self, thread: ThreadId, read: impl FnOnce(&Copy) -> T) -> Option<T> {
        let packed = self.packed(thread)?;
        packed.unpack().map(|copy| read(&copy))
    }

    fn packed(&self, thread: ThreadId) -> Option<Packed> {
        let kept = self.lock();
        kept.copies.get(&thread).map(|(packed, _)| packed.clone())
    }

    pub fn forget(&self) {
        let mut kept = self.lock();
        kept.copies.clear();
        kept.asked.clear();
        kept.next.clear();
    }

    pub fn try_again(&self) {
        self.lock().asked.clear();
    }

    pub fn keep_up(&self, link: &Link, index: &Index) {
        let more = {
            let mut kept = self.lock();
            kept.drop_deleted(index);
            kept.next = kept.wanted(index).into();
            let more = AT_ONCE.min(kept.next.len()).saturating_sub(kept.asking);
            kept.asking += more;
            more
        };
        for _ in 0..more {
            let (copies, asks) = (self.clone(), link.clone());
            link.spawn(async move {
                while let Some(thread) = copies.next() {
                    copies.bring(&asks, thread).await;
                }
            });
        }
    }

    async fn bring(&self, link: &Link, thread: ThreadId) {
        if let Some(mut copy) = self.packed(thread).and_then(|packed| packed.unpack()) {
            let Ok(newest) = link.turns(thread, None, NEWEST_TURNS).await else {
                return;
            };
            if copy.put_newest(newest) {
                return self.came(thread, &copy);
            }
        }
        if let Ok(page) = link.turns(thread, None, TURNS_AT_FIRST).await {
            self.came(thread, &page.into());
        }
    }

    fn next(&self) -> Option<ThreadId> {
        let mut kept = self.lock();
        let next = kept.next.pop_front();
        if next.is_none() {
            kept.asking -= 1;
        }
        next
    }

    fn came(&self, thread: ThreadId, copy: &Copy) {
        let Some(packed) = Packed::pack(copy) else {
            return;
        };
        let mut kept = self.lock();
        let known = kept.copies.get(&thread).map(|(packed, _)| packed.seq);
        if kept.open != Some(thread) && known < Some(packed.seq) {
            kept.keep(thread, packed);
        }
    }
}

impl Kept {
    fn keep(&mut self, thread: ThreadId, packed: Packed) {
        self.uses += 1;
        self.copies.insert(thread, (packed, self.uses));
        while self.bytes() > self.limits.bytes {
            let oldest = self.copies.iter().min_by_key(|(_, (_, used))| *used);
            let Some(oldest) = oldest.map(|(thread, _)| *thread) else {
                return;
            };
            self.copies.remove(&oldest);
        }
    }

    fn bytes(&self) -> usize {
        let copies = self.copies.values();
        copies.map(|(packed, _)| packed.bytes.len()).sum()
    }

    fn drop_deleted(&mut self, index: &Index) {
        let is_there = |thread: &ThreadId| index.threads.contains_key(thread);
        self.copies.retain(|thread, _| is_there(thread));
        self.asked.retain(|thread, _| is_there(thread));
    }

    fn wanted(&mut self, index: &Index) -> Vec<ThreadId> {
        let is_online = |listed: &Listed| {
            let worker = index.workers.get(&listed.worker);
            worker.is_some_and(|worker| worker.online)
        };
        let likely = |listed: &Listed| {
            let summary = &listed.summary;
            let first = summary.pinned || summary.mark() == Mark::NeedsYou;
            (first, summary.last_active_ms)
        };
        let threads = index.threads.iter();
        let mut threads: Vec<_> = threads
            .filter(|(_, listed)| listed.summary.archived.is_none() && is_online(listed))
            .collect();
        threads.sort_by_key(|(_, listed)| std::cmp::Reverse(likely(listed)));
        threads.truncate(self.limits.early);
        threads.retain(|(thread, listed)| self.is_behind(**thread, &listed.summary));
        for (thread, listed) in &threads {
            self.asked.insert(**thread, listed.summary.seq);
        }
        threads.into_iter().map(|(thread, _)| *thread).collect()
    }

    fn is_behind(&self, thread: ThreadId, now: &Summary) -> bool {
        let is_waiting = self.next.contains(&thread);
        let was_asked = self.asked.get(&thread).is_some_and(|seq| *seq >= now.seq);
        if self.open == Some(thread) || (was_asked && !is_waiting) {
            return false;
        }
        match self.copies.get(&thread) {
            Some((packed, _)) => packed.seq < now.seq && !now.is_working(),
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::summary;
    use meh_link::api::WorkerInfo;
    use meh_proto::{
        event::EventKind,
        id::{DeviceId, ProjectId},
        outline::Skipped,
    };

    const LIMITS: Limits = Limits {
        early: 5,
        bytes: 1000,
    };

    fn note(seq: u64) -> Event {
        let text = seq.to_string();
        Event {
            seq,
            at_ms: seq,
            kind: EventKind::Note { text },
        }
    }

    fn skipped(seq: u64, last: u64) -> Event {
        let skipped = Skipped {
            last,
            ..Skipped::default()
        };
        Event {
            kind: EventKind::Skipped(skipped),
            ..note(seq)
        }
    }

    fn turn(events: Vec<Event>) -> Turn {
        Turn {
            first: events[0].seq,
            last: events[events.len() - 1].last_seq(),
            events,
        }
    }

    fn page(seq: u64, before: Option<u64>, turns: Vec<Vec<Event>>) -> TurnPage {
        TurnPage {
            summary: Summary {
                seq,
                ..summary("Fix the login page")
            },
            turns: turns.into_iter().map(turn).collect(),
            before,
        }
    }

    fn seqs(copy: &Copy) -> Vec<u64> {
        copy.events.iter().map(|event| event.seq).collect()
    }

    #[test]
    fn a_copy_grows_at_both_ends_and_in_the_middle() {
        let newest = vec![vec![note(5), skipped(6, 8), note(9)], vec![note(10)]];
        let mut copy = Copy::from(page(10, Some(5), newest));
        assert_eq!((copy.seq(), copy.before()), (10, Some(5)));
        copy.add(note(11)).unwrap();
        copy.add(note(11)).unwrap();
        assert!(copy.add(note(13)).is_err());

        assert_eq!(copy.put_older(page(10, Some(2), vec![vec![note(2)]])), []);
        let older = page(10, None, vec![vec![note(1), skipped(2, 4)]]);
        assert_eq!(copy.put_older(older).len(), 2);
        assert_eq!(copy.before(), None);

        let whole = copy.put_turn(turn((5..10).map(note).collect()));
        assert_eq!(whole.len(), 5);
        assert_eq!(seqs(&copy), [1, 2, 5, 6, 7, 8, 9, 10, 11]);
        let went_on = copy.put_turn(turn((10..15).map(note).collect()));
        assert_eq!(went_on.len(), 2, "what's new comes by itself, in order");
        assert_eq!(seqs(&copy), [1, 2, 5, 6, 7, 8, 9, 10, 11]);
    }

    fn threads(all: &[(u64, u64, bool)]) -> Index {
        let worker = DeviceId::made_at(1);
        let mut index = Index::default();
        let info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        index.workers.insert(worker, info);
        for &(id, seq, running) in all {
            let summary = Summary {
                seq,
                running,
                last_active_ms: id,
                ..summary("Fix the login page")
            };
            let listed = Listed {
                worker,
                project: ProjectId::made_at(1),
                summary,
            };
            index.threads.insert(thread(id), listed);
        }
        index
    }

    fn thread(id: u64) -> ThreadId {
        format!("{id:026}").parse().unwrap()
    }

    fn kept(early: usize) -> Kept {
        Kept {
            limits: Limits { early, ..LIMITS },
            ..Kept::default()
        }
    }

    #[test]
    fn likely_threads_are_wanted_once_and_again_when_they_come_to_rest() {
        let mut kept = kept(2);
        let index = threads(&[(1, 5, false), (2, 5, false), (3, 5, true)]);
        assert_eq!(kept.wanted(&index), [thread(3), thread(2)]);
        assert_eq!(kept.wanted(&index), [], "asked already");
        for id in [2, 3] {
            let copy = page(5, None, vec![vec![skipped(1, 5)]]).into();
            kept.keep(thread(id), Packed::pack(&copy).unwrap());
        }
        let went_on = threads(&[(2, 9, false), (3, 9, true)]);
        assert_eq!(kept.wanted(&went_on), [thread(2)], "not while it works");
        kept.open = Some(thread(3));
        let at_rest = threads(&[(2, 9, false), (3, 12, false)]);
        assert_eq!(kept.wanted(&at_rest), [], "the open one follows by itself");
    }

    #[test]
    fn a_pinned_thread_comes_first_and_an_archived_or_unreachable_one_never() {
        let mut kept = kept(5);
        let mut index = threads(&[(1, 5, false), (2, 5, false), (3, 5, false)]);
        let mut change = |id, change: fn(&mut Listed)| {
            change(index.threads.get_mut(&thread(id)).unwrap());
        };
        change(1, |listed| listed.summary.pinned = true);
        change(3, |listed| listed.worker = DeviceId::made_at(9));
        assert_eq!(kept.wanted(&index), [thread(1), thread(2)]);
    }

    #[test]
    fn a_copy_that_came_late_doesnt_replace_a_newer_or_open_one() {
        let copies = Copies::new(LIMITS);
        let copy = |seq| Copy::from(page(seq, None, vec![vec![skipped(1, seq)]]));
        copies.came(thread(1), &copy(9));
        copies.came(thread(1), &copy(5));
        assert_eq!(copies.with(thread(1), Copy::seq), Some(9));
        let open = copies.open(thread(1));
        copies.came(thread(1), &copy(12));
        assert_eq!(copies.with(thread(1), Copy::seq), None);
        copies.close(thread(1), open);
        assert_eq!(copies.with(thread(1), Copy::seq), Some(9));
    }

    #[test]
    fn a_closed_thread_comes_back_as_it_was() {
        let copies = Copies::new(LIMITS);
        let mut copy = Copy::from(page(10, None, vec![vec![note(1), skipped(2, 10)]]));
        copy.add(note(11)).unwrap();
        copies.close(thread(1), Some(copy.clone()));
        assert_eq!(copies.with(thread(1), Copy::seq), Some(11));
        assert_eq!(copies.open(thread(1)), Some(copy));
        assert_eq!(copies.open(thread(1)), None);
    }

    #[test]
    fn the_newest_turns_join_what_was_kept() {
        let kept = Copy::from(page(8, None, vec![vec![note(1)], vec![skipped(2, 8)]]));
        let newest = |turns| page(12, Some(9), turns);

        let mut next_to_it = kept.clone();
        assert!(next_to_it.put_newest(newest(vec![vec![skipped(9, 12)]])));
        assert_eq!(seqs(&next_to_it), [1, 2, 9]);
        assert_eq!((next_to_it.seq(), next_to_it.summary.seq), (12, 12));
        assert_eq!(next_to_it.before(), None);

        let mut over_it = kept.clone();
        assert!(over_it.put_newest(newest(vec![vec![skipped(2, 12)]])));
        assert_eq!(seqs(&over_it), [1, 2]);

        let mut after_a_gap = kept.clone();
        assert!(!after_a_gap.put_newest(newest(vec![vec![skipped(10, 12)]])));
        assert_eq!(after_a_gap, kept);
    }

    #[test]
    fn the_least_recently_used_goes_when_they_take_too_much() {
        let mut kept = kept(5);
        let large = Packed {
            seq: 1,
            bytes: vec![0; LIMITS.bytes / 2].into(),
        };
        for id in [1, 2, 1, 3] {
            kept.keep(thread(id), large.clone());
        }
        let mut left: Vec<_> = kept.copies.keys().copied().collect();
        left.sort();
        assert_eq!(left, [thread(1), thread(3)]);
        assert_eq!(kept.bytes(), LIMITS.bytes);
    }

    #[test]
    fn a_deleted_thread_goes_right_away() {
        let mut kept = kept(5);
        let index = threads(&[(1, 5, false), (2, 5, false)]);
        for id in kept.wanted(&index) {
            let copy = page(5, None, vec![vec![skipped(1, 5)]]).into();
            kept.keep(id, Packed::pack(&copy).unwrap());
        }
        kept.drop_deleted(&threads(&[(2, 5, false)]));
        assert_eq!(kept.copies.keys().collect::<Vec<_>>(), [&thread(2)]);
        assert_eq!(kept.asked.keys().collect::<Vec<_>>(), [&thread(2)]);
    }
}
