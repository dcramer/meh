use crate::{
    client_state::ClientState,
    formatting::ago,
    link::{BoxFuture, Link},
    local::{
        LocalStore,
        collections::{OtherAnswers, ThreadAnswers},
        pack_json, unpack_json,
    },
    now_ms,
};
use latency::{Has, Look};
use meh_link::{
    api::{
        Endpoint, Index,
        views::{OnScreen, WaitForViews},
    },
    client::ClientError,
    icons::sum_of,
    release::VERSION,
};
use meh_proto::id::{ChatId, ThreadId};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::oneshot;

pub use endpoints::{USED_AT_MOST_EVERY_MS, thread_version};
pub use ownership::Who;

mod endpoints;
mod latency;
mod ownership;
#[cfg(test)]
mod tests;

const LONGEST_VERSION: usize = 64;
const AT_MOST_EVERY_MS: u64 = 1_000;
const TRIES_AFTER_MS: [u64; 4] = [1_000, 5_000, 15_000, 60_000];
const SAYS_LOADING_AFTER_MS: u64 = 400;
pub const SAYS_LOADING_AFTER: Duration = Duration::from_millis(SAYS_LOADING_AFTER_MS);
const SAYS_WHY_AFTER_TRIES: usize = 2;
const MOST_AT_ONCE: usize = 6;
const MOST_AHEAD_AT_ONCE: usize = 2;
const MOST_IN_MEMORY: usize = 256;
const MOST_BYTES_IN_MEMORY: usize = 32 << 20;
const LARGEST_ON_DISK: usize = 2 << 20;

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

pub trait Reads: Endpoint {
    fn read(self, link: &Link) -> crate::link::Asked<Self::Answer> {
        link.read(self)
    }
}

pub trait Query: Clone + Send + Sync + 'static {
    type Answer: Answers;

    const NAME: &'static str;

    const IS_KEPT: bool = true;

    fn key(&self) -> String;

    fn version(&self, index: &Index) -> Version;

    fn goes_with(&self) -> Option<ThreadId> {
        None
    }

    fn at_most_every_ms(&self) -> u64 {
        AT_MOST_EVERY_MS
    }

    fn has_enough(&self, _: &Self::Answer) -> bool {
        true
    }

    fn answered_by(&self, _: &Self::Answer) -> Option<String> {
        None
    }

    fn who_answers(&self, _: &Index) -> Who {
        Who::CantSay
    }

    fn on_screen(&self, _: &Self::Answer) -> Option<OnScreen> {
        None
    }

    fn ask(&self, index: &Index, gets: Gets<Self::Answer>) -> BoxFuture<Result<Self::Answer>>;
}

pub struct Had<A> {
    pub answer: Arc<A>,
    pub is_right: bool,
}

pub struct Gets<A> {
    link: Link,
    had: Option<Had<A>>,
    so_far: Arc<dyn Fn(A) + Send + Sync>,
    is_partial: Arc<AtomicBool>,
    is_reload: bool,
}

impl<A> Gets<A> {
    pub async fn ask<E: Reads>(&self, asked: E) -> Result<E::Answer> {
        self.link.ask(asked).while_its_wanted().await
    }

    pub fn had(&self) -> Option<&Had<A>> {
        self.had.as_ref()
    }

    pub fn so_far(&self, answer: A) {
        (self.so_far)(answer);
    }

    pub fn lacks_something(&self) {
        self.is_partial.store(true, Ordering::Relaxed);
    }

