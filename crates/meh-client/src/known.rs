use crate::{
    board::Board,
    cache::{Cache, Key, Shelf, pack_json, unpack_json},
    link::{BoxFuture, Link},
    now_ms,
    words::ago,
};
use look::{Has, Look};
use meh_link::{
    api::{Endpoint, Index},
    client::ClientError,
    icons::sum_of,
    release::VERSION,
};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::oneshot;

mod look;
mod reads;
#[cfg(test)]
mod tests;

const LONGEST_VERSION: usize = 64;
const AT_MOST_EVERY_MS: u64 = 1_000;
const TRIES_AFTER_MS: [u64; 4] = [1_000, 5_000, 15_000, 60_000];
const SAYS_LOADING_AFTER_MS: u64 = 400;
const SAYS_WHY_AFTER_TRIES: usize = 2;
const MOST_AT_ONCE: usize = 6;
const MOST_AHEAD_AT_ONCE: usize = 2;
const MOST_IN_MEMORY: usize = 256;
const MOST_BYTES_IN_MEMORY: usize = 32 << 20;
const LARGEST_ON_DISK: usize = 2 << 20;
pub const MOST_BYTES_ON_DISK: u64 = 32 << 20;

type Result<T> = std::result::Result<T, ClientError>;
type AnyAnswer = Arc<dyn Any + Send + Sync>;
type Tells = Arc<dyn Fn(Told) + Send + Sync>;

pub trait Answers: Serialize + DeserializeOwned + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> Answers for T {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    of: String,
    is_exact: bool,
}

impl Version {
    pub fn newest() -> Self {
        Self::newest_of(())
    }

    pub fn newest_of(what: impl Serialize) -> Self {
        Self {
            of: in_short(&what),
            is_exact: false,
        }
    }

    pub fn of_sum(sum: &str) -> Self {
        Self {
            of: in_short(&sum),
            is_exact: true,
        }
    }
}

fn in_short(what: &impl Serialize) -> String {
    let what = serde_json::to_string(what).unwrap_or_default();
    match what.len() > LONGEST_VERSION {
        true => sum_of(what.as_bytes()),
        false => what,
    }
}

pub(crate) fn as_of(at_ms: u64) -> String {
    format!("As of {}", ago(at_ms, now_ms()))
}

#[derive(Serialize, Deserialize)]
struct Written<T> {
    app: String,
    at_ms: u64,
    version: Version,
    answer: T,
}

fn file_of(key: &str) -> Option<Key> {
    Key::of_sum(&sum_of(key.as_bytes()))
}

pub trait Reads: Endpoint {}

pub trait Knowable: Clone + Send + Sync + 'static {
    type Answer: Answers;

    const NAME: &'static str;

    fn key(&self) -> String;

    fn version(&self, index: &Index) -> Version;

    fn goes_with(&self) -> Option<ThreadId> {
        None
    }

    fn at_most_every_ms(&self, _: &Index) -> u64 {
        AT_MOST_EVERY_MS
    }

    fn has_enough(&self, _: &Self::Answer) -> bool {
        true
    }

    fn ask(&self, index: &Index, gets: Gets<Self::Answer>) -> BoxFuture<Result<Self::Answer>>;
}

pub struct Had<A> {
    pub answer: Arc<A>,
    pub is_right: bool,
}

impl<A> Clone for Had<A> {
    fn clone(&self) -> Self {
        Self {
            answer: self.answer.clone(),
            is_right: self.is_right,
        }
    }
}

pub struct Gets<A> {
    link: Link,
    had: Option<Had<A>>,
    so_far: Arc<dyn Fn(A) + Send + Sync>,
    is_partial: Arc<AtomicBool>,
}

impl<A> Clone for Gets<A> {
    fn clone(&self) -> Self {
        Self {
            link: self.link.clone(),
            had: self.had.clone(),
            so_far: self.so_far.clone(),
            is_partial: self.is_partial.clone(),
        }
    }
}

impl<A> Gets<A> {
    pub async fn ask<E: Reads>(&self, asked: E) -> Result<E::Answer> {
        self.link.ask(asked).while_its_wanted().await
    }

