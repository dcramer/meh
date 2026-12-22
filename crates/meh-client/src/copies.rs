use crate::{
    board::kept_index,
    cache::{Cache, Key, Shelf, pack, unpack},
    known,
    link::{Asked, Link},
};
use meh_link::{
    api::{
        Index, Listed, TurnPage,
        threads::{GetBlob, ListTurns},
    },
    client::ClientError,
    icons::sum_of,
    release::VERSION,
};
use meh_proto::{
    event::Event,
    extension::Package,
    id::{BlobId, ThreadId},
    outline::Turn,
    thread::{ApplyError, Summary},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, channel},
    },
};

const AT_ONCE: usize = 2;
const NEWEST_TURNS: usize = 5;
pub const TURNS_AT_FIRST: usize = 30;
pub const OLDER_TURNS: usize = 100;
const EARLY: usize = 200;
const ICON_BYTES: u64 = 1024 * 1024;
const PACKAGE_BYTES: u64 = 16 * 1024 * 1024;
const MOST_IN_MEMORY: u64 = 64 * 1024 * 1024;
const THREADS_SHARE: u64 = 12;
const ANSWERS_SHARE: u64 = 6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copy {
    pub summary: Summary,
    pub events: Vec<Event>,
    before: Option<u64>,
    #[serde(skip)]
    is_another_apps: bool,
}

