use super::kept::{self, Kept, Source, Trouble};
use meh_proto::known::Known;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

pub const LARGEST: usize = 2 * 1024 * 1024;
const MOST_HELD: usize = 8 * 1024 * 1024;

pub fn refused(why: impl Into<String>) -> Trouble {
    Trouble::Refused(why.into())
}

pub fn too_big() -> Trouble {
    refused("that answer is too big. Ask for less at once")
}

pub struct Asked<S: Source<Value = Arc<str>>> {
    answers: Kept<S>,
    recent: Mutex<VecDeque<(S::Key, usize)>>,
}

impl<S: Source<Value = Arc<str>>> Asked<S> {
    pub fn of(source: S) -> Self {
        Self {
            answers: Kept::new(source, BTreeMap::new(), |_, _| {}),
            recent: Mutex::default(),
        }
    }

    pub fn is_broken(&self) -> bool {
        self.answers.is_broken() || self.recent.is_poisoned()
    }

    pub fn forget(&self) {
        self.recent.lock().unwrap().clear();
        self.answers.keep_only(&BTreeSet::new());
    }

    pub async fn get(&self, key: &S::Key, at_most: Duration) -> kept::Result<Known<Arc<str>>> {
        let known = self.answers.get(key, at_most).await?;
        let mut recent = self.recent.lock().unwrap();
        self.answers
            .keep_only(&used(&mut recent, key, known.is.len()));
        Ok(known)
    }
}

fn used<K: Clone + Ord>(recent: &mut VecDeque<(K, usize)>, key: &K, size: usize) -> BTreeSet<K> {
    recent.retain(|(had, _)| had != key);
    recent.push_front((key.clone(), size));
    let mut room = MOST_HELD;
    let fits = recent.iter().take_while(|(_, size)| {
        let left = room.checked_sub(*size);
        room = left.unwrap_or_default();
        left.is_some()
    });
    let fits = fits.count();
    recent.truncate(fits);
    recent.iter().map(|(key, _)| key.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_asked_longest_ago_makes_room() {
        let mut recent = VecDeque::new();
        let third = MOST_HELD / 3;
        for at in 0..3 {
            assert_eq!(used(&mut recent, &at, third).len(), at + 1);
        }
        used(&mut recent, &0, third);
        let held = used(&mut recent, &3, third);
        assert_eq!(held, BTreeSet::from([2, 0, 3]));
        assert!(used(&mut recent, &4, MOST_HELD + 1).is_empty());
    }
}