    pub fn had(&self) -> Option<Had<A>> {
        self.had.clone()
    }

    pub fn so_far(&self, answer: A) {
        (self.so_far)(answer);
    }

    pub fn lacks_something(&self) {
        self.is_partial.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fresh {
    Now,
    Coming,
    AsOf(String),
    Failed(String),
}

#[derive(Debug, PartialEq)]
pub enum Shows<T> {
    Here { answer: Arc<T>, is: Fresh },
    Before { answer: Arc<T>, is_slow: bool },
    NotYet { is_slow: bool },
    Not { why: String },
}

impl<T> Shows<T> {
    pub fn here(&self) -> Option<&Arc<T>> {
        match self {
            Self::Here { answer, .. } => Some(answer),
            _ => None,
        }
    }

    pub fn answer(&self) -> Option<&Arc<T>> {
        match self {
            Self::Here { answer, .. } | Self::Before { answer, .. } => Some(answer),
            Self::NotYet { .. } | Self::Not { .. } => None,
        }
    }

    pub fn is(&self) -> Fresh {
        match self {
            Self::Here { is, .. } => is.clone(),
            Self::Before { .. } | Self::NotYet { .. } => Fresh::Coming,
            Self::Not { why } => Fresh::Failed(why.clone()),
        }
    }

    pub fn why_not(&self) -> Option<String> {
        match self.is() {
            Fresh::Failed(why) => Some(why),
            _ => None,
        }
    }

    pub fn as_of(&self) -> Option<String> {
        match self.is() {
            Fresh::AsOf(when) => Some(when),
            _ => None,
        }
    }
}

struct Answered {
    its: AnyAnswer,
    at_ms: u64,
    version: Version,
    connection: Option<u64>,
    is_from_this_app: bool,
    is_whole: bool,
    bytes: usize,
}

impl Answered {
    fn holds(&self, wanted: Option<&(Version, u64)>) -> bool {
        let is_wanted = wanted.is_none_or(|(version, _)| *version == self.version);
        self.version.is_exact && self.is_whole && is_wanted
    }
}

struct Failed {
    why: String,
    was_refused: bool,
    version: Version,
    at_ms: u64,
}

struct Asking {
    number: u64,
    _until_dropped: oneshot::Sender<()>,
}

struct Entry {
    asks: Arc<dyn Asks>,
    answered: Option<Answered>,
    wanted: Option<(Version, u64)>,
    failed: Option<Failed>,
    asking: Option<Asking>,
    is_stale: bool,
    is_drawn: bool,
    tries: usize,
    tries_again_ms: u64,
    came_ms: Option<u64>,
    looked_ms: u64,
    looks: usize,
    is_ahead: bool,
    used: u64,
    look: Look,
}

struct Got {
    its: AnyAnswer,
    at_ms: u64,
    bytes: usize,
    packed: Option<Vec<u8>>,
}

pub enum Told {
    Asks,
    Came(Box<Came>),
}

pub struct Came {
    name: String,
    number: u64,
    version: Version,
    is_whole: bool,
    answer: Result<Got>,
}

impl Came {
    pub fn error(&self) -> Option<&ClientError> {
        self.answer.as_ref().err()
    }
}

impl Got {
    fn part<T: Answers>(answer: T) -> Self {
        Self {
            its: Arc::new(answer),
            at_ms: now_ms(),
            bytes: 0,
            packed: None,
        }
    }

    fn whole<T: Answers>(answer: T, version: Version, goes_on_disk: bool) -> Self {
        let at_ms = now_ms();
        let written = Written {
            app: VERSION.to_owned(),
            at_ms,
            version,
            answer,
        };
        let json = serde_json::to_vec(&written).unwrap_or_default();
        let goes_on_disk = goes_on_disk && (1..=LARGEST_ON_DISK).contains(&json.len());
        Self {
            its: Arc::new(written.answer),
            at_ms,
            bytes: json.len(),
            packed: goes_on_disk.then(|| pack_json(&json)).flatten(),
        }
    }
}

trait Asks: Send + Sync {
    fn version(&self, index: &Index) -> Version;
    fn at_most_every_ms(&self, index: &Index) -> u64;
    fn has_enough(&self, answer: &AnyAnswer) -> bool;
    fn goes_with(&self) -> Option<ThreadId>;
    fn ask(
        &self,
        index: &Index,
        link: &Link,
        had: Option<(AnyAnswer, bool)>,
        sends: Sends,
    ) -> BoxFuture<()>;
}

struct Sends {
    name: String,
    number: u64,
    version: Version,
    to: Tells,
}

impl Sends {
    fn came(&self, answer: Result<Got>, is_whole: bool) {
        (self.to)(Told::Came(Box::new(Came {
            name: self.name.clone(),
            number: self.number,
            version: self.version.clone(),
            is_whole,
            answer,
        })));
    }
}

impl<K: Knowable> Asks for K {
    fn version(&self, index: &Index) -> Version {
        Knowable::version(self, index)
    }

    fn at_most_every_ms(&self, index: &Index) -> u64 {
        Knowable::at_most_every_ms(self, index)
    }

    fn has_enough(&self, answer: &AnyAnswer) -> bool {
        let answer = answer.downcast_ref();
        answer.is_some_and(|its| Knowable::has_enough(self, its))
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Knowable::goes_with(self)
    }

    fn ask(
        &self,
        index: &Index,
        link: &Link,
        had: Option<(AnyAnswer, bool)>,
        sends: Sends,
    ) -> BoxFuture<()> {
        let sends = Arc::new(sends);
        let some = sends.clone();
        let gets = Gets {
            link: link.clone(),
            had: had.and_then(|(had, is_right)| {
                let answer = had.downcast().ok()?;
                Some(Had { answer, is_right })
            }),
            so_far: Arc::new(move |answer| some.came(Ok(Got::part(answer)), false)),
            is_partial: Arc::default(),
        };
        let is_partial = gets.is_partial.clone();
        let asked = Knowable::ask(self, index, gets);
        Box::pin(async move {
            let answer = asked.await;
            let goes_on_disk = !is_partial.load(Ordering::Relaxed);
            let answer = answer.map(|its| Got::whole(its, sends.version.clone(), goes_on_disk));
            sends.came(answer, true);
        })
    }
}

fn share_of_threads(bytes: u64) -> u64 {
    bytes - share_of_the_rest(bytes)
}

fn share_of_the_rest(bytes: u64) -> u64 {
    bytes / 4
}

struct Shelves {
    of_threads: Shelf,
    of_the_rest: Shelf,
}

impl Shelves {
    fn on(cache: &Cache) -> Self {
        Self {
            of_threads: cache.shelf("answers", share_of_threads(MOST_BYTES_ON_DISK)),
            of_the_rest: cache.shelf("known", share_of_the_rest(MOST_BYTES_ON_DISK)),
        }
    }

    fn set_most(&self, bytes: u64) {
        self.of_threads.set_most(share_of_threads(bytes));
        self.of_the_rest.set_most(share_of_the_rest(bytes));
    }

    fn place(&self, name: &str, goes_with: Option<ThreadId>) -> Option<(&Shelf, Key)> {
        let key = file_of(name)?;
        Some(match goes_with {
            Some(thread) => (&self.of_threads, key.within(thread)),
            None => (&self.of_the_rest, key),
        })
    }

    fn get<K: Knowable>(&self, its: &K, name: &str) -> Option<Answered> {
        let (shelf, key) = self.place(name, its.goes_with())?;
        let packed = shelf.get(key)?;
        let json = unpack_json(&packed)?;
        let kept: Written<K::Answer> = serde_json::from_str(&json).ok()?;
        Some(Answered {
            its: Arc::new(kept.answer),
            at_ms: kept.at_ms,
            version: kept.version,
            connection: None,
            is_from_this_app: kept.app == VERSION,
            is_whole: true,
            bytes: json.len(),
        })
    }
}

struct All {
    shelves: Shelves,
    entries: BTreeMap<String, Entry>,
    is_online: bool,
    away: Option<String>,
    back_ms: u64,
    connection: u64,
    gateways: u64,
    numbers: u64,
    uses: u64,
    is_asked: bool,
    tells: Tells,
}

pub struct Next {
    pub asks: Vec<BoxFuture<()>>,
    pub again_ms: Option<u64>,
    pub shows_more: bool,
}

#[derive(Clone)]
pub struct Store(Arc<Mutex<All>>);

fn name_of<K: Knowable>(its: &K) -> String {
    let key = its.key();
    match key.len() > LONGEST_VERSION {
        true => format!("{} {}", K::NAME, sum_of(key.as_bytes())),
        false => format!("{} {key}", K::NAME),
    }
}

impl Entry {
    fn new(asks: Arc<dyn Asks>, answered: Option<Answered>) -> Self {
        Self {
            asks,
            answered,
            wanted: None,
            failed: None,
            asking: None,
            is_stale: false,
            is_drawn: true,
            tries: 0,
            tries_again_ms: 0,
            came_ms: None,
            looked_ms: 0,
            looks: 0,
            is_ahead: false,
            used: 0,
            look: Look::default(),
        }
    }

    fn has_all(&self) -> bool {
        self.answered.as_ref().is_some_and(|its| its.is_whole)
    }

    fn is_right(&self, version: &Version, connection: u64) -> bool {
        let Some(answered) = self.answered.as_ref().filter(|_| !self.is_stale) else {
            return false;
        };
        let holds = version.is_exact && answered.is_from_this_app;
        let is_heard = holds || answered.connection == Some(connection);
        answered.is_whole && answered.version == *version && is_heard
    }

    fn rests_until(&self, version: &Version, every_ms: u64) -> u64 {
        match &self.failed {
            Some(failed) if failed.version != *version => {
                self.tries_again_ms.min(failed.at_ms + AT_MOST_EVERY_MS)
            }
            Some(_) => self.tries_again_ms,
            None => self.came_ms.map_or(0, |at| at + every_ms),
        }
    }

    fn compares_at(&self, connection: u64) -> Option<u64> {
        let answered = self.answered.as_ref().filter(|_| !self.is_stale)?;
        let is_heard = answered.is_whole && answered.connection == Some(connection);
        let (_, at) = self.wanted.as_ref().filter(|_| is_heard)?;
        Some(at + AT_MOST_EVERY_MS)
    }

    fn why_not(&self) -> Option<&str> {
        let wanted = self.wanted.as_ref().map(|(version, _)| version);
        let failed = self.failed.as_ref()?;
        let says = match failed.was_refused {
            true => wanted == Some(&failed.version),
            false => self.tries >= SAYS_WHY_AFTER_TRIES,
        };
        says.then_some(&*failed.why)
    }

    fn has(&self, is_away: bool) -> Has {
        match (&self.answered, &self.failed) {
            (Some(_), _) => Has::AnAnswer,
            (None, Some(its)) if its.was_refused => Has::ARefusal,
            (None, failed) => Has::Nothing {
                is_away: is_away || failed.is_some(),
            },
        }
    }

    fn says_loading_at(&self) -> Option<u64> {
        let is_empty = self.looks > 0 && self.answered.is_none();
        is_empty.then_some(self.looked_ms + SAYS_LOADING_AFTER_MS)
    }

    fn forgets(&mut self) {
        (self.answered, self.wanted, self.failed) = (None, None, None);
        self.asking = None;
        (self.tries, self.came_ms, self.looked_ms) = (0, None, now_ms());
    }

    fn turns_old(&mut self) {
        self.is_stale = true;
        (self.wanted, self.failed, self.came_ms) = (None, None, None);
    }

    fn may_go(&self) -> bool {
        self.looks == 0 && self.asking.is_none() && !self.is_ahead
    }
}

impl All {
    fn wakes(&mut self) {
        if !self.entries.is_empty() && !std::mem::replace(&mut self.is_asked, true) {
            (self.tells)(Told::Asks);
        }
    }

    fn asking(&self, is_ahead: bool) -> usize {
        let all = self.entries.values();
        let going = all.filter(|it| it.asking.is_some());
        going.filter(|it| (it.looks == 0) == is_ahead).count()
    }

    fn entry<K: Knowable>(&mut self, its: &K) -> (&mut Entry, String) {
        let name = name_of(its);
        self.uses += 1;
        if !self.entries.contains_key(&name) {
            self.makes_room();
            let entry = Entry::new(Arc::new(its.clone()), self.shelves.get(its, &name));
            self.entries.insert(name.clone(), entry);
        }
        let entry = self.entries.get_mut(&name).expect("it was just put there");
        entry.used = self.uses;
        (entry, name)
    }

    fn makes_room(&mut self) {
        let held = |it: &Entry| it.answered.as_ref().map_or(0, |its| its.bytes);
        let mut bytes: usize = self.entries.values().map(held).sum();
        let mut many = self.entries.len();
        let mut oldest: Vec<_> = self.entries.iter().filter(|(_, it)| it.may_go()).collect();
        oldest.sort_by_key(|(_, it)| it.used);
        let mut gone = vec![];
        for (name, it) in oldest {
            if many < MOST_IN_MEMORY && bytes <= MOST_BYTES_IN_MEMORY {
                break;
            }
            (many, bytes) = (many - 1, bytes - held(it));
            gone.push(name.clone());
        }
        for name in gone {
            self.entries.remove(&name);
        }
    }

    fn in_turn(&self, is_ahead: bool) -> Vec<String> {
        let all = self.entries.iter().filter(|(_, it)| match is_ahead {
            true => it.looks == 0 && it.is_ahead,
            false => it.looks > 0,
        });
        let mut all: Vec<_> = all.filter(|(_, it)| it.asking.is_none()).collect();
        all.sort_by_key(|(_, it)| (it.has_all(), std::cmp::Reverse(it.looked_ms)));
        all.into_iter().map(|(name, _)| name.clone()).collect()
    }
}

impl Store {
    pub fn on(cache: &Cache, tells: impl Fn(Told) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Mutex::new(All {
            shelves: Shelves::on(cache),
            entries: BTreeMap::new(),
            is_online: false,
            away: None,
            back_ms: 0,
            connection: 0,
            gateways: 0,
            numbers: 0,
            uses: 0,
            is_asked: false,
            tells: Arc::new(tells),
        })))
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn shows<K: Knowable>(&self, its: K) -> Showing<K> {
        Showing {
            held: self.holds(&its),
            its,
            before: None,
        }
    }

    pub fn brings<K: Knowable>(&self, its: &K) {
        let mut all = self.all();
        let (entry, _) = all.entry(its);
        entry.is_ahead = entry.answered.is_none();
        entry.is_drawn |= entry.is_ahead;
        all.wakes();
    }

    pub fn keeps<K: Knowable>(&self, its: &K, answer: K::Answer) {
        let mut all = self.all();
        let (entry, _) = all.entry(its);
        entry.wanted = None;
        entry.answered = Some(Answered {
            its: Arc::new(answer),
            at_ms: now_ms(),
            version: Version::newest(),
            connection: None,
            is_from_this_app: true,
            is_whole: true,
            bytes: 0,
        });
        (entry.asking, entry.failed, entry.came_ms) = (None, None, None);
        (entry.is_stale, entry.is_drawn, entry.tries) = (true, true, 0);
        all.wakes();
    }

    fn holds<K: Knowable>(&self, its: &K) -> Held {
        let mut all = self.all();
        let (entry, name) = all.entry(its);
        entry.asks = Arc::new(its.clone());
        entry.looks += 1;
        if entry.looks == 1 {
            let answered = entry.answered.as_ref();
            entry.is_stale |= answered.is_some_and(|its| !its.version.is_exact);
            entry.looked_ms = now_ms();
            entry.look = Look::default();
            (entry.failed, entry.tries, entry.came_ms) = (None, 0, None);
        }
        (entry.is_drawn, entry.wanted) = (true, None);
        all.wakes();
        Held {
            all: self.clone(),
            name,
        }
    }

    pub fn is_back(&self) {
        let mut all = self.all();
        all.connection += 1;
        (all.is_online, all.away, all.back_ms) = (true, None, now_ms());
        for entry in all.entries.values_mut() {
            entry.is_drawn |= entry.asking.take().is_some();
            (entry.failed, entry.tries, entry.came_ms) = (None, 0, None);
        }
        all.wakes();
    }

    pub fn is_cut_off(&self, away: Option<String>) {
        let mut all = self.all();
        (all.is_online, all.away) = (false, away);
    }

    pub fn set_most(&self, bytes: u64) {
        self.all().shelves.set_most(bytes);
    }

    pub fn moves_to(&self, cache: &Cache) {
        let mut all = self.all();
        all.shelves = Shelves::on(cache);
        (all.is_online, all.away) = (false, None);
        all.gateways += 1;
        all.entries.retain(|_, it| it.looks > 0);
        all.entries.values_mut().for_each(Entry::forgets);
        all.wakes();
    }

    pub fn asks(
        &self,
        index: &Index,
        has_the_list: bool,
        link: Option<&Link>,
        now_ms: u64,
    ) -> Next {
        let mut all = self.all();
        all.is_asked = false;
        let mut shows_more = false;
        let shown = all.entries.values().filter_map(Entry::says_loading_at);
        let mut again_ms = shown.filter(|at| *at > now_ms).min();
        let mut asks = vec![];
        let Some(link) = link.filter(|_| all.is_online) else {
            return Next {
                asks,
                again_ms,
                shows_more,
            };
        };
        for is_ahead in [false, true] {
            let most = match is_ahead {
                true if all.asking(false) > 0 => 0,
                true => MOST_AHEAD_AT_ONCE,
                false => MOST_AT_ONCE,
            };
            let mut room = most.saturating_sub(all.asking(is_ahead));
            let (connection, comes) = (all.connection, all.tells.clone());
            for name in all.in_turn(is_ahead) {
                let number = all.numbers + 1;
                let entry = all.entries.get_mut(&name).expect("it's in turn");
                let has_all = entry.has_all();
                if !entry.is_drawn || (has_all && !has_the_list) {
                    continue;
                }
                let mut later = |at: u64| again_ms = Some(again_ms.map_or(at, |had| had.min(at)));
                if let Some(at) = entry.compares_at(connection).filter(|at| *at > now_ms) {
                    later(at);
                    continue;
                }
                let version = entry.asks.version(index);
                shows_more |= entry.looks > 0 && entry.wanted.is_none();
                entry.wanted = Some((version.clone(), now_ms));
                let is_right = entry.is_right(&version, connection);
                let answered = entry.answered.as_mut().filter(|its| its.is_whole);
                let had = answered.map(|answered| {
                    if is_right {
                        answered.connection = Some(connection);
                    }
                    (answered.its.clone(), is_right)
                });
                let has_enough = |(had, _): &(AnyAnswer, bool)| entry.asks.has_enough(had);
                if is_right && had.as_ref().is_some_and(has_enough) {
                    entry.is_ahead = false;
                    continue;
                }
                let every_ms = match is_right {
                    true => 0,
                    false => entry.asks.at_most_every_ms(index),
                };
                let rests_until = entry.rests_until(&version, every_ms);
                if rests_until > now_ms {
                    later(rests_until);
                    continue;
                }
                if room == 0 {
                    continue;
                }
                room -= 1;
                let (until_dropped, dropped) = oneshot::channel::<()>();
                entry.asking = Some(Asking {
                    number,
                    _until_dropped: until_dropped,
                });
                (entry.is_stale, entry.is_drawn) = (false, false);
                let sends = Sends {
                    name,
                    number,
                    version,
                    to: comes.clone(),
                };
                let asked = entry.asks.ask(index, link, had, sends);
                asks.push(Box::pin(async move {
                    tokio::select! {
                        () = asked => {}
                        _ = dropped => {}
                    }
                }));
                all.numbers = number;
            }
        }
        Next {
            asks,
            again_ms,
            shows_more,
        }
    }

    pub fn came(&self, came: Came, why: Option<String>, now_ms: u64) {
        let mut all = self.all();
        let connection = all.connection;
        let Some(entry) = all.entries.get_mut(&came.name) else {
            return;
        };
        let asking = entry.asking.as_ref();
        if asking.is_none_or(|it| it.number != came.number) {
            return;
        }
        if !came.is_whole && entry.has_all() {
            return;
        }
        if came.is_whole {
            (entry.asking, entry.is_ahead) = (None, false);
        }
        match came.answer {
            Ok(got) => {
                entry.answered = Some(Answered {
                    its: got.its,
                    at_ms: got.at_ms,
                    version: came.version,
                    connection: Some(connection),
                    is_from_this_app: true,
                    is_whole: came.is_whole,
                    bytes: got.bytes,
                });
                (entry.failed, entry.tries) = (None, 0);
                if came.is_whole {
                    entry.came_ms = Some(now_ms);
                }
                let goes_with = entry.asks.goes_with();
                let place = all.shelves.place(&came.name, goes_with);
                if let (Some(packed), Some((shelf, key))) = (got.packed, place) {
                    shelf.put(key, packed);
                }
            }
            Err(error) => {
                let last = TRIES_AFTER_MS.len() - 1;
                let was_refused = !error.is_no_answer();
                let tried = if was_refused { last } else { entry.tries };
                entry.tries_again_ms = now_ms + TRIES_AFTER_MS[tried.min(last)];
                entry.tries += 1;
                entry.is_stale = entry.answered.is_some();
                entry.failed = Some(Failed {
                    why: why.unwrap_or_else(|| error.to_string()),
                    was_refused,
                    version: came.version,
                    at_ms: now_ms,
                });
            }
        }
    }

    pub fn are_old<K: Knowable>(&self) {
        let kind = format!("{} ", K::NAME);
        self.turns_old(|(it, _)| it.starts_with(&kind));
    }

    pub fn is_old_with(&self, thread: ThreadId) {
        self.turns_old(|(_, its)| its.asks.goes_with() == Some(thread));
    }

    fn turns_old(&self, which: impl Fn((&String, &Entry)) -> bool) {
        let mut all = self.all();
        let its = all.entries.iter_mut();
        let its = its.filter(|(name, it)| which((name, it)));
        its.for_each(|(_, it)| it.turns_old());
        all.wakes();
    }

    pub fn only(&self, threads: &BTreeSet<ThreadId>) {
        let mut all = self.all();
        all.shelves.of_threads.only(threads.iter().copied());
        all.entries.retain(|_, it| {
            let its = it.asks.goes_with();
            it.looks > 0 || its.is_none_or(|its| threads.contains(&its))
        });
    }
}

struct Held {
    all: Store,
    name: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut all = self.all.all();
        let back_ms = all.back_ms;
        if let Some(entry) = all.entries.get_mut(&self.name) {
            entry.looks -= 1;
            if entry.looks == 0
                && let Some(waited) = entry.look.gives_up(back_ms, now_ms())
            {
                waited.tell(self.name.split(' ').next().unwrap_or_default());
            }
            let is_left = entry.looks == 0 && !entry.is_ahead;
            if is_left && entry.asking.take().is_some() {
                all.wakes();
            }
        }
    }
}

