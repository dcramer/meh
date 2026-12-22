use crate::{
    cache::{Cache, Key, Shelf, pack, unpack},
    now_ms,
    words::ago,
};
use meh_link::{api::Endpoint, client::ClientError, icons::sum_of, release::VERSION};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    any::Any,
    collections::BTreeMap,
    marker::PhantomData,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

mod look;
#[cfg(test)]
mod tests;

use look::{Has, Look, Waited};

pub(crate) const KEPT_BYTES: u64 = 8 << 20;
const MOST_IN_MEMORY: usize = 256;
const MOST_AT_ONCE: usize = 16;
const LONGEST_VERSION: usize = 64;
const AT_MOST_EVERY_MS: u64 = 1_000;
const TRIES_AFTER_MS: [u64; 4] = [1_000, 5_000, 15_000, 60_000];

pub trait Answers: Serialize + DeserializeOwned + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> Answers for T {}

pub trait Knowable {
    type Answer: Answers;
}

impl<E: Endpoint<Answer: Sync>> Knowable for E {
    type Answer = E::Answer;
}

pub struct Slot<K> {
    key: String,
    its: PhantomData<fn() -> K>,
}

impl<K: Knowable> Slot<K> {
    pub(crate) fn named(name: &str, of: impl Serialize) -> Self {
        let of = serde_json::to_string(&of).unwrap_or_default();
        Self {
            key: format!("{name} {of}"),
            its: PhantomData,
        }
    }
}

impl<K> Slot<K> {
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}

impl<E: Endpoint<Answer: Sync>> Slot<E> {
    pub fn of(asked: &E) -> Self {
        Self::named(E::NAME, asked)
    }

