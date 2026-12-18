use crate::now_ms;
use meh_proto::known::Known;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Trouble {
    #[error("{0} isn't signed in. Sign in under Settings > Connectors")]
    SignedOut(&'static str),
    #[error("couldn't reach {0}")]
    Unreachable(&'static str),
    #[error("{0} is rate limiting meh, so this may be out of date")]
    Limited(&'static str),
    #[error("{0}")]
    Refused(String),
}

pub type Result<T> = std::result::Result<T, Trouble>;
type Each<S, T> = BTreeMap<<S as Source>::Key, Result<T>>;

pub trait Source: Send + Sync + 'static {
    type Key: Clone + Ord + Send + Sync;
    type Value: Clone + PartialEq + Send + Sync;

    fn peek(&self, keys: &[Self::Key]) -> impl Future<Output = Result<Each<Self, String>>> + Send;

    fn read(
        &self,
        keys: &[Self::Key],
    ) -> impl Future<Output = Result<Each<Self, Self::Value>>> + Send;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held<T> {
    #[serde(flatten)]
    pub known: Known<T>,
    mark: String,
}

type Tell<S> = Box<dyn Fn(&<S as Source>::Key, Option<&Held<<S as Source>::Value>>) + Send + Sync>;

pub struct Kept<S: Source> {
    source: S,
    held: Mutex<BTreeMap<S::Key, Held<S::Value>>>,
    asking: tokio::sync::Mutex<()>,
    tell: Tell<S>,
}

impl<S: Source> Kept<S> {
    pub fn new(
        source: S,
        held: BTreeMap<S::Key, Held<S::Value>>,
        tell: impl Fn(&S::Key, Option<&Held<S::Value>>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            source,
            held: Mutex::new(held),
            asking: tokio::sync::Mutex::default(),
            tell: Box::new(tell),
        }
    }

    pub fn is_broken(&self) -> bool {
        self.held.is_poisoned()
    }

    pub fn known(&self, key: &S::Key) -> Option<Known<S::Value>> {
        let held = self.held.lock().unwrap();
        held.get(key).map(|held| held.known.clone())
    }

    pub async fn get(&self, key: &S::Key, at_most: Duration) -> Result<Known<S::Value>> {
        let fresh = || {
            let now = now_ms();
            let oldest = now.saturating_sub(at_most.as_millis() as u64);
            let known = self.known(key)?;
            (known.as_of_ms > oldest && known.as_of_ms <= now).then_some(known)
        };
        if let Some(known) = fresh() {
            return Ok(known);
        }
        let _one_at_a_time = self.asking.lock().await;
        if let Some(known) = fresh() {
            return Ok(known);
        }
        self.look(key).await
    }

    pub async fn change(
        &self,
        work: impl Future<Output = Result<S::Key>>,
    ) -> Result<Known<S::Value>> {
        let _one_at_a_time = self.asking.lock().await;
        let key = work.await?;
        self.look(&key).await
    }

    pub async fn refresh(&self, keys: &[S::Key]) -> BTreeMap<S::Key, Trouble> {
        let _one_at_a_time = self.asking.lock().await;
        self.look_at(keys).await
    }

    pub fn keep_only(&self, wanted: &BTreeSet<S::Key>) {
        let mut held = self.held.lock().unwrap();
        let gone: Vec<_> = held.keys().filter(|key| !wanted.contains(key)).collect();
        let gone: Vec<_> = gone.into_iter().cloned().collect();
        held.retain(|key, _| wanted.contains(key));
        drop(held);
        gone.iter().for_each(|key| (self.tell)(key, None));
    }

    async fn look(&self, key: &S::Key) -> Result<Known<S::Value>> {
        let trouble = self.look_at(std::slice::from_ref(key)).await.remove(key);
        match (self.known(key), trouble) {
            (Some(known), _) => Ok(known),
            (None, Some(trouble)) => Err(trouble),
            (None, None) => Err(Trouble::Refused("there's no answer about that".into())),
        }
    }

    async fn look_at(&self, keys: &[S::Key]) -> BTreeMap<S::Key, Trouble> {
        let asked_ms = now_ms();
        let mut troubles = BTreeMap::new();
        let peeked = self.source.peek(keys).await;
        let mut marks = BTreeMap::new();
        for (key, mark) in peeked.unwrap_or_else(|trouble| none(keys, &trouble)) {
            match mark {
                Ok(mark) if self.is_same(&key, &mark, asked_ms) => {}
                Ok(mark) => drop(marks.insert(key, mark)),
                Err(trouble) => drop(troubles.insert(key, trouble)),
            }
        }
        if !marks.is_empty() {
            let changed: Vec<_> = marks.keys().cloned().collect();
            let read = self.source.read(&changed).await;
            for (key, value) in read.unwrap_or_else(|trouble| none(&changed, &trouble)) {
                let Some(mark) = marks.remove(&key) else {
                    continue;
                };
                match value {
                    Ok(is) => {
                        let (as_of_ms, trouble) = (asked_ms, None);
                        let known = Known {
                            is,
                            as_of_ms,
                            trouble,
                        };
                        self.put(&key, Held { known, mark });
                    }
                    Err(trouble) => drop(troubles.insert(key, trouble)),
                }
            }
        }
        for (key, trouble) in &troubles {
            let held = self.held.lock().unwrap().get(key).cloned();
            if let Some(mut held) = held {
                held.known.trouble = Some(trouble.to_string());
                self.put(key, held);
            }
        }
        troubles
    }

    fn is_same(&self, key: &S::Key, mark: &str, asked_ms: u64) -> bool {
        let held = self.held.lock().unwrap().get(key).cloned();
        let Some(mut held) = held.filter(|held| held.mark == mark) else {
            return false;
        };
        (held.known.as_of_ms, held.known.trouble) = (asked_ms, None);
        self.put(key, held);
        true
    }

    fn put(&self, key: &S::Key, new: Held<S::Value>) {
        let old = self.held.lock().unwrap().insert(key.clone(), new.clone());
        let is_news = old.is_none_or(|old| {
            (&old.known.is, &old.known.trouble) != (&new.known.is, &new.known.trouble)
        });
        if is_news {
            (self.tell)(key, Some(&new));
        }
    }
}

fn none<K: Clone + Ord, T>(keys: &[K], trouble: &Trouble) -> BTreeMap<K, Result<T>> {
    let each = keys.iter().map(|key| (key.clone(), Err(trouble.clone())));
    each.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::Relaxed};

    #[derive(Default)]
    struct Shelf {
        books: Mutex<BTreeMap<u8, (u32, &'static str)>>,
        asked: Mutex<Vec<String>>,
        is_shut: AtomicBool,
    }

    impl Shelf {
        async fn find<T>(
            &self,
            what: &str,
            keys: &[u8],
            get: impl Fn(&(u32, &'static str)) -> T,
        ) -> Result<BTreeMap<u8, Result<T>>> {
            self.asked.lock().unwrap().push(format!("{what} {keys:?}"));
            tokio::task::yield_now().await;
            if self.is_shut.load(Relaxed) {
                return Err(Trouble::Unreachable("The shelf"));
            }
            let books = self.books.lock().unwrap();
            let none = || Trouble::Refused("no such book".into());
            let each = keys
                .iter()
                .map(|key| (*key, books.get(key).map(&get).ok_or_else(none)));
            Ok(each.collect())
        }

        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut self.asked.lock().unwrap())
        }
    }

    impl Source for Arc<Shelf> {
        type Key = u8;
        type Value = &'static str;

        async fn peek(&self, keys: &[u8]) -> Result<Each<Self, String>> {
            self.find("peek", keys, |book| book.0.to_string()).await
        }

        async fn read(&self, keys: &[u8]) -> Result<Each<Self, &'static str>> {
            self.find("read", keys, |book| book.1).await
        }
    }

    type News = Arc<Mutex<Vec<(u8, Option<(&'static str, bool)>)>>>;

    fn kept() -> (Arc<Shelf>, Kept<Arc<Shelf>>, News) {
        let (shelf, news) = (Arc::new(Shelf::default()), News::default());
        shelf.books.lock().unwrap().insert(1, (1, "one"));
        shelf.books.lock().unwrap().insert(2, (1, "two"));
        let telling = news.clone();
        let kept = Kept::new(shelf.clone(), BTreeMap::new(), move |key, held| {
            let said = held.map(|held| (held.known.is, held.known.trouble.is_some()));
            telling.lock().unwrap().push((*key, said));
        });
        (shelf, kept, news)
    }

    const NOW: Duration = Duration::ZERO;
    const EVER: Duration = Duration::from_secs(3600);

    #[tokio::test]
    async fn the_same_question_is_asked_once() {
        let (shelf, kept, _) = kept();
        let (a, b) = tokio::join!(kept.get(&1, EVER), kept.get(&1, EVER));
        assert_eq!((a.unwrap().is, b.unwrap().is), ("one", "one"));
        kept.get(&1, EVER).await.unwrap();
        assert_eq!(shelf.asked(), ["peek [1]", "read [1]"]);
    }

    #[tokio::test]
    async fn an_answer_from_the_future_is_asked_for_again() {
        let (shelf, kept, _) = kept();
        kept.get(&1, EVER).await.unwrap();
        let ahead = now_ms() + 2 * EVER.as_millis() as u64;
        let set = |held: &mut Held<_>| held.known.as_of_ms = ahead;
        kept.held.lock().unwrap().get_mut(&1).map(set).unwrap();
        shelf.asked();
        assert!(kept.get(&1, EVER).await.unwrap().as_of_ms < ahead);
        assert_eq!(shelf.asked(), ["peek [1]"]);
    }

    #[tokio::test]
    async fn only_what_changed_is_read_and_told() {
        let (shelf, kept, news) = kept();
        kept.refresh(&[1, 2]).await;
        kept.refresh(&[1, 2]).await;
        assert_eq!(shelf.asked(), ["peek [1, 2]", "read [1, 2]", "peek [1, 2]"]);
        shelf.books.lock().unwrap().insert(2, (2, "too"));
        assert_eq!(kept.get(&2, NOW).await.unwrap().is, "too");
        assert_eq!(shelf.asked(), ["peek [2]", "read [2]"]);
        let told = [(1, "one"), (2, "two"), (2, "too")].map(|(key, is)| (key, Some((is, false))));
        assert_eq!(*news.lock().unwrap(), told);
    }

    #[tokio::test]
    async fn an_old_answer_with_its_trouble_is_better_than_none() {
        let (shelf, kept, news) = kept();
        let before = kept.get(&1, NOW).await.unwrap();
        shelf.is_shut.store(true, Relaxed);
        let old = kept.get(&1, NOW).await.unwrap();
        assert_eq!((old.is, old.as_of_ms), ("one", before.as_of_ms));
        assert_eq!(old.trouble.as_deref(), Some("couldn't reach The shelf"));
        assert_eq!(
            kept.get(&2, NOW).await,
            Err(Trouble::Unreachable("The shelf"))
        );
        shelf.is_shut.store(false, Relaxed);
        kept.refresh(&[1]).await;
        assert_eq!(kept.known(&1).unwrap().trouble, None);
        let troubles = news
            .lock()
            .unwrap()
            .iter()
            .map(|(_, said)| said.unwrap().1)
            .collect::<Vec<_>>();
        assert_eq!(troubles, [false, true, false]);
        let none = Trouble::Refused("no such book".into());
        assert_eq!(kept.get(&3, NOW).await, Err(none));
    }

    #[tokio::test]
    async fn a_change_is_read_back_and_a_failed_one_isnt() {
        let (shelf, kept, _) = kept();
        kept.get(&1, NOW).await.unwrap();
        let writes = async {
            shelf.books.lock().unwrap().insert(1, (2, "won"));
            Ok(1)
        };
        assert_eq!(kept.change(writes).await.unwrap().is, "won");
        shelf.asked();
        let no = Trouble::Refused("no".into());
        let refused = no.clone();
        assert_eq!(kept.change(async { Err(refused) }).await, Err(no));
        assert!(shelf.asked().is_empty());
    }

    #[tokio::test]
    async fn what_nobody_wants_is_forgotten() {
        let (_, kept, news) = kept();
        kept.refresh(&[1, 2]).await;
        kept.keep_only(&[2].into());
        assert_eq!((kept.known(&1), kept.known(&2).is_some()), (None, true));
        assert_eq!(news.lock().unwrap().last(), Some(&(1, None)));
    }
}
