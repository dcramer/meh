use serde::{Deserialize, Serialize};

const SECOND_MS: u64 = 1000;
const MINUTE_MS: u64 = 60 * SECOND_MS;
const HOUR_MS: u64 = 60 * MINUTE_MS;
pub const SETTLES_MS: u64 = 5 * SECOND_MS;
pub const COOLDOWN_MS: u64 = MINUTE_MS;
pub const MOST_IN_A_ROW: u32 = 3;
pub const MOST_IN_AN_HOUR: usize = 6;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct EventWakes {
    in_a_row: u32,
    at_ms: Vec<u64>,
}

impl EventWakes {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn hears_a_person(&mut self) {
        self.in_a_row = 0;
    }

    pub fn wakes(&mut self, now_ms: u64) {
        self.in_a_row = self.in_a_row.saturating_add(1);
        self.at_ms.push(now_ms);
        let extra = self.at_ms.len().saturating_sub(MOST_IN_AN_HOUR);
        self.at_ms.drain(..extra);
    }

    pub fn wasnt_received(&mut self) {
        self.in_a_row = self.in_a_row.saturating_sub(1);
    }

    #[must_use]
    pub fn next_ms(&self, arrived_ms: u64, now_ms: u64) -> Option<u64> {
        if self.in_a_row >= MOST_IN_A_ROW {
            return None;
        }
        let passed = |at: &&u64| **at <= now_ms;
        let settled_ms = Some(&arrived_ms).filter(passed).map(|at| at + SETTLES_MS);
        let rested_ms = self.at_ms.iter().filter(passed).max();
        let rested_ms = rested_ms.map(|at| at + COOLDOWN_MS);
        let is_full = self.at_ms.iter().filter(passed).count() >= MOST_IN_AN_HOUR;
        let oldest_ms = self.at_ms.iter().filter(|_| is_full).min();
        let has_room_ms = oldest_ms.map(|at| at + HOUR_MS);
        let all = [settled_ms, rested_ms, has_room_ms];
        all.into_iter().flatten().max().or(Some(now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_307_200_000;

    #[test]
    fn a_burst_settles_before_it_wakes_a_thread() {
        let its = EventWakes::default();
        assert_eq!(its.next_ms(NOW, NOW), Some(NOW + SETTLES_MS));
        assert_eq!(its.next_ms(NOW, NOW + HOUR_MS), Some(NOW + SETTLES_MS));
    }

    #[test]
    fn three_in_a_row_wait_for_a_person() {
        let (mut its, mut now_ms) = (EventWakes::default(), NOW);
        for _ in 0..MOST_IN_A_ROW {
            assert!(
                its.next_ms(NOW, now_ms)
                    .is_some_and(|at| at <= now_ms + COOLDOWN_MS)
            );
            its.wakes(now_ms);
            assert!(
                its.next_ms(NOW, now_ms)
                    .is_none_or(|at| at == now_ms + COOLDOWN_MS)
            );
            now_ms += COOLDOWN_MS;
        }
        assert_eq!(its.next_ms(NOW, now_ms + 10 * HOUR_MS), None);
        its.hears_a_person();
        assert!(its.next_ms(NOW, now_ms).is_some_and(|at| at <= now_ms));
    }

    #[test]
    fn a_person_doesnt_lift_the_limit_of_an_hour() {
        let mut its = EventWakes::default();
        for n in 0..MOST_IN_AN_HOUR as u64 {
            its.hears_a_person();
            its.wakes(NOW + n * COOLDOWN_MS);
        }
        its.hears_a_person();
        let now_ms = NOW + 20 * MINUTE_MS;
        assert_eq!(its.next_ms(NOW, now_ms), Some(NOW + HOUR_MS));
    }

    #[test]
    fn a_clock_that_was_set_back_holds_nothing_up() {
        let mut its = EventWakes::default();
        its.wakes(NOW + HOUR_MS);
        assert_eq!(its.next_ms(NOW + HOUR_MS, NOW), Some(NOW));
    }
}