pub struct Showing<K: Knowable> {
    its: K,
    held: Held,
    before: Option<(u64, Arc<K::Answer>)>,
}

impl<K: Knowable> Showing<K> {
    pub fn of(&self) -> &K {
        &self.its
    }

    fn answer(entry: &Entry) -> Option<Arc<K::Answer>> {
        let answered = entry.answered.as_ref()?;
        answered.its.clone().downcast().ok()
    }

    pub fn now(&self) -> Shows<K::Answer> {
        let mut all = self.held.all.all();
        let (is_away, back_ms) = (all.away.is_some(), all.back_ms);
        if let Some(entry) = all.entries.get_mut(&self.held.name) {
            if let Some(waited) = entry.look.sees(entry.has(is_away), back_ms, now_ms()) {
                waited.tell(K::NAME);
            }
            if !std::mem::replace(&mut entry.is_drawn, true) {
                all.wakes();
            }
        }
        drop(all);
        self.without_drawing()
    }

    pub fn seen(&self, is_drawn: bool) -> Shows<K::Answer> {
        match is_drawn {
            true => self.now(),
            false => self.without_drawing(),
        }
    }

    pub fn without_drawing(&self) -> Shows<K::Answer> {
        let all = self.held.all.all();
        let (away, is_away) = (all.away.as_deref(), all.away.is_some());
        let Some(entry) = all.entries.get(&self.held.name) else {
            return Shows::NotYet { is_slow: true };
        };
        let failed = entry.why_not();
        let is_right = entry.wanted.as_ref().is_some_and(|(version, _)| {
            let its = entry.answered.as_ref();
            let has_enough = its.is_some_and(|its| entry.asks.has_enough(&its.its));
            entry.asking.is_none() && has_enough && entry.is_right(version, all.connection)
        });
        let is = match (&entry.answered, failed) {
            (Some(its), _) if is_away && its.holds(entry.wanted.as_ref()) => Fresh::Now,
            (Some(its), _) if is_away => Fresh::AsOf(as_of(its.at_ms)),
            (_, Some(why)) => Fresh::Failed(why.to_owned()),
            _ if is_right => Fresh::Now,
            _ => Fresh::Coming,
        };
        let is_slow = now_ms().saturating_sub(entry.looked_ms) >= SAYS_LOADING_AFTER_MS;
        let before = self.before.as_ref();
        let before = before.filter(|(from, _)| *from == all.gateways);
        match (Self::answer(entry), away.or(failed), before) {
            (Some(answer), _, _) => Shows::Here { answer, is },
            (None, Some(why), _) => Shows::Not {
                why: why.to_owned(),
            },
            (None, None, Some((_, before))) => Shows::Before {
                answer: before.clone(),
                is_slow,
            },
            (None, None, None) => Shows::NotYet { is_slow },
        }
    }