impl From<TurnPage> for Copy {
    fn from(page: TurnPage) -> Self {
        Self {
            summary: page.summary,
            events: events_of(page.turns),
            before: page.before,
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

async fn picture(
    link: Link,
    thread: ThreadId,
    blob: BlobId,
) -> Result<(String, Vec<u8>), ClientError> {
    let file = link.file(GetBlob { thread, blob }).await?;
    Ok((file.mime, file.bytes.0))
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub early: usize,
    pub bytes: usize,
    pub pictures: u64,
    pub answers: u64,
}

impl Limits {
    pub fn within(all_bytes: u64) -> Self {
        let fixed = ICON_BYTES + PACKAGE_BYTES + kept_index::KEPT_BYTES;
        let answers = (all_bytes / ANSWERS_SHARE).min(known::MOST_BYTES_ON_DISK);
        let threads = (all_bytes / THREADS_SHARE).min(MOST_IN_MEMORY);
        Self {
            early: EARLY,
            bytes: threads as usize,
            pictures: all_bytes.saturating_sub(fixed + answers + threads),
            answers,
        }
    }
}

#[derive(Clone, PartialEq)]
struct Packed {
    goes_on_from: u64,
    is_another_apps: bool,
    bytes: Box<[u8]>,
}

impl Packed {
    fn pack(copy: &Copy) -> Option<Self> {
        Some(Self {
            goes_on_from: copy.goes_on_from(),
            is_another_apps: copy.is_another_apps,
            bytes: pack(copy)?.into(),
        })
    }

    fn unpack(&self) -> Option<Copy> {
        Some(Copy {
            is_another_apps: self.is_another_apps,
            ..unpack(&self.bytes)?
        })
    }

    fn to_file(&self, app: &str) -> Vec<u8> {
        let app = match self.is_another_apps {
            true => "",
            false => app,
        };
        let seq = self.goes_on_from.to_le_bytes();
        [app.as_bytes(), b"\n", &seq, &*self.bytes].concat()
    }

    fn from_file(file: &[u8], app: &str) -> Option<Self> {
        let end = file.iter().position(|byte| *byte == b'\n')?;
        let (seq, bytes) = file[end + 1..].split_first_chunk()?;
        let is_another_apps = file[..end] != *app.as_bytes();
        Some(Self {
            goes_on_from: match is_another_apps {
                true => 0,
                false => u64::from_le_bytes(*seq),
            },
            is_another_apps,
            bytes: bytes.into(),
        })
    }
}

#[derive(Clone)]
struct Disk {
    threads: Shelf,
    pictures: Shelf,
    icons: Shelf,
    packages: Shelf,
}

impl Disk {
    fn threads(&self) -> Vec<(ThreadId, Packed)> {
        let files = self.threads.oldest_first().into_iter();
        files
            .filter_map(|(name, file)| {
                Some((name.parse().ok()?, Packed::from_file(&file, VERSION)?))
            })
            .collect()
    }

    fn picture(&self, thread: ThreadId, blob: BlobId) -> Option<(String, Vec<u8>)> {
        let file = self.pictures.get((thread, blob))?;
        let end = file.iter().position(|byte| *byte == b'\n')?;
        let mime = String::from_utf8(file[..end].to_vec()).ok()?;
        Some((mime, file[end + 1..].to_vec()))
    }

    fn keep_picture(&self, thread: ThreadId, blob: BlobId, mime: &str, bytes: &[u8]) {
        let file = [mime.as_bytes(), b"\n", bytes].concat();
        self.pictures.put((thread, blob), file);
    }

    fn icon(&self, sum: &str) -> Option<Vec<u8>> {
        let icon = self.icons.get(Key::of_sum(sum)?)?;
        (sum_of(&icon) == sum).then_some(icon)
    }

    fn keep_icon(&self, sum: &str, icon: &[u8]) {
        if let Some(key) = Key::of_sum(sum) {
            self.icons.put(key, icon.to_vec());
        }
    }

    fn package(&self, mark: &str) -> Option<Package> {
        let file = self.packages.get(Key::of_sum(mark)?)?;
        let package: Package = serde_json::from_slice(&file).ok()?;
        (package.mark() == mark).then_some(package)
    }

    fn keep_package(&self, mark: &str, package: &Package) {
        let file = serde_json::to_vec(package).ok();
        if let Some((key, file)) = Key::of_sum(mark).zip(file) {
            self.packages.put(key, file);
        }
    }

    fn remove(&self, thread: ThreadId) {
        self.threads.remove(thread);
        self.pictures.remove(thread);
    }

    fn only(&self, index: &Index) {
        self.threads.only(index.threads.keys().copied());
        self.pictures.only(index.threads.keys().copied());
        let icons = index.icons.values();
        self.icons
            .only(icons.filter_map(|icon| Key::of_sum(&icon.sum)));
        let kept = index.state.extensions.values();
        self.packages
            .only(kept.filter_map(|kept| Key::of_sum(&kept.mark)));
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
    disk: Option<Disk>,
    is_forgotten: bool,
    from_disk: Option<Receiver<Vec<(ThreadId, Packed)>>>,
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

    pub fn on_disk(limits: Limits, cache: &Cache) -> Self {
        let disk = Disk {
            threads: cache.shelf("threads", limits.bytes as u64),
            pictures: cache.shelf("pictures", limits.pictures),
            icons: cache.shelf("icons", ICON_BYTES),
            packages: cache.shelf("packages", PACKAGE_BYTES),
        };
        let (found, from_disk) = channel();
        let reading = disk.clone();
        std::thread::spawn(move || found.send(reading.threads()));
        Self(Arc::new(Mutex::new(Kept {
            limits,
            disk: Some(disk),
            from_disk: Some(from_disk),
            ..Kept::default()
        })))
    }

    pub fn set_limits(&self, limits: Limits) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.limits == limits {
            return;
        }
        kept.limits = limits;
        if let Some(disk) = &kept.disk {
            disk.threads.set_most(limits.bytes as u64);
            disk.pictures.set_most(limits.pictures);
        }
        kept.make_room();
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = kept.from_disk.take().and_then(|found| found.recv().ok());
        for (thread, packed) in found.into_iter().flatten() {
            kept.hold(thread, packed);
        }
        kept
    }

    fn disk(&self) -> Option<Disk> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.disk.clone().filter(|_| !kept.is_forgotten)
    }

    pub fn open(&self, thread: ThreadId) -> Option<Copy> {
        let packed = {
            let mut kept = self.lock();
            kept.open = Some(thread);
            kept.used(thread)
        };
        packed.and_then(|packed| packed.unpack())
    }

    pub fn close(&self, thread: ThreadId, copy: Option<Copy>) {
        if let Some(copy) = copy {
            self.keep(thread, &copy);
        }
        let mut kept = self.lock();
        kept.open = kept.open.filter(|open| *open != thread);
    }

    pub fn keep(&self, thread: ThreadId, copy: &Copy) {
        let packed = Packed::pack(copy).filter(|_| !copy.events.is_empty());
        if let Some(packed) = packed {
            self.lock().keep(thread, packed);
        }
    }

    pub fn blob(&self, link: &Link, thread: ThreadId, blob: BlobId) -> Asked<(String, Vec<u8>)> {
        let Some(disk) = self.disk() else {
            return link.run(picture(link.clone(), thread, blob));
        };
        let asks = link.clone();
        link.run(async move {
            if let Some(kept) = disk.picture(thread, blob) {
                return Ok(kept);
            }
            let (mime, bytes) = picture(asks, thread, blob).await?;
            disk.keep_picture(thread, blob, &mime, &bytes);
            Ok((mime, bytes))
        })
    }

    pub fn icon(&self, link: &Link, sum: String) -> Asked<Vec<u8>> {
        let Some(disk) = self.disk() else {
            return link.icon(sum);
        };
        let asks = link.clone();
        link.run(async move {
            if let Some(kept) = disk.icon(&sum) {
                return Ok(kept);
            }
            let icon = asks.icon(sum.clone()).await?;
            disk.keep_icon(&sum, &icon);
            Ok(icon)
        })
    }

    pub fn package(&self, link: &Link, mark: String) -> Asked<Package> {
        let Some(disk) = self.disk() else {
            return link.package(mark);
        };
        let asks = link.clone();
        link.run(async move {
            if let Some(kept) = disk.package(&mark) {
                return Ok(kept);
            }
            let package = asks.package(mark.clone()).await?;
            disk.keep_package(&mark, &package);
            Ok(package)
        })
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
        kept.is_forgotten = true;
    }

    pub fn is_back(&self, index: &Index) {
        let mut kept = self.lock();
        kept.asked.clear();
        kept.is_forgotten = false;
        if let Some(disk) = &kept.disk {
            disk.only(index);
        }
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
        let kept = self.packed(thread).filter(|kept| !kept.is_another_apps);
        if let Some(mut copy) = kept.and_then(|packed| packed.unpack()) {
            let Ok(newest) = link.ask(newest(thread, NEWEST_TURNS)).await else {
                return;
            };
            if copy.put_newest(newest) {
                return self.came(thread, &copy);
            }
        }
        if let Ok(page) = link.ask(newest(thread, TURNS_AT_FIRST)).await {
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
        let known = kept.copies.get(&thread);
        let known = known.map(|(known, _)| known.goes_on_from);
        if kept.open != Some(thread) && known < Some(packed.goes_on_from) {
            kept.keep(thread, packed);
        }
    }
}

impl Kept {
    fn keep(&mut self, thread: ThreadId, packed: Packed) {
        if self.is_forgotten {
            return;
        }
        if let Some(disk) = &self.disk {
            let before = self.copies.get(&thread).map(|(before, _)| before);
            match before == Some(&packed) {
                true => disk.threads.used(thread),
                false => disk.threads.put(thread, packed.to_file(VERSION)),
            }
        }
        self.hold(thread, packed);
    }

    fn used(&mut self, thread: ThreadId) -> Option<Packed> {
        self.uses += 1;
        let (packed, used) = self.copies.get_mut(&thread)?;
        *used = self.uses;
        Some(packed.clone())
    }

    fn hold(&mut self, thread: ThreadId, packed: Packed) {
        self.uses += 1;
        self.copies.insert(thread, (packed, self.uses));
        self.make_room();
    }

    fn make_room(&mut self) {
        while self.bytes() > self.limits.bytes {
            let oldest = self.copies.iter().min_by_key(|(_, (_, used))| *used);
            let Some(oldest) = oldest.map(|(thread, _)| *thread) else {
                return;
            };
            self.drop_copy(oldest);
        }
    }

    fn drop_copy(&mut self, thread: ThreadId) {
        self.copies.remove(&thread);
        if let Some(disk) = &self.disk {
            disk.remove(thread);
        }
    }

    fn bytes(&self) -> usize {
        let copies = self.copies.values();
        copies.map(|(packed, _)| packed.bytes.len()).sum()
    }

    fn drop_deleted(&mut self, index: &Index) {
        let is_there = |thread: &ThreadId| index.threads.contains_key(thread);
        let kept = self.copies.keys().copied();
        let gone: Vec<_> = kept.filter(|thread| !is_there(thread)).collect();
        gone.into_iter().for_each(|thread| self.drop_copy(thread));
        self.asked.retain(|thread, _| is_there(thread));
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
        threads.truncate(self.limits.early);
        threads.retain(|(thread, listed)| self.is_behind(**thread, listed));
        for (thread, listed) in &threads {
            self.asked.insert(**thread, listed.summary.seq);
        }
        threads.into_iter().map(|(thread, _)| *thread).collect()
    }

    fn is_behind(&self, thread: ThreadId, now: &Listed) -> bool {
        let is_waiting = self.next.contains(&thread);
        let was_asked = self
            .asked
            .get(&thread)
            .is_some_and(|seq| *seq >= now.summary.seq);
        if self.open == Some(thread) || (was_asked && !is_waiting) {
            return false;
        }
        match self.copies.get(&thread) {
            Some((packed, _)) => packed.goes_on_from < now.summary.seq && !now.status.works(),
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cache::tests::Folder, sidebar::tests::summary};
    use meh_link::{api::WorkerInfo, icons::Icon};
    use meh_proto::{
        event::EventKind,
        id::{DeviceId, ProjectId},
        outline::Skipped,
    };
    use meh_testing::Pretend as _;

    const LIMITS: Limits = Limits {
        early: 5,
        bytes: 1000,
        pictures: 1000,
        answers: 1000,
    };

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
    fn all_thats_kept_fits_in_what_you_choose() {
        let mb = 1_000_000;
        let all = [100, 200, 500, 2000].map(|all| Limits::within(all * mb));
        let threads = all.map(|limits| limits.bytes as u64 / mb);
        assert_eq!(threads, [8, 16, 41, 67], "these are also in memory");
        let pictures = all.map(|limits| limits.pictures / mb);
        assert_eq!(pictures, [48, 123, 398, 1873]);
        let answers = all.map(|limits| limits.answers / mb);
        assert_eq!(answers, [16, 33, 33, 33]);
    }

    #[test]
    fn a_smaller_limit_applies_at_once_and_a_bigger_one_loses_nothing() {
        let folder = Folder::new();
        let cache = folder.cache();
        let copies = Copies::on_disk(LIMITS, &cache);
        let (one, two) = (BlobId::made_at(1), BlobId::made_at(2));
        let disk = copies.disk().unwrap();
        let pictures = |limit| {
            copies.set_limits(Limits {
                pictures: limit,
                ..LIMITS
            });
            cache.flush();
            [one, two].map(|blob| disk.picture(thread(1), blob).is_some())
        };
        disk.keep_picture(thread(1), one, "image/png", &[0; 400]);
        disk.keep_picture(thread(1), two, "image/png", &[0; 400]);
        assert_eq!(pictures(5000), [true, true]);
        let left = pictures(500);
        assert_eq!(left.iter().filter(|is_there| **is_there).count(), 1);
        assert_eq!(pictures(100), [false, false]);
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
        assert_eq!(copies.with(thread(1), Copy::seq), Some(9));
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
        assert_eq!(copies.open(thread(2)), None);
    }

    #[test]
    fn an_app_that_starts_again_still_has_its_threads() {
        let folder = Folder::new();
        let index = threads(&[(1, 10, false)]);
        let copy = Copy::from(page(10, None, vec![vec![note(1), skipped(2, 10)]]));
        let cache = folder.cache();
        Copies::on_disk(LIMITS, &cache).keep(thread(1), &copy);
        cache.flush();

        let reopened = folder.cache();
        let again = Copies::on_disk(LIMITS, &reopened);
        assert_eq!(again.open(thread(1)), Some(copy));
        again.close(thread(1), None);
        assert_eq!(again.lock().wanted(&index), [], "nothing to fetch again");

        again.lock().drop_deleted(&threads(&[]));
        reopened.flush();
        let after = Copies::on_disk(LIMITS, &folder.cache());
        assert_eq!(after.open(thread(1)), None);
    }

    #[test]
    fn what_another_version_kept_is_shown_but_fetched_from_the_start() {
        let copy = Copy::from(page(10, None, vec![vec![note(1), skipped(2, 10)]]));
        let file = Packed::pack(&copy).unwrap().to_file("0.1.0");
        let kept = Packed::from_file(&file, "0.2.0").unwrap();
        let shown = kept.unpack().unwrap();
        assert_eq!(seqs(&shown), seqs(&copy));
        assert_eq!((shown.seq(), shown.goes_on_from()), (10, 0));

        let kept_again = Packed::pack(&shown).unwrap().to_file("0.2.0");
        let again = Packed::from_file(&kept_again, "0.2.0").unwrap();
        assert!(again.is_another_apps, "showing it doesn't make it whole");

        let index = threads(&[(1, 10, false)]);
        let mut kept = kept_of(again);
        assert_eq!(kept.wanted(&index), [thread(1)]);
    }

    fn kept_of(packed: Packed) -> Kept {
        let mut its = kept(5);
        its.hold(thread(1), packed);
        its
    }

    #[test]
    fn a_thread_thats_still_open_when_all_is_forgotten_isnt_kept_again() {
        let copies = Copies::new(LIMITS);
        let copy = Copy::from(page(10, None, vec![vec![skipped(1, 10)]]));
        copies.open(thread(1));
        copies.forget();
        copies.close(thread(1), Some(copy.clone()));
        assert_eq!(copies.with(thread(1), Copy::seq), None);
        copies.is_back(&threads(&[(1, 10, false)]));
        copies.keep(thread(1), &copy);
        assert_eq!(copies.with(thread(1), Copy::seq), Some(10));
    }

    #[test]
    fn a_picture_comes_back_as_it_was() {
        let folder = Folder::new();
        let cache = folder.cache();
        let copies = Copies::on_disk(LIMITS, &cache);
        let disk = copies.disk().unwrap();
        let blob = BlobId::made_at(1);
        disk.keep_picture(thread(1), blob, "image/png", b"a\nb");
        cache.flush();
        let kept = disk.picture(thread(1), blob);
        assert_eq!(kept, Some(("image/png".into(), b"a\nb".to_vec())));
    }

    #[test]
    fn an_icon_comes_back_only_as_it_was_and_while_its_used() {
        let folder = Folder::new();
        let cache = folder.cache();
        let copies = Copies::on_disk(LIMITS, &cache);
        let disk = copies.disk().unwrap();
        let sum = sum_of(b"red");
        disk.keep_icon(&sum, b"red");
        disk.keep_icon("../../elsewhere", b"red");
        disk.keep_icon(&sum_of(b"blue"), b"not blue");
        cache.flush();
        assert_eq!(disk.icon(&sum), Some(b"red".to_vec()));
        assert_eq!(disk.icon("../../elsewhere"), None);
        assert_eq!(disk.icon(&sum_of(b"blue")), None);
        assert_eq!(disk.icons.oldest_first().len(), 2);

        let mut index = Index::default();
        let icon = Icon {
            sum: sum.clone(),
            fades_on_dark: false,
            fades_on_light: false,
        };
        index.icons.insert("acme.dev".into(), icon);
        copies.is_back(&index);
        cache.flush();
        assert_eq!(disk.icons.oldest_first(), [(sum, b"red".to_vec())]);
        copies.is_back(&Index::default());
        cache.flush();
        assert!(disk.icons.oldest_first().is_empty());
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
            goes_on_from: 1,
            is_another_apps: false,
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