    pub fn only() -> Self {
        Self {
            key: E::NAME.to_owned(),
            its: PhantomData,
        }
    }
}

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

    pub fn exactly(what: impl Serialize) -> Self {
        Self {
            of: in_short(&what),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Is {
    Coming,
    Current,
    Unreachable,
    Refused(String),
}

pub struct Seen<T> {
    pub answer: Option<Arc<T>>,
    pub at_ms: u64,
    pub is: Is,
}

impl<T> Seen<T> {
    pub fn as_of(&self) -> Option<String> {
        let is_old = self.is == Is::Unreachable && self.answer.is_some();
        is_old.then(|| as_of(self.at_ms))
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

struct Answered {
    its: Arc<dyn Any + Send + Sync>,
    at_ms: u64,
    version: Version,
    connection: Option<u64>,
    is_from_this_app: bool,
}

struct Failed {
    why: String,
    was_refused: bool,
    connection: u64,
    version: Version,
    at_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Asking {
    number: u64,
    connection: u64,
}

#[derive(Default)]
struct Entry {
    answered: Option<Answered>,
    failed: Option<Failed>,
    asking: Option<Asking>,
    is_stale: bool,
    tries: usize,
    next_ms: u64,
    used: u64,
    look: Look,
}

impl Entry {
    fn is_asking(&self, connection: u64) -> bool {
        let asking = self.asking.as_ref();
        asking.is_some_and(|asking| asking.connection == connection)
    }

    fn is_current(&self, version: &Version, connection: u64) -> bool {
        let Some(answered) = self.answered.as_ref().filter(|_| !self.is_stale) else {
            return false;
        };
        let is_known_whole = answered.is_from_this_app && version.is_exact;
        answered.version == *version && (is_known_whole || answered.connection == Some(connection))
    }

    fn learns(&mut self, learned: Learned, version: Version, connection: u64) {
        self.answered = Some(Answered {
            its: learned.its,
            at_ms: learned.at_ms,
            version,
            connection: Some(connection),
            is_from_this_app: true,
        });
        (self.failed, self.tries) = (None, 0);
    }

    fn rests_until(&self, version: &Version) -> u64 {
        let failed = self.failed.as_ref();
        match failed.filter(|failed| failed.was_refused && failed.version != *version) {
            Some(failed) => self.next_ms.min(failed.at_ms + AT_MOST_EVERY_MS),
            None => self.next_ms,
        }
    }

    fn is_known_now(&mut self, connection: u64) {
        if let Some(answered) = &mut self.answered {
            answered.connection = Some(connection);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Ask(u64),
    Later(u64),
    Nothing,
}

pub(crate) struct Learned {
    its: Arc<dyn Any + Send + Sync>,
    packed: Option<Vec<u8>>,
    at_ms: u64,
}

impl Learned {
    pub(crate) fn new<T: Answers>(answer: T, version: Version, at_ms: u64) -> Self {
        let written = Written {
            app: VERSION.to_owned(),
            at_ms,
            version,
            answer,
        };
        let packed = pack(&written);
        Self {
            its: Arc::new(written.answer),
            packed,
            at_ms,
        }
    }
}

pub(crate) struct Went {
    pub key: String,
    pub number: u64,
    pub version: Version,
    pub answer: Result<Learned, ClientError>,
}

struct All {
    shelf: Shelf,
    entries: BTreeMap<String, Entry>,
    connection: u64,
    back_ms: u64,
    numbers: u64,
    uses: u64,
}

pub struct Known(Mutex<All>);

impl Known {
    pub fn on(cache: &Cache) -> Self {
        Self(Mutex::new(All {
            shelf: cache.shelf("known", KEPT_BYTES),
            entries: BTreeMap::new(),
            connection: 0,
            back_ms: 0,
            numbers: 0,
            uses: 0,
        }))
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn connection(&self) -> u64 {
        self.all().connection
    }

    pub(crate) fn is_back(&self) {
        let mut all = self.all();
        all.connection += 1;
        all.back_ms = now_ms();
        for entry in all.entries.values_mut() {
            (entry.tries, entry.next_ms) = (0, 0);
        }
    }

    pub(crate) fn asks_again<E: Endpoint>(&self, slot: &Slot<E>) {
        let mut all = self.all();
        let connection = all.connection;
        if let Some(entry) = all.entries.get_mut(&slot.key) {
            entry.is_stale = !entry.is_asking(connection);
            entry.next_ms = 0;
        }
    }

    pub(crate) fn wants<E: Endpoint<Answer: Sync>>(
        &self,
        slot: &Slot<E>,
        version: &Version,
        now_ms: u64,
    ) -> Next {
        let mut all = self.all();
        let (connection, number) = (all.connection, all.numbers + 1);
        let is_full = all.is_full();
        let entry = all.entry(slot);
        if entry.is_asking(connection) {
            return Next::Nothing;
        }
        if entry.is_current(version, connection) {
            entry.is_known_now(connection);
            return Next::Nothing;
        }
        let rests_until = entry.rests_until(version);
        if rests_until > now_ms {
            return Next::Later(rests_until - now_ms);
        }
        if is_full {
            return Next::Nothing;
        }
        let asking = Asking { number, connection };
        (entry.asking, entry.is_stale) = (Some(asking), false);
        all.numbers = number;
        Next::Ask(number)
    }

    pub(crate) fn wants_once<K: Knowable>(&self, slot: &Slot<K>) -> Option<u64> {
        let mut all = self.all();
        let (connection, number) = (all.connection, all.numbers + 1);
        let is_full = all.is_full();
        let entry = all.entry(slot);
        let failed = entry.failed.as_ref();
        let has_failed = failed.is_some_and(|failed| failed.connection == connection);
        if entry.answered.is_some() || has_failed || entry.is_asking(connection) || is_full {
            return None;
        }
        entry.asking = Some(Asking { number, connection });
        all.numbers = number;
        Some(number)
    }

    pub(crate) fn keeps<K: Knowable>(&self, slot: &Slot<K>, answer: K::Answer, now_ms: u64) {
        let version = Version::newest();
        let mut learned = Learned::new(answer, version.clone(), now_ms);
        let mut all = self.all();
        all.puts(&slot.key, learned.packed.take());
        let connection = all.connection;
        all.entry(slot).learns(learned, version, connection);
    }

    pub(crate) fn went(&self, went: Went, why: String, now_ms: u64) {
        let mut all = self.all();
        let Some(entry) = all.entries.get_mut(&went.key) else {
            return;
        };
        let asking = entry.asking.filter(|it| it.number == went.number);
        let Some(Asking { connection, .. }) = asking else {
            return;
        };
        entry.asking = None;
        match went.answer {
            Ok(mut learned) => {
                let packed = learned.packed.take();
                entry.learns(learned, went.version, connection);
                entry.next_ms = now_ms + AT_MOST_EVERY_MS;
                all.puts(&went.key, packed);
            }
            Err(error) => {
                let (was_refused, last) = (!error.is_no_answer(), TRIES_AFTER_MS.len() - 1);
                let tried = if was_refused { last } else { entry.tries };
                entry.next_ms = now_ms + TRIES_AFTER_MS[tried.min(last)];
                entry.tries += 1;
                entry.failed = Some(Failed {
                    why,
                    was_refused,
                    connection,
                    version: went.version,
                    at_ms: now_ms,
                });
            }
        }
    }

    pub(crate) fn seen<K: Knowable>(
        &self,
        slot: &Slot<K>,
        is_online: bool,
        is_away: bool,
    ) -> Seen<K::Answer> {
        let mut all = self.all();
        let (connection, back_ms) = (all.connection, all.back_ms);
        let entry = all.entry(slot);
        let failed = entry.failed.as_ref();
        let refused = failed.filter(|failed| failed.was_refused && failed.connection == connection);
        let is = match (&entry.answered, refused) {
            (_, Some(failed)) => Is::Refused(failed.why.clone()),
            _ if is_away => Is::Unreachable,
            (None, _) if failed.is_some_and(|failed| !failed.was_refused) => Is::Unreachable,
            (Some(its), _) if is_online && its.connection == Some(connection) => Is::Current,
            _ => Is::Coming,
        };
        let has = match (&entry.answered, &is) {
            (Some(_), _) => Has::AnAnswer,
            (None, Is::Refused(_)) => Has::ARefusal,
            (None, is) => Has::Nothing {
                is_away: *is == Is::Unreachable,
            },
        };
        if let Some(Waited { took, why }) = entry.look.sees(has, back_ms, now_ms()) {
            let what = slot.key.split(' ').next().unwrap_or_default();
            let about = [
                ("rpc.method", what),
                ("error.type", why.unwrap_or_default()),
            ];
            meh_telemetry::timed("meh.ui.ready.duration", took, &about);
        }
        let answered = entry.answered.as_ref();
        Seen {
            answer: answered.and_then(|answered| answered.its.clone().downcast().ok()),
            at_ms: answered.map_or(0, |answered| answered.at_ms),
            is,
        }
    }

    pub(crate) fn forget(&self) {
        self.all().entries.clear();
    }
}

fn file_of(key: &str) -> Option<Key> {
    Key::of_sum(&sum_of(key.as_bytes()))
}

impl All {
    fn is_full(&self) -> bool {
        let going = self.entries.values();
        going.filter(|it| it.is_asking(self.connection)).count() >= MOST_AT_ONCE
    }

    fn puts(&self, key: &str, packed: Option<Vec<u8>>) {
        if let (Some(packed), Some(key)) = (packed, file_of(key)) {
            self.shelf.put(key, packed);
        }
    }

    fn entry<K: Knowable>(&mut self, slot: &Slot<K>) -> &mut Entry {
        self.uses += 1;
        let used = self.uses;
        if !self.entries.contains_key(&slot.key) {
            self.makes_room();
            let kept = file_of(&slot.key).and_then(|key| self.shelf.get(key));
            let kept = kept.and_then(|kept| unpack::<Written<K::Answer>>(&kept));
            let answered = kept.map(|kept| Answered {
                its: Arc::new(kept.answer),
                at_ms: kept.at_ms,
                version: kept.version,
                connection: None,
                is_from_this_app: kept.app == VERSION,
            });
            let entry = Entry {
                answered,
                ..Entry::default()
            };
            self.entries.insert(slot.key.clone(), entry);
        }
        let entry = self.entries.entry(slot.key.clone()).or_default();
        entry.used = used;
        entry
    }

    fn makes_room(&mut self) {
        if self.entries.len() < MOST_IN_MEMORY {
            return;
        }
        let idle = self.entries.iter().filter(|(_, it)| it.asking.is_none());
        let oldest = idle.min_by_key(|(_, it)| it.used);
        if let Some(key) = oldest.map(|(key, _)| key.clone()) {
            self.entries.remove(&key);
        }
    }
}