    pub fn turns_to(&mut self, next: K) {
        let had = {
            let all = self.held.all.all();
            let had = all.entries.get(&self.held.name).and_then(Self::answer);
            had.map(|had| (all.gateways, had))
        };
        self.before = had.or(self.before.take());
        self.held = self.held.all.holds(&next);
        self.its = next;
    }

    pub fn asks_again(&self) {
        self.turns_old(true);
    }

    pub fn is_old(&self) {
        self.turns_old(false);
    }

    fn turns_old(&self, is_drawn: bool) {
        let mut all = self.held.all.all();
        if let Some(entry) = all.entries.get_mut(&self.held.name) {
            entry.is_drawn |= is_drawn;
            entry.turns_old();
        }
        all.wakes();
    }
}

pub struct Showings<K: Knowable>(BTreeMap<String, Showing<K>>);

impl<K: Knowable> Default for Showings<K> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Knowable + PartialEq> Showings<K> {
    pub fn are(&mut self, board: &Board, all: impl IntoIterator<Item = K>) {
        let all: BTreeMap<_, _> = all.into_iter().map(|its| (name_of(&its), its)).collect();
        let mut had = std::mem::take(&mut self.0);
        self.0 = all
            .into_iter()
            .map(|(name, its)| {
                let shown = match had.remove(&name) {
                    Some(shown) if *shown.of() == its => shown,
                    Some(mut shown) => {
                        shown.turns_to(its);
                        shown
                    }
                    None => board.shows(its),
                };
                (name, shown)
            })
            .collect();
    }

    pub fn all(&self) -> impl Iterator<Item = &Showing<K>> {
        self.0.values()
    }

    fn get(&self, its: &K, sees: fn(&Showing<K>) -> Shows<K::Answer>) -> Shows<K::Answer> {
        let shown = self.0.get(&name_of(its));
        shown.map_or(Shows::NotYet { is_slow: false }, sees)
    }

    pub fn now(&self, its: &K) -> Shows<K::Answer> {
        self.get(its, Showing::now)
    }

    pub fn without_drawing(&self, its: &K) -> Shows<K::Answer> {
        self.get(its, Showing::without_drawing)
    }

    pub fn are_drawn(&self) {
        self.all().for_each(|shown| drop(shown.now()));
    }

    pub fn asks_again(&self) {
        self.all().for_each(Showing::asks_again);
    }

    pub fn are_old(&self) {
        self.all().for_each(Showing::is_old);
    }
}
