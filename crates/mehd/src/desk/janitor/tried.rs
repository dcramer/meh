use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(60 * 60);
const GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

struct Times {
    first: Instant,
    last: Instant,
}

pub struct Tried<K>(HashMap<K, Times>);

impl<K> Default for Tried<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash> Tried<K> {
    pub fn in_vain(&mut self, what: K, now: Instant) {
        let times = self.0.entry(what).or_insert(Times {
            first: now,
            last: now,
        });
        times.last = now;
    }

    pub fn went_well(&mut self, what: &K) {
        self.0.remove(what);
    }

    pub fn is_too_soon(&self, what: &K, now: Instant) -> bool {
        let times = self.0.get(what);
        times.is_some_and(|it| now.saturating_duration_since(it.last) < TRIES_AGAIN_AFTER)
    }

    pub fn has_tried_long_enough(&self, what: &K, now: Instant) -> bool {
        self.0.contains_key(what) && !self.may_still_work(what, now)
    }

    pub fn may_still_work(&self, what: &K, now: Instant) -> bool {
        let times = self.0.get(what);
        times.is_some_and(|it| now.saturating_duration_since(it.first) < GIVES_UP_AFTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_didnt_work_is_tried_again_in_an_hour_and_given_up_after_a_day() {
        let (mut tried, start) = (Tried::default(), Instant::now());
        assert!(!tried.is_too_soon(&1, start) && !tried.may_still_work(&1, start));
        tried.in_vain(1, start);
        assert!(tried.is_too_soon(&1, start + TRIES_AGAIN_AFTER / 2));
        let later = start + TRIES_AGAIN_AFTER;
        assert!(!tried.is_too_soon(&1, later));
        tried.in_vain(1, later);
        assert!(tried.is_too_soon(&1, later) && tried.may_still_work(&1, later));
        assert!(!tried.may_still_work(&1, start + GIVES_UP_AFTER));
        assert!(!tried.has_tried_long_enough(&1, later));
        assert!(tried.has_tried_long_enough(&1, start + GIVES_UP_AFTER));
        assert!(!tried.has_tried_long_enough(&2, start + GIVES_UP_AFTER));
        tried.went_well(&1);
        assert!(!tried.is_too_soon(&1, later));
    }
}