    pub fn is_reload(&self) -> bool {
        self.is_reload
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fresh {
    Now,
    Coming,
    AsOf(String),
    Failed(String),
}

impl Fresh {
    pub fn note(&self) -> Option<String> {
        match self {
            Self::AsOf(when) => Some(format!("{when}.")),
            Self::Failed(why) => Some(why.clone()),
            Self::Now | Self::Coming => None,
        }
    }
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
    who: ownership::Whose,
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
    chats_changed: bool,
    who: Who,
    is_reload: bool,
    _until_dropped: oneshot::Sender<()>,
}

struct Entry {
    asks: Arc<dyn Asks>,
    answered: Option<Answered>,
    wanted: Option<(Version, u64)>,
    failed: Option<Failed>,
    asking: Option<Asking>,
    force_reload: bool,
    is_stale: bool,
    is_drawn: bool,
    tries: usize,
    tries_again_ms: u64,
    came_ms: Option<u64>,
    told_ms: Option<u64>,
    looked_ms: u64,
    was_told_slow: bool,
    looks: usize,
    is_ahead: bool,
    used: u64,
    held: u64,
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
    fn is_kept(&self) -> bool;
    fn version(&self, index: &Index) -> Version;
    fn at_most_every_ms(&self) -> u64;
    fn has_enough(&self, answer: &AnyAnswer) -> bool;
    fn answered_by(&self, answer: &AnyAnswer) -> Option<String>;
    fn who_answers(&self, index: &Index) -> Who;
    fn on_screen(&self, answer: &AnyAnswer) -> Option<OnScreen>;
    fn goes_with(&self) -> Option<ThreadId>;
    fn ask(
        &self,
        index: &Index,
        link: &Link,
        had: Option<(AnyAnswer, bool)>,
        is_reload: bool,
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

impl<K: Query> Asks for K {
    fn is_kept(&self) -> bool {
        K::IS_KEPT
    }

    fn version(&self, index: &Index) -> Version {
        Query::version(self, index)
    }

    fn at_most_every_ms(&self) -> u64 {
        Query::at_most_every_ms(self)
    }

    fn has_enough(&self, answer: &AnyAnswer) -> bool {
        let answer = answer.downcast_ref();
        answer.is_some_and(|its| Query::has_enough(self, its))
    }

    fn answered_by(&self, answer: &AnyAnswer) -> Option<String> {
        Query::answered_by(self, answer.downcast_ref()?)
    }

    fn who_answers(&self, index: &Index) -> Who {
        Query::who_answers(self, index)
    }

    fn on_screen(&self, answer: &AnyAnswer) -> Option<OnScreen> {
        Query::on_screen(self, answer.downcast_ref()?)
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Query::goes_with(self)
    }

    fn ask(
        &self,
        index: &Index,
        link: &Link,
        had: Option<(AnyAnswer, bool)>,
        is_reload: bool,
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
            is_reload,
        };
        let is_partial = gets.is_partial.clone();
        let asked = Query::ask(self, index, gets);
        Box::pin(async move {
            let answer = asked.await;
            let goes_on_disk = K::IS_KEPT && !is_partial.load(Ordering::Relaxed);
            let answer = answer.map(|its| Got::whole(its, sends.version.clone(), goes_on_disk));
            sends.came(answer, true);
        })
    }
}

fn kept<K: Query>(
    local: &LocalStore,
    chats: &BTreeSet<ChatId>,
    its: &K,
    name: &str,
) -> Option<Answered> {
    if !K::IS_KEPT {
        return None;
    }
    let sum = sum_of(name.as_bytes());
    let packed = match its.goes_with() {
        Some(thread) => local.items::<ThreadAnswers>().get(&(thread, sum)),
        None => local.items::<OtherAnswers>().get(&sum),
    };
    let json = unpack_json(&packed?)?;
    let mut kept: Written<K::Answer> = serde_json::from_str(&json).ok()?;
    crate::link::legacy_chats::normalize(&mut kept.answer, chats);
    Some(Answered {
        who: ownership::Whose::kept(its.answered_by(&kept.answer)),
        its: Arc::new(kept.answer),
        at_ms: kept.at_ms,
        version: kept.version,
        connection: None,
        is_from_this_app: kept.app == VERSION,
        is_whole: true,
        bytes: json.len(),
    })
}

fn keep(local: &LocalStore, name: &str, goes_with: Option<ThreadId>, packed: Vec<u8>) {
    let sum = sum_of(name.as_bytes());
    match goes_with {
        Some(thread) => local.items::<ThreadAnswers>().put(&(thread, sum), packed),
        None => local.items::<OtherAnswers>().put(&sum, packed),
    }
}

struct All {
    chats: BTreeSet<ChatId>,
    local: LocalStore,
    entries: BTreeMap<String, Entry>,
    away: Option<String>,
    back_ms: u64,
    connection: u64,
    eras: u64,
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
pub struct Queries(Arc<Mutex<All>>);

fn name_of<K: Query>(its: &K) -> String {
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
            force_reload: false,
            is_stale: false,
            is_drawn: true,
            tries: 0,
            tries_again_ms: 0,
            came_ms: None,
            told_ms: None,
            looked_ms: 0,
            was_told_slow: false,
            looks: 0,
            is_ahead: false,
            used: 0,
            held: 0,
            look: Look::default(),
        }
    }

    fn shown(&self) -> Option<&Answered> {
        self.answered.as_ref().filter(|its| its.who.is_checked())
    }

    fn is_from_another(&mut self, index: &Index) -> Option<bool> {
        let now = self.asks.who_answers(index);
        let asked = self.asking.as_ref().map(|it| &it.who);
        let asks_another = asked.is_some_and(|asked| asked.is_no_longer(&now));
        if asks_another {
            (self.asking, self.is_drawn) = (None, true);
            self.turns_old();
        }
        let is_different = asks_another.then_some(false);
        let Some(answered) = self.answered.as_mut() else {
            return is_different;
        };
        let was_shown = answered.who.is_checked();
        if answered.who.still_stands(&now) {
            let shows_now = !was_shown && answered.who.is_checked();
            return shows_now.then_some(false).or(is_different);
        }
        (self.answered, self.wanted, self.failed) = (None, None, None);
        (self.is_stale, self.is_drawn, self.came_ms) = (false, true, None);
        Some(true)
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
        match (self.shown(), &self.failed) {
            (Some(_), _) => Has::AnAnswer,
            (None, Some(its)) if its.was_refused => Has::ARefusal,
            (None, failed) => Has::Nothing {
                is_away: is_away || failed.is_some(),
            },
        }
    }

    fn says_loading_at(&self) -> Option<u64> {
        let is_empty = self.looks > 0 && self.shown().is_none();
        is_empty.then_some(self.looked_ms + SAYS_LOADING_AFTER_MS)
    }

    fn turns_slow(&mut self, now_ms: u64) -> bool {
        let is_slow = self.says_loading_at().is_some_and(|at| at <= now_ms);
        is_slow && !std::mem::replace(&mut self.was_told_slow, true)
    }

    fn forgets(&mut self) {
        (self.answered, self.wanted, self.failed) = (None, None, None);
        (self.asking, self.force_reload) = (None, false);
        (self.tries, self.came_ms) = (0, None);
        (self.looked_ms, self.was_told_slow) = (now_ms(), false);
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

    fn entry<K: Query>(&mut self, its: &K) -> (&mut Entry, String) {
        let name = name_of(its);
        self.uses += 1;
        if !self.entries.contains_key(&name) {
            self.makes_room();
            let entry = Entry::new(
                Arc::new(its.clone()),
                kept(&self.local, &self.chats, its, &name),
            );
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

impl Queries {
    pub fn on(local: LocalStore, tells: impl Fn(Told) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Mutex::new(All {
            chats: BTreeSet::new(),
            local,
            entries: BTreeMap::new(),
            away: None,
            back_ms: 0,
            connection: 0,
            eras: 0,
            numbers: 0,
            uses: 0,
            is_asked: false,
            tells: Arc::new(tells),
        })))
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn shows<K: Query>(&self, its: K) -> LiveQuery<K> {
        LiveQuery {
            held: self.holds(&its),
            its,
            before: None,
        }
    }

    pub fn cached<K: Query>(&self, its: &K) -> Option<Arc<K::Answer>> {
        let all = self.all();
        let entry = all.entries.get(&name_of(its))?;
        let shown = entry.shown()?;
        Arc::downcast::<K::Answer>(shown.its.clone()).ok()
    }

    pub fn brings<K: Query>(&self, its: &K) {
        let mut all = self.all();
        let (entry, _) = all.entry(its);
        let was_brought = entry.is_ahead && (entry.is_drawn || entry.asking.is_some());
        entry.is_ahead = entry.answered.is_none();
        entry.is_drawn |= entry.is_ahead;
        if entry.is_ahead && !was_brought {
            all.wakes();
        }
    }

    pub(crate) fn shows_now<K: Query>(&self, its: &K, answer: K::Answer, was: Who, index: &Index) {
        let mut who = ownership::Whose::heard(its.answered_by(&answer), was);
        if !who.still_stands(&its.who_answers(index)) {
            return;
        }
        let version = Version::newest();
        let got = Got::whole(answer, version.clone(), K::IS_KEPT);
        let mut all = self.all();
        let (connection, local) = (all.connection, all.local.clone());
        let (entry, name) = all.entry(its);
        entry.answered = Some(Answered {
            who,
            its: got.its,
            at_ms: got.at_ms,
            version,
            connection: Some(connection),
            is_from_this_app: true,
            is_whole: true,
            bytes: got.bytes,
        });
        (entry.asking, entry.failed, entry.wanted) = (None, None, None);
        (entry.is_stale, entry.is_drawn, entry.tries) = (false, true, 0);
        (entry.came_ms, entry.told_ms) = (Some(got.at_ms), Some(got.at_ms));
        all.wakes();
        if let Some(packed) = got.packed {
            keep(&local, &name, its.goes_with(), packed);
        }
    }

    pub(crate) fn follows(&self, index: &Index) -> bool {
        let mut all = self.all();
        let all = &mut *all;
        let changed = all
            .entries
            .values_mut()
            .filter_map(|it| it.is_from_another(index));
        let changed: Vec<_> = changed.collect();
        all.eras += u64::from(changed.contains(&true));
        !changed.is_empty()
    }

    pub(crate) fn on_screen(&self) -> Vec<(String, OnScreen)> {
        let all = self.all();
        let shown = all.entries.iter().filter_map(|(name, it)| {
            let its = it.shown().filter(|its| {
                its.is_whole && its.connection == Some(all.connection) && !it.is_stale
            })?;
            let is_quiet = it.looks > 0 && it.asking.is_none() && it.failed.is_none();
            let on_screen = it.asks.on_screen(&its.its).filter(|_| is_quiet)?;
            Some((it.held, name.clone(), on_screen))
        });
        let mut shown: Vec<_> = shown.collect();
        shown.sort_by_key(|(held, ..)| *held);
        shown.truncate(WaitForViews::MOST_AT_ONCE);
        let shown = shown.into_iter();
        shown
            .map(|(_, name, on_screen)| (name, on_screen))
            .collect()
    }

    pub(crate) fn is_different(&self, names: &[&str]) {
        self.turns_old(|(name, _)| names.contains(&name.as_str()));
    }

    fn holds<K: Query>(&self, its: &K) -> Held {
        let mut all = self.all();
        let (entry, name) = all.entry(its);
        entry.asks = Arc::new(its.clone());
        entry.looks += 1;
        if entry.looks == 1 {
            let (now, answered) = (now_ms(), entry.answered.as_ref());
            let told_ms = entry.told_ms.take();
            let was_just_told = told_ms.is_some_and(|at| now < at + AT_MOST_EVERY_MS);
            let may_be_old = answered.is_some_and(|its| !its.version.is_exact);
            entry.is_stale |= may_be_old && !was_just_told;
            (entry.looked_ms, entry.held) = (now, entry.used);
            entry.was_told_slow = false;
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
        (all.away, all.back_ms) = (None, now_ms());
        for entry in all.entries.values_mut() {
            entry.is_drawn |= entry.asking.take().is_some();
            entry.force_reload = false;
            (entry.failed, entry.tries, entry.came_ms) = (None, 0, None);
        }
        all.wakes();
    }

    pub fn is_cut_off(&self, away: Option<String>) {
        self.all().away = away;
    }

    pub(crate) fn chats(&self, chats: BTreeSet<ChatId>) {
        let mut all = self.all();
        if !chats.is_subset(&all.chats) {
            for entry in all.entries.values_mut() {
                if let Some(asking) = &mut entry.asking {
                    asking.chats_changed = true;
                }
                if let Some(answer) = &mut entry.answered {
                    crate::link::legacy_chats::normalize_kept(&mut answer.its, &chats);
                }
            }
        }
        all.chats = chats;
    }

    pub fn moves_to(&self, local: LocalStore) {
        let mut all = self.all();
        all.local = local;
        all.away = None;
        all.eras += 1;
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
        let mut shows_more = self.follows(index);
        let mut all = self.all();
        all.is_asked = false;
        for entry in all.entries.values_mut() {
            shows_more |= entry.turns_slow(now_ms);
        }
        let shown = all.entries.values().filter_map(Entry::says_loading_at);
        let mut again_ms = shown.filter(|at| *at > now_ms).min();
        let mut asks = vec![];
        let Some(link) = link else {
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
                let wanted = entry.wanted.as_ref().map(|(wanted, _)| wanted);
                shows_more |= entry.looks > 0 && wanted != Some(&version);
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
                    false => entry.asks.at_most_every_ms(),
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
                let is_reload = std::mem::take(&mut entry.force_reload);
                let (until_dropped, dropped) = oneshot::channel::<()>();
                entry.asking = Some(Asking {
                    number,
                    chats_changed: false,
                    who: entry.asks.who_answers(index),
                    is_reload,
                    _until_dropped: until_dropped,
                });
                (entry.is_stale, entry.is_drawn) = (false, false);
                let sends = Sends {
                    name,
                    number,
                    version,
                    to: comes.clone(),
                };
                let asked = entry.asks.ask(index, link, had, is_reload, sends);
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
        let All { entries, chats, .. } = &mut *all;
        let Some(entry) = entries.get_mut(&came.name) else {
            return;
        };
        let asking = entry.asking.as_ref();
        if asking.is_none_or(|it| it.number != came.number) {
            return;
        }
        if !came.is_whole && entry.has_all() {
            return;
        }
        let chats_changed = asking.is_some_and(|it| it.chats_changed);
        let was = asking.map_or(Who::CantSay, |it| it.who.clone());
        if came.is_whole {
            (entry.asking, entry.is_ahead) = (None, false);
        }
        match came.answer {
            Ok(mut got) => {
                if chats_changed {
                    crate::link::legacy_chats::normalize_kept(&mut got.its, chats);
                }
                entry.answered = Some(Answered {
                    who: ownership::Whose::heard(entry.asks.answered_by(&got.its), was),
                    its: got.its,
                    at_ms: got.at_ms,
                    version: came.version,
                    connection: Some(connection),
                    is_from_this_app: true,
                    is_whole: came.is_whole,
                    bytes: got.bytes,
                });
                entry.failed = None;
                if came.is_whole {
                    (entry.tries, entry.came_ms) = (0, Some(now_ms));
                }
                let goes_with = entry.asks.goes_with();
                if let Some(packed) = got.packed {
                    keep(&all.local, &came.name, goes_with, packed);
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

    pub fn are_old<K: Query>(&self) {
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
        all.entries.retain(|_, it| {
            let its = it.asks.goes_with();
            it.looks > 0 || its.is_none_or(|its| threads.contains(&its))
        });
    }
}

struct Held {
    all: Queries,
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
            if entry.looks == 0 && !entry.is_ahead {
                (entry.asking, entry.force_reload) = (None, false);
                if !entry.asks.is_kept() {
                    all.entries.remove(&self.name);
                }
                all.wakes();
            }
        }
    }
}

pub struct LiveQuery<K: Query> {
    its: K,
    held: Held,
    before: Option<(u64, Arc<K::Answer>)>,
}

impl<K: Query> LiveQuery<K> {
    pub fn of(&self) -> &K {
        &self.its
    }

    fn answer(entry: &Entry) -> Option<Arc<K::Answer>> {
        entry.shown()?.its.clone().downcast().ok()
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

    pub fn is_heard(&self) -> bool {
        let all = self.held.all.all();
        let entry = all.entries.get(&self.held.name);
        let its = entry.and_then(Entry::shown);
        its.is_some_and(|its| its.connection == Some(all.connection))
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
            let its = entry.shown();
            let has_enough = its.is_some_and(|its| entry.asks.has_enough(&its.its));
            entry.asking.is_none() && has_enough && entry.is_right(version, all.connection)
        });
        let is = match (entry.shown(), failed) {
            (Some(its), _) if is_away && its.holds(entry.wanted.as_ref()) => Fresh::Now,
            (Some(its), _) if is_away => Fresh::AsOf(as_of(its.at_ms)),
            (_, Some(why)) => Fresh::Failed(why.to_owned()),
            _ if is_right => Fresh::Now,
            _ => Fresh::Coming,
        };
        let is_slow = now_ms().saturating_sub(entry.looked_ms) >= SAYS_LOADING_AFTER_MS;
        let before = self.before.as_ref();
        let before = before.filter(|(from, _)| *from == all.eras);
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
            had.map(|had| (all.eras, had))
        };
        self.before = had.or(self.before.take());
        self.held = self.held.all.holds(&next);
        self.its = next;
    }

    pub fn asks_again(&self) {
        self.turns_old(true);
    }

    pub fn reload(&self) {
        let mut all = self.held.all.all();
        if let Some(entry) = all.entries.get_mut(&self.held.name) {
            entry.asking = None;
            entry.force_reload = true;
            entry.is_drawn = true;
            entry.tries = 0;
            entry.tries_again_ms = 0;
            entry.turns_old();
        }
        all.wakes();
    }

    pub fn is_reloading(&self) -> bool {
        let all = self.held.all.all();
        let Some(entry) = all.entries.get(&self.held.name) else {
            return false;
        };
        (all.away.is_none() && all.connection > 0 && entry.force_reload)
            || entry.asking.as_ref().is_some_and(|it| it.is_reload)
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

pub struct LiveQueries<K: Query>(BTreeMap<String, LiveQuery<K>>);

impl<K: Query> Default for LiveQueries<K> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Query + PartialEq> LiveQueries<K> {
    pub fn are(&mut self, board: &ClientState, all: impl IntoIterator<Item = K>) {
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

    pub fn all(&self) -> impl Iterator<Item = &LiveQuery<K>> {
        self.0.values()
    }

    fn get(&self, its: &K, sees: fn(&LiveQuery<K>) -> Shows<K::Answer>) -> Shows<K::Answer> {
        let shown = self.0.get(&name_of(its));
        shown.map_or(Shows::NotYet { is_slow: false }, sees)
    }

    pub fn now(&self, its: &K) -> Shows<K::Answer> {
        self.get(its, LiveQuery::now)
    }

    pub fn without_drawing(&self, its: &K) -> Shows<K::Answer> {
        self.get(its, LiveQuery::without_drawing)
    }

    pub fn are_drawn(&self) {
        self.all().for_each(|shown| drop(shown.now()));
    }

    pub fn asks_again(&self) {
        self.all().for_each(LiveQuery::asks_again);
    }

    pub fn are_old(&self) {
        self.all().for_each(LiveQuery::is_old);
    }
}
