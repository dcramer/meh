use crate::{
    link::{Asked, Link},
    local::{
        Items, LocalStore, LogOf, Logged, Packed,
        collections::{Conversations, Icons, Picture, Pictures, Previews},
    },
};
use meh_link::{
    api::{
        ErrorCode, Index, Listed, TurnPage,
        threads::{GetVersion, ListTurns, Version},
    },
    client::ClientError,
    icons::sum_of,
};
use meh_proto::{
    cards::Kind,
    content::Data,
    event::Event,
    id::ThreadId,
    outline::Turn,
    thread::{ApplyError, Summary},
};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::Semaphore;

mod downloads;

use downloads::Downloads;
pub use downloads::{Holds, Mark, Now, Which};

const AT_ONCE: usize = 2;
const NEWEST_TURNS: usize = 5;
pub const TURNS_AT_FIRST: usize = 30;
pub const OLDER_TURNS: usize = 100;
const EARLY: usize = 200;
const PREVIEWS_AT_ONCE: usize = 6;
const THREADS_WITH_PREVIEWS: usize = 20;
const PREVIEWS_OF_EACH: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub summary: Summary,
    pub events: Vec<Event>,
    is_another_apps: bool,
}

impl From<TurnPage> for Copy {
    fn from(page: TurnPage) -> Self {
        Self {
            summary: page.summary,
            events: events_of(page.turns),
            is_another_apps: false,
        }
    }
}

fn newest(thread: ThreadId, limit: usize) -> ListTurns {
    ListTurns {
        thread,
        before: None,
        limit: Some(limit),
    }
}

struct Came {
    picture: Picture,
    is_original: bool,
}

async fn preview(link: &Link, which: Which) -> Result<Came, ClientError> {
    let Which { thread, blob, .. } = which;
    let asked = GetVersion {
        thread,
        blob,
        version: Version::Preview,
        from: 0,
        mark: String::new(),
    };
    let mut coming = link.passed(&asked).await?;
    let about = coming.about().clone();
    let mut bytes = vec![];
    while (bytes.len() as u64) < about.size {
        bytes.extend(coming.more().await?.ok_or(ClientError::Lost)?);
    }
    let mime = about.mime;
    Ok(Came {
        picture: Picture { mime, bytes },
        is_original: about.is_original,
    })
}

fn pictures_in(events: &[Event], thread: ThreadId) -> impl Iterator<Item = Which> {
    let blocks = events.iter().rev().flat_map(|event| event.kind.content());
    blocks.filter_map(move |block| {
        let (mime, Data::Blob { id, .. }, looks) = block.shown()? else {
            return None;
        };
        if !Kind::of_type(mime).has_preview() {
            return None;
        }
        Some(Which {
            thread,
            blob: *id,
            mark: looks.mark.as_deref().and_then(Mark::read),
            is_light: false,
        })
    })
}

fn events_of(turns: Vec<Turn>) -> Vec<Event> {
    turns.into_iter().flat_map(|turn| turn.events).collect()
}

