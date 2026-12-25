use std::time::{Duration, Instant};

const FOR: Duration = Duration::from_secs(60 * 60);
const MAY_JUMP_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Default)]
pub struct SteadyClock {
    looked: Option<(u64, Instant)>,
    since: Option<Instant>,
}

impl SteadyClock {
    pub fn is_steady(&mut self, now_ms: u64, at: Instant) -> bool {
        let is_as_expected = self.looked.is_some_and(|(before_ms, before)| {
            let passed = at.saturating_duration_since(before).as_millis() as u64;
            now_ms.abs_diff(before_ms.saturating_add(passed)) < MAY_JUMP_MS
        });
        self.looked = Some((now_ms, at));
        let since = *self.since.insert(match self.since {
            Some(since) if is_as_expected => since,
            _ => at,
        });
        at.saturating_duration_since(since) >= FOR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_is_trusted_an_hour_after_it_started_or_jumped() {
        const MINUTE: u64 = 60 * 1000;
        let (mut clock, start) = (SteadyClock::default(), Instant::now());
        let mut looks = |minute: u64, ahead: u64| {
            let at = start + Duration::from_millis(minute * MINUTE);
            clock.is_steady((1000 + minute + ahead) * MINUTE, at)
        };
        assert!(!looks(0, 0) && !looks(59, 0) && looks(60, 0));
        assert!(looks(70, 600), "it slept for the night");
        assert!(!looks(80, 50_000) && !looks(90, 50_000), "it jumped ahead");
        assert!(!looks(100, 600) && !looks(159, 600), "and back");
        assert!(looks(160, 600));
        assert!(!looks(170, 600 + 24 * 60), "by a day");
    }
}
