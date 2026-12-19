pub use super::shared::trouble::{Result, Trouble};
use crate::now_ms;
use meh_proto::known::Known;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

pub trait Source: Send + Sync + 'static {
    type Key: Clone + Ord + Send + Sync;
    type Value: Clone + PartialEq + Send + Sync;

    fn read(&self, key: &Self::Key) -> impl Future<Output = Result<Self::Value>> + Send;
}

type Turn = Arc<tokio::sync::Mutex<()>>;

pub struct Kept<S: Source> {
    source: S,
    held: Mutex<BTreeMap<S::Key, Known<S::Value>>>,
    asking: Mutex<BTreeMap<S::Key, Turn>>,
}

impl<S: Source> Kept<S> {
    pub fn new(source: S) -> Self {
        Self {
            source,
            held: Mutex::default(),
            asking: Mutex::default(),
        }
    }

    pub fn is_broken(&self) -> bool {
        self.held.is_poisoned()
    }

    pub fn known(&self, key: &S::Key) -> Option<Known<S::Value>> {
        self.held.lock().unwrap().get(key).cloned()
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
        let turn = {
            let mut asking = self.asking.lock().unwrap();
            asking.retain(|_, turn| Arc::strong_count(turn) > 1);
            asking.entry(key.clone()).or_default().clone()
        };
        let _its_turn = turn.lock().await;
        if let Some(known) = fresh() {
            return Ok(known);
        }
        let as_of_ms = now_ms();
        let read = self.source.read(key).await;
        let before = self.known(key);
        let known = match (read, before) {
            (Ok(is), _) => Known {
                is,
                as_of_ms,
                trouble: None,
            },
            (Err(trouble), Some(before)) => Known {
                trouble: Some(trouble.to_string()),
                ..before
            },
            (Err(trouble), None) => return Err(trouble),
        };
        let mut held = self.held.lock().unwrap();
        held.insert(key.clone(), known.clone());
        Ok(known)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::soon;
    use std::{
        collections::BTreeSet,
        sync::atomic::{AtomicBool, Ordering::Relaxed},
    };

    #[derive(Default)]
    struct Shelf {
        asked: Mutex<Vec<u8>>,
        is_shut: AtomicBool,
        slow: Mutex<BTreeSet<u8>>,
    }

    impl Shelf {
        fn is_slow(&self, key: u8) -> bool {
            self.slow.lock().unwrap().contains(&key)
        }

        fn asked(&self) -> Vec<u8> {
            std::mem::take(&mut self.asked.lock().unwrap())
        }
    }

    impl Source for Arc<Shelf> {
        type Key = u8;
        type Value = &'static str;

        async fn read(&self, key: &u8) -> Result<&'static str> {
            self.asked.lock().unwrap().push(*key);
            tokio::task::yield_now().await;
            while self.is_slow(*key) {
                tokio::task::yield_now().await;
            }
            if self.is_shut.load(Relaxed) {
                return Err(Trouble::Unreachable("The shelf"));
            }
            let books = BTreeMap::from([(1, "one"), (2, "two")]);
            let book = books.get(key).copied();
            book.ok_or_else(|| Trouble::Refused("no such book".into()))
        }
    }

    fn kept() -> (Arc<Shelf>, Kept<Arc<Shelf>>) {
        let shelf = Arc::new(Shelf::default());
        (shelf.clone(), Kept::new(shelf))
    }

    const NOW: Duration = Duration::ZERO;
    const EVER: Duration = Duration::from_secs(3600);

    #[tokio::test]
    async fn the_same_question_is_asked_once() {
        let (shelf, kept) = kept();
        let (a, b) = tokio::join!(kept.get(&1, EVER), kept.get(&1, EVER));
        assert_eq!((a.unwrap().is, b.unwrap().is), ("one", "one"));
        kept.get(&1, EVER).await.unwrap();
        assert_eq!(shelf.asked(), [1]);
        kept.get(&1, NOW).await.unwrap();
        assert_eq!(shelf.asked(), [1]);
    }

    #[tokio::test]
    async fn a_slow_one_holds_up_only_itself() {
        let (shelf, kept) = kept();
        shelf.slow.lock().unwrap().insert(1);
        let others = async {
            assert_eq!(kept.get(&2, NOW).await.unwrap().is, "two");
            assert_eq!(kept.known(&1), None);
            shelf.slow.lock().unwrap().clear();
        };
        let all = async { tokio::join!(kept.get(&1, EVER), kept.get(&1, EVER), others) };
        let (slow, same, ()) = soon(all).await;
        assert_eq!((slow.unwrap().is, same.unwrap().is), ("one", "one"));
        assert_eq!(shelf.asked(), [1, 2]);
        kept.get(&2, NOW).await.unwrap();
        assert_eq!(kept.asking.lock().unwrap().len(), 1, "done ones are let go");
    }

    #[tokio::test]
    async fn an_answer_from_the_future_is_asked_for_again() {
        let (shelf, kept) = kept();
        kept.get(&1, EVER).await.unwrap();
        let ahead = now_ms() + 2 * EVER.as_millis() as u64;
        let set = |known: &mut Known<_>| known.as_of_ms = ahead;
        kept.held.lock().unwrap().get_mut(&1).map(set).unwrap();
        shelf.asked();
        assert!(kept.get(&1, EVER).await.unwrap().as_of_ms < ahead);
        assert_eq!(shelf.asked(), [1]);
    }

    #[tokio::test]
    async fn an_old_answer_with_its_trouble_is_better_than_none() {
        let (shelf, kept) = kept();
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
        assert_eq!(kept.get(&1, NOW).await.unwrap().trouble, None);
        let none = Trouble::Refused("no such book".into());
        assert_eq!(kept.get(&3, NOW).await, Err(none));
    }
}
