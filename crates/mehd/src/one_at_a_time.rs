use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

pub struct OneAtATime<K>(BTreeMap<K, Weak<Mutex<()>>>);

impl<K> Default for OneAtATime<K> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<K: Ord> OneAtATime<K> {
    pub fn of(&mut self, key: K) -> Arc<Mutex<()>> {
        self.0.retain(|_, its| its.strong_count() > 0);
        let known = self.0.get(&key).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let its = Arc::default();
            self.0.insert(key, Arc::downgrade(&its));
            its
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_one_waits_and_nothing_is_kept_after() {
        let mut all = OneAtATime::default();
        let one = all.of(1).try_lock_owned().unwrap();
        assert!(all.of(1).try_lock_owned().is_err());
        assert!(all.of(2).try_lock_owned().is_ok());
        drop(one);
        assert!(all.of(1).try_lock_owned().is_ok());
        all.of(3);
        assert_eq!(all.0.len(), 1);
    }
}
