//! Hybrid logical clocks (GW10).
//!
//! Shared state orders writes by these, so a computer with a wrong clock can't
//! win or lose every conflict. Ties break on the device, so every gateway picks
//! the same winner.

use crate::id::DeviceId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Stamp {
    // Field order is the comparison order.
    pub ms: u64,
    pub count: u32,
    pub device: DeviceId,
}

/// How far ahead of us another device's clock may be before we refuse its stamp.
/// Without a bound, one bad clock would drag everyone's into the future for good.
pub const MAX_DRIFT_MS: u64 = 5 * 60 * 1000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error(
    "that change is dated {ahead_ms} ms in the future; check the clock on the device that made it"
)]
pub struct TooFarAhead {
    pub ahead_ms: u64,
}

#[derive(Debug)]
pub struct Clock {
    device: DeviceId,
    ms: u64,
    count: u32,
}

impl Clock {
    pub fn new(device: DeviceId) -> Self {
        Self {
            device,
            ms: 0,
            count: 0,
        }
    }

    /// Continue after the newest stamp in the store, so a restart never reuses one.
    pub fn resume(device: DeviceId, newest: Option<Stamp>) -> Self {
        newest.map_or_else(
            || Self::new(device),
            |s| Self {
                device,
                ms: s.ms,
                count: s.count,
            },
        )
    }

    /// Stamp a local change.
    pub fn tick(&mut self, now_ms: u64) -> Stamp {
        self.advance(now_ms.max(self.ms), self.count)
    }

    /// Take in a stamp from another device, so our next one sorts after it.
    pub fn observe(&mut self, seen: Stamp, now_ms: u64) -> Result<(), TooFarAhead> {
        let ahead_ms = seen.ms.saturating_sub(now_ms);
        if ahead_ms > MAX_DRIFT_MS {
            return Err(TooFarAhead { ahead_ms });
        }
        let ms = now_ms.max(self.ms).max(seen.ms);
        let count = match (ms == self.ms, ms == seen.ms) {
            (true, true) => self.count.max(seen.count),
            (true, false) => self.count,
            (false, true) => seen.count,
            (false, false) => 0,
        };
        (self.ms, self.count) = (ms, count);
        Ok(())
    }

    fn advance(&mut self, ms: u64, count: u32) -> Stamp {
        self.count = if ms == self.ms { count + 1 } else { 0 };
        self.ms = ms;
        Stamp {
            ms,
            count: self.count,
            device: self.device,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> Clock {
        Clock::new(DeviceId::new(1))
    }

    #[test]
    fn always_moves_forward_even_if_the_wall_clock_does_not() {
        let mut c = clock();
        let stamps: Vec<_> = [100, 100, 50, 101].map(|now| c.tick(now)).into();
        assert!(stamps.windows(2).all(|w| w[0] < w[1]), "{stamps:?}");
    }

    #[test]
    fn a_reply_sorts_after_what_it_replies_to_when_our_clock_is_behind() {
        let (mut ahead, mut behind) = (clock(), clock());
        let first = ahead.tick(10_000);
        behind.observe(first, 9_000).unwrap();
        assert!(behind.tick(9_001) > first);
    }

    #[test]
    fn refuses_a_clock_that_is_far_ahead_and_is_not_moved_by_it() {
        let (mut wrong, mut right) = (clock(), clock());
        let bad = wrong.tick(1_000 + MAX_DRIFT_MS + 1);
        assert_eq!(
            right.observe(bad, 1_000),
            Err(TooFarAhead {
                ahead_ms: MAX_DRIFT_MS + 1
            })
        );
        assert_eq!(right.tick(1_000).ms, 1_000);
    }

    #[test]
    fn resuming_never_repeats_a_stamp() {
        let mut c = clock();
        let last = c.tick(500);
        assert!(Clock::resume(last.device, Some(last)).tick(500) > last);
    }
}