impl Copy {
    pub fn starting(summary: Summary) -> Self {
        Self {
            summary,
            events: vec![],
            is_another_apps: false,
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

    pub fn goes_on_from(&self) -> u64 {
        match self.is_another_apps {
            true => 0,
            false => self.seq(),
        }
    }

    pub fn before(&self) -> Option<u64> {
        let first = self.events.first().map(|event| event.seq);
        first.filter(|first| *first > 1)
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
            let is_whole = newest.before().is_none();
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

impl From<Copy> for Logged<Packed<Summary>, Packed<Event>> {
    fn from(copy: Copy) -> Self {
        Self {
            head: Packed(copy.summary),
            entries: packed(copy.events),
            is_from_this_app: !copy.is_another_apps,
        }
    }
}

impl From<Logged<Packed<Summary>, Packed<Event>>> for Copy {
    fn from(its: Logged<Packed<Summary>, Packed<Event>>) -> Self {
        let entries = its.entries.into_iter();
        Self {
            summary: its.head.0,
            events: entries.map(|Packed(event)| event).collect(),
            is_another_apps: !its.is_from_this_app,
        }
    }
}

fn packed(events: Vec<Event>) -> Vec<Packed<Event>> {
    events.into_iter().map(Packed).collect()
}

pub struct Saves {
    thread: ThreadId,
    log: LogOf<Conversations>,
    copies: Copies,
}

impl Saves {
    pub fn starts_over(&self, copy: &Copy) {
        if !copy.events.is_empty() {
            self.log
                .replace(self.thread, copy.seq(), copy.clone().into());
        }
    }

    pub fn adds(&self, copy: &Copy, events: Vec<Event>) {
        if !events.is_empty() {
            let head = Packed(copy.summary.clone());
            let events = packed(events);
            self.log.join(self.thread, copy.seq(), head, events);
        }
    }

    pub fn fills_what_lacks(&self, copy: &Copy) {
        if self.log.lacks(self.thread) {
            self.starts_over(copy);
        }
    }

    pub fn are_past(&self) -> bool {
        self.log.is_past()
    }

    pub fn closes(self, copy: Option<Copy>) {
        if let Some(copy) = copy.filter(|copy| !copy.events.is_empty()) {
            self.log.replace(self.thread, copy.seq(), copy.into());
        }
    }
}

impl Drop for Saves {
    fn drop(&mut self) {
        let open = &mut self.copies.lock().open;
        if let Some(at) = open.iter().position(|open| *open == self.thread) {
            open.remove(at);
        }
    }
}

pub struct Stores {
    previews: Items<Previews>,
    pictures: Items<Pictures>,
}

impl Stores {
    fn of(local: &LocalStore) -> Self {
        Self {
            previews: local.items(),
            pictures: local.items(),
        }
    }

    fn preview(&self, key: &(ThreadId, String)) -> Option<Picture> {
        self.previews.get(key)
    }

    fn whole(&self, which: Which) -> Option<Picture> {
        let light = || self.pictures.get(&which.key());
        let original = self.original(which.original());
        original.or_else(|| which.is_light.then(light).flatten())
    }

    fn original(&self, which: Which) -> Option<Picture> {
        let key = which.key();
        let from_before_marks = |mark: Mark| {
            let unmarked = Which {
                mark: None,
                ..which
            };
            let kept = self.pictures.get(&unmarked.key())?;
            mark.is_of(&kept.bytes).then_some(kept)
        };
        let is_whole = |mark: Mark| {
            let preview = self.previews.get(&key)?;
            mark.is_of(&preview.bytes).then_some(preview)
        };
        self.pictures
            .get(&key)
            .or_else(|| which.mark.and_then(is_whole))
            .or_else(|| which.mark.and_then(from_before_marks))
    }

    fn keeps(&self, which: Which, came: &Came) {
        let key = which.key();
        self.previews.put(&key, came.picture.clone());
        let is_it = |mark: Mark| mark.is_of(&came.picture.bytes);
        if came.is_original && which.mark.is_none_or(is_it) {
            self.pictures.put(&key, came.picture.clone());
        }
    }
}

struct Kept {
    local: LocalStore,
    downloads: Downloads,
    early: usize,
    round: u64,
    open: Vec<ThreadId>,
    asked: HashMap<ThreadId, u64>,
    next: VecDeque<ThreadId>,
    asking: usize,
    brings_previews: bool,
    likeliest: Vec<ThreadId>,
    pictures: VecDeque<Which>,
}

#[derive(Clone)]
pub struct Copies {
    kept: Arc<Mutex<Kept>>,
    asks_previews: Arc<Semaphore>,
    asks_ahead: Arc<Semaphore>,
}

impl Copies {
    pub fn on(local: &LocalStore) -> Self {
        let copies = Self::ahead(local, EARLY);
        copies.lock().brings_previews = true;
        copies
    }

    pub fn ahead(local: &LocalStore, early: usize) -> Self {
        Self {
            kept: Arc::new(Mutex::new(Kept::on(local, early))),
            asks_previews: Arc::new(Semaphore::new(PREVIEWS_AT_ONCE)),
            asks_ahead: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn moves_to(&self, local: &LocalStore) {
        let mut kept = self.lock();
        kept.local = local.clone();
        kept.leaves();
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub fn is_cleared(&self) {
        self.local().clear();
    }

    fn local(&self) -> LocalStore {
        self.lock().local.clone()
    }

    pub fn open(&self, thread: ThreadId) -> (Option<Copy>, Saves) {
        let log = self.local().log();
        self.lock().open.push(thread);
        let copy = log.read(thread).map(Copy::from);
        let saves = Saves {
            thread,
            log,
            copies: self.clone(),
        };
        (copy, saves)
    }

    pub fn keep(&self, thread: ThreadId, copy: Copy) {
        let (_, saves) = self.open(thread);
        saves.closes(Some(copy));
    }

    pub fn hold(&self, link: &Link, which: Which) -> Holds {
        let kept = self.lock();
        let folder = kept.local.folder_for_parts();
        kept.downloads
            .hold(link, which, Stores::of(&kept.local), folder)
    }

    pub fn holds_again(&self, link: &Link, which: Which) -> Holds {
        self.lock().downloads.again(&which.key());
        self.hold(link, which)
    }

    pub fn whole(&self, link: &Link, which: Which) -> Asked<Picture> {
        link.run(self.hold(link, which).whole())
    }

    fn is_here(&self, which: Which) -> Option<Picture> {
        let (stores, downloads) = {
            let kept = self.lock();
            (Stores::of(&kept.local), kept.downloads.clone())
        };
        let key = which.key();
        let here = || downloads.here(&key).map(|its| (*its).clone());
        let original = || here().or_else(|| stores.pictures.get(&key));
        let looks_the_same = |its: &Picture| Kind::of_type(&its.mime) == Kind::Picture;
        stores
            .preview(&key)
            .or_else(|| original().filter(looks_the_same))
    }

    pub fn preview(&self, link: &Link, which: Which) -> Asked<Picture> {
        let (copies, asks) = (self.clone(), link.clone());
        let stores = Stores::of(&self.local());
        link.run(async move {
            if let Some(here) = copies.is_here(which) {
                return Ok(here);
            }
            copies.brings_preview(&asks, which, &stores).await
        })
    }

    async fn brings_preview(
        &self,
        link: &Link,
        which: Which,
        stores: &Stores,
    ) -> Result<Picture, ClientError> {
        let _turn = self.asks_previews.acquire().await;
        let came = preview(link, which).await.map_err(|why| match why {
            ClientError::Refused {
                code: ErrorCode::Gone,
                message,
            } if stores.whole(which.light()).is_some() => ClientError::Refused {
                code: ErrorCode::NoPreview,
                message,
            },
            why => why,
        })?;
        stores.keeps(which, &came);
        Ok(came.picture)
    }

    pub fn has_sent(&self, thread: ThreadId, mark: Mark, picture: Picture) {
        let key = (thread, mark.to_string());
        self.local().items::<Pictures>().put(&key, picture);
    }

    pub fn pictures_here(&self, thread: ThreadId) -> BTreeSet<String> {
        let local = self.local();
        let previews = local.items::<Previews>().names(thread);
        previews
            .into_iter()
            .chain(local.items::<Pictures>().names(thread))
            .collect()
    }

    pub fn icon(&self, link: &Link, sum: String) -> Asked<Vec<u8>> {
        let (icons, asks) = (self.local().items::<Icons>(), link.clone());
        link.run(async move {
            if let Some(kept) = icons.get(&sum).filter(|icon| sum_of(icon) == sum) {
                return Ok(kept);
            }
            let icon = asks.icon(sum.clone()).await?;
            icons.put(&sum, icon.clone());
            Ok(icon)
        })
    }

    pub fn forget(&self) {
        self.lock().leaves();
    }

    pub fn is_back(&self) {
        self.lock().asked.clear();
    }

    pub fn keep_up(&self, link: &Link, index: &Index) {
        let (more, round) = {
            let mut kept = self.lock();
            kept.drop_deleted(index);
            kept.next = kept.wanted(index).into();
            let more = AT_ONCE.min(kept.next.len()).saturating_sub(kept.asking);
            kept.asking += more;
            (more, kept.round)
        };
        for _ in 0..more {
            let (copies, asks) = (self.clone(), link.clone());
            link.spawn(async move {
                while let Some((thread, log)) = copies.next(round) {
                    copies.bring(&asks, thread, log).await;
                }
                let _turn = copies.asks_ahead.acquire().await;
                while let Some((which, stores)) = copies.next_picture(round) {
                    if copies.is_here(which).is_none() {
                        let _ = copies.brings_preview(&asks, which, &stores).await;
                    }
                }
            });
        }
    }

    async fn bring(&self, link: &Link, thread: ThreadId, log: LogOf<Conversations>) {
        let kept = log.read(thread).filter(|kept| kept.is_from_this_app);
        if let Some(mut copy) = kept.map(Copy::from) {
            let Ok(newest) = link.ask(newest(thread, NEWEST_TURNS)).await else {
                return;
            };
            if copy.put_newest(newest) {
                return self.came(thread, &log, copy);
            }
        }
        if let Ok(page) = link.ask(newest(thread, TURNS_AT_FIRST)).await {
            self.came(thread, &log, page.into());
        }
    }

    fn next(&self, round: u64) -> Option<(ThreadId, LogOf<Conversations>)> {
        let mut kept = self.lock();
        if kept.round != round {
            return None;
        }
        let next = kept.next.pop_front();
        if next.is_none() {
            kept.asking -= 1;
        }
        next.map(|thread| (thread, kept.local.log()))
    }

    fn next_picture(&self, round: u64) -> Option<(Which, Stores)> {
        let mut kept = self.lock();
        let is_last = kept.round == round && kept.asking == 0;
        let next = is_last.then(|| kept.pictures.pop_front()).flatten()?;
        Some((next, Stores::of(&kept.local)))
    }

    fn came(&self, thread: ThreadId, log: &LogOf<Conversations>, copy: Copy) {
        if !copy.events.is_empty() {
            self.lock().wants_previews(thread, &copy.events);
            log.replace(thread, copy.seq(), copy.into());
        }
    }
}

impl Default for Copies {
    fn default() -> Self {
        Self::on(&LocalStore::memory())
    }
}

impl Kept {
    fn on(local: &LocalStore, early: usize) -> Self {
        Self {
            local: local.clone(),
            downloads: Downloads::default(),
            early,
            round: 0,
            open: vec![],
            asked: HashMap::new(),
            next: VecDeque::new(),
            asking: 0,
            brings_previews: false,
            likeliest: vec![],
            pictures: VecDeque::new(),
        }
    }

    fn leaves(&mut self) {
        self.downloads = Downloads::default();
        self.round += 1;
        self.asking = 0;
        self.asked.clear();
        self.next.clear();
        self.likeliest.clear();
        self.pictures.clear();
    }

    fn wants_previews(&mut self, thread: ThreadId, events: &[Event]) {
        if self.brings_previews && self.likeliest.contains(&thread) {
            self.pictures.retain(|which| which.thread != thread);
            let newest = pictures_in(events, thread).take(PREVIEWS_OF_EACH);
            self.pictures.extend(newest);
        }
    }

    fn drop_deleted(&mut self, index: &Index) {
        self.asked
            .retain(|thread, _| index.threads.contains_key(thread));
    }

    fn wanted(&mut self, index: &Index) -> Vec<ThreadId> {
        let is_online = |listed: &Listed| index.device(listed.worker).is_online();
        let likely = |listed: &Listed| {
            let summary = &listed.summary;
            let first = summary.pinned || listed.status.needs.is_some();
            (first, summary.last_active_ms)
        };
        let threads = index.threads.iter();
        let mut threads: Vec<_> = threads
            .filter(|(_, listed)| listed.summary.archived.is_none() && is_online(listed))
            .collect();
        threads.sort_by_key(|(_, listed)| std::cmp::Reverse(likely(listed)));
        threads.truncate(self.early);
        let likeliest = threads.iter().take(THREADS_WITH_PREVIEWS);
        self.likeliest = likeliest.map(|(thread, _)| **thread).collect();
        let cursors = self.local.log::<Conversations>().cursors();
        threads.retain(|(thread, listed)| {
            self.is_behind(**thread, cursors.get(thread).copied(), listed)
        });
        for (thread, listed) in &threads {
            self.asked.insert(**thread, listed.summary.seq);
        }
        threads.into_iter().map(|(thread, _)| *thread).collect()
    }

    fn is_behind(&self, thread: ThreadId, cursor: Option<u64>, now: &Listed) -> bool {
        let is_waiting = self.next.contains(&thread);
        let was_asked = self
            .asked
            .get(&thread)
            .is_some_and(|seq| *seq >= now.summary.seq);
        if self.open.contains(&thread) || (was_asked && !is_waiting) {
            return false;
        }
        cursor.is_none_or(|seq| seq < now.summary.seq && !now.status.works())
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
    use meh_testing::Pretend as _;

    fn note(seq: u64) -> Event {
        let text = seq.to_string();
        Event {
            seq,
            at_ms: seq,
            kind: EventKind::note(text),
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
            checked_out: None,
        }
    }

    fn page(seq: u64, before: Option<u64>, turns: Vec<Vec<Event>>) -> TurnPage {
        let mut summary = summary("Fix the login page");
        summary.seq = seq;
        TurnPage {
            summary,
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
            let mut summary = summary("Fix the login page");
            (summary.seq, summary.last_active_ms) = (seq, id);
            summary.pretend("running", running);
            let listed = Listed::new(worker, ProjectId::made_at(1), summary);
            index.threads.insert(thread(id), listed);
        }
        index
    }

    fn thread(id: u64) -> ThreadId {
        format!("{id:026}").parse().unwrap()
    }

    fn kept(early: usize) -> Kept {
        Kept::on(&LocalStore::memory(), early)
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
    fn likely_threads_are_wanted_once_and_again_when_they_come_to_rest() {
        let mut kept = kept(2);
        let index = threads(&[(1, 5, false), (2, 5, false), (3, 5, true)]);
        assert_eq!(kept.wanted(&index), [thread(3), thread(2)]);
        assert_eq!(kept.wanted(&index), [], "asked already");
        let log = kept.local.log::<Conversations>();
        for id in [2, 3] {
            log.replace(thread(id), 5, talk(1..=5).into());
        }
        let went_on = threads(&[(2, 9, false), (3, 9, true)]);
        assert_eq!(kept.wanted(&went_on), [thread(2)], "not while it works");
        kept.open = vec![thread(3)];
        let at_rest = threads(&[(2, 9, false), (3, 12, false)]);
        assert_eq!(kept.wanted(&at_rest), [], "the open one follows by itself");
        kept.drop_deleted(&threads(&[(2, 9, false)]));
        assert!(kept.asked.keys().eq([&thread(2)]));
    }

    fn talk(seqs: std::ops::RangeInclusive<u64>) -> Copy {
        let last = *seqs.end();
        page(last, None, vec![seqs.map(note).collect()]).into()
    }

    #[test]
    fn a_copy_that_came_late_doesnt_replace_a_newer_one() {
        let copies = Copies::default();
        let came = |seq| {
            let log = copies.local().log();
            copies.came(thread(1), &log, talk(1..=seq));
        };
        let now = || {
            let (copy, saves) = copies.open(thread(1));
            saves.closes(None);
            copy.map(|copy| copy.seq())
        };
        came(9);
        came(5);
        assert_eq!(now(), Some(9));
        let (copy, saves) = copies.open(thread(1));
        came(12);
        saves.closes(copy);
        assert_eq!(now(), Some(12));
    }

    #[test]
    fn what_the_janitor_let_go_is_fetched_again_once_the_gateway_is_back() {
        let copies = Copies::default();
        copies.keep(thread(1), talk(1..=5));
        let index = threads(&[(1, 5, false)]);
        assert_eq!(copies.lock().wanted(&index), []);
        copies.local().threads_are(BTreeSet::new());
        copies.is_back();
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
    }

    #[test]
    fn a_window_that_closed_isnt_open_anymore_however_it_closed() {
        let copies = Copies::default();
        let index = threads(&[(1, 5, false)]);
        let two = [copies.open(thread(1)).1, copies.open(thread(1)).1];
        for saves in two {
            assert_eq!(copies.lock().wanted(&index), []);
            drop(saves);
        }
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
    }

    #[test]
    fn whoever_asks_a_gateway_never_gets_the_next_ones_threads() {
        let copies = Copies::default();
        let begins = || {
            let mut kept = copies.lock();
            kept.asking += 1;
            kept.next = [thread(1), thread(2)].into();
            kept.round
        };
        let before = begins();
        assert!(copies.next(before).is_some());
        for leaves in [Copies::forget, |its: &Copies| {
            its.moves_to(&LocalStore::memory());
        }] {
            let before = begins();
            leaves(&copies);
            let now = begins();
            assert!(copies.next(before).is_none());
            assert_eq!(copies.lock().asking, 1, "it doesn't count anymore");
            assert!(copies.next(now).is_some());
        }
    }

    fn small(mark: Option<Mark>) -> (Which, Came) {
        let which = Which {
            thread: thread(1),
            blob: meh_proto::id::BlobId::made_at(1),
            mark,
            is_light: false,
        };
        let came = Came {
            picture: Picture {
                mime: "image/png".into(),
                bytes: b"small".into(),
            },
            is_original: true,
        };
        (which, came)
    }

    #[test]
    fn a_small_picture_that_came_as_its_preview_isnt_fetched_again_when_its_opened() {
        for (mark, is_here) in [
            (None, true),
            (Mark::read(&sum_of(b"small")), true),
            (Mark::read(&sum_of(b"a large one")), false),
        ] {
            let stores = Stores::of(&LocalStore::memory());
            let (which, came) = small(mark);
            stores.keeps(which, &came);
            assert_eq!(stores.original(which), is_here.then_some(came.picture));
        }
    }

    #[test]
    fn a_picture_that_comes_after_its_gateway_was_left_isnt_kept() {
        let copies = Copies::default();
        let stores = Stores::of(&copies.local());
        let before = copies.lock().downloads.clone();
        copies.local().clear();
        copies.forget();
        let (which, came) = small(None);
        stores.keeps(which, &came);
        assert_eq!(copies.is_here(which), None);
        assert!(!copies.lock().downloads.is_same(&before));
    }

    #[test]
    fn a_turn_thats_running_is_there_after_a_crash() {
        let folder = meh_testing::Folder::new();
        let local = LocalStore::open(&folder);
        let (none, saves) = Copies::on(&local).open(thread(1));
        assert_eq!(none, None);
        let mut copy = talk(3..=5);
        saves.starts_over(&copy);
        copy.add(note(6)).unwrap();
        saves.adds(&copy, vec![note(6)]);
        let older = copy.put_older(page(6, None, vec![vec![note(1), note(2)]]));
        saves.adds(&copy, older);
        local.waits();

        let again = Copies::on(&LocalStore::open(&folder));
        let cursors = again.local().log::<Conversations>().cursors();
        assert_eq!(cursors, [(thread(1), 6)].into());
        assert_eq!(again.open(thread(1)).0, Some(copy));
    }

    #[test]
    fn what_another_version_kept_is_shown_but_fetched_from_the_start() {
        let copies = Copies::default();
        let mut copy = talk(1..=9);
        copy.is_another_apps = true;
        copies.keep(thread(1), copy);
        let index = threads(&[(1, 9, false)]);
        let (copy, saves) = copies.open(thread(1));
        let mut copy = copy.unwrap();
        assert_eq!((copy.seq(), copy.goes_on_from()), (9, 0));
        copy.add(note(10)).unwrap();
        saves.adds(&copy, vec![note(10)]);
        saves.closes(Some(copy));
        assert_eq!(copies.lock().wanted(&index), [thread(1)]);
        assert_eq!(copies.open(thread(1)).0.unwrap().goes_on_from(), 0);
    }

    #[test]
    fn a_thread_that_was_open_when_the_gateway_was_left_isnt_kept_again() {
        let copies = Copies::default();
        copies.keep(thread(1), talk(1..=3));
        let (copy, saves) = copies.open(thread(1));
        copies.local().clear();
        copies.forget();
        saves.closes(copy);
        assert_eq!(copies.open(thread(1)).0, None);
    }

    #[test]
    fn what_couldnt_be_added_is_saved_whole_once_it_rests() {
        let copies = Copies::default();
        let (_, saves) = copies.open(thread(1));
        let mut copy = talk(1..=3);
        saves.starts_over(&copy);
        copies.local().threads_are(BTreeSet::new());
        copy.add(note(4)).unwrap();
        saves.adds(&copy, vec![note(4)]);
        assert_eq!(copies.open(thread(1)).0, None);
        saves.fills_what_lacks(&copy);
        assert_eq!(copies.open(thread(1)).0, Some(copy));
    }
}
