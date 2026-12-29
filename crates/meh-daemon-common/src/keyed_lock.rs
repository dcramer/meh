use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

pub struct KeyedLock<K>(BTreeMap<K, Weak<Mutex<()>>>);

impl<K> Default for KeyedLock<K> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Ord> KeyedLock<K> {
    pub fn get(&mut self, key: K) -> Arc<Mutex<()>> {
        self.0.retain(|_, lock| lock.strong_count() > 0);
        let existing = self.0.get(&key).and_then(Weak::upgrade);
        existing.unwrap_or_else(|| {
            let lock = Arc::default();
            self.0.insert(key, Arc::downgrade(&lock));
            lock
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_one_waits_and_nothing_is_kept_after() {
        let mut locks = KeyedLock::default();
        let one = locks.get(1).try_lock_owned().unwrap();
        assert!(locks.get(1).try_lock_owned().is_err());
        assert!(locks.get(2).try_lock_owned().is_ok());
        drop(one);
        assert!(locks.get(1).try_lock_owned().is_ok());
        locks.get(3);
        assert_eq!(locks.0.len(), 1);
    }
}
