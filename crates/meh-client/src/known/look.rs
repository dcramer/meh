use std::time::Duration;

const STILL_LOOKS_FOR_MS: u64 = 90_000;
const SLOW_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Has {
    AnAnswer,
    ARefusal,
    Nothing { is_away: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Waited {
    pub took: Duration,
    pub why: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct Look {
    began_ms: u64,
    last_ms: u64,
    is_over: bool,
    was_away: bool,
}

impl Look {
    pub fn sees(&mut self, has: Has, back_ms: u64, now_ms: u64) -> Option<Waited> {
        if now_ms.saturating_sub(self.last_ms.max(back_ms)) > STILL_LOOKS_FOR_MS
            || self.last_ms == 0
        {
            *self = Self {
                began_ms: now_ms,
                ..Self::default()
            };
        }
        self.last_ms = now_ms;
        if self.is_over {
            return None;
        }
        if let Has::Nothing { is_away } = has {
            self.was_away |= is_away;
            return None;
        }
        self.is_over = true;
        let took_ms = now_ms.saturating_sub(self.began_ms);
        let why = match has {
            Has::ARefusal => Some("refused"),
            _ if self.was_away => Some("away"),
            _ => (took_ms > SLOW_MS).then_some("slow"),
        };
        let took = Duration::from_millis(took_ms);
        Some(Waited { took, why })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_300_000_000;
    const AWAY: Has = Has::Nothing { is_away: true };
    const COMING: Has = Has::Nothing { is_away: false };

    fn waited(took_ms: u64, why: Option<&'static str>) -> Option<Waited> {
        let took = Duration::from_millis(took_ms);
        Some(Waited { took, why })
    }

    #[test]
    fn whats_here_already_is_told_once_for_each_look() {
        let mut look = Look::default();
        assert_eq!(look.sees(Has::AnAnswer, 0, NOW), waited(0, None));
        assert_eq!(look.sees(Has::AnAnswer, 0, NOW + 60_000), None);
        let later = NOW + 60_000 + STILL_LOOKS_FOR_MS + 1;
        assert_eq!(look.sees(Has::AnAnswer, 0, later), waited(0, None));
    }

    #[test]
    fn it_says_why_there_was_nothing_to_show() {
        for (nothing, then, took_ms, why) in [
            (COMING, Has::AnAnswer, 400, None),
            (COMING, Has::AnAnswer, 3_000, Some("slow")),
            (AWAY, Has::AnAnswer, 3_000, Some("away")),
            (COMING, Has::ARefusal, 400, Some("refused")),
        ] {
            let mut look = Look::default();
            assert_eq!(look.sees(nothing, 0, NOW), None);
            assert_eq!(look.sees(then, 0, NOW + took_ms), waited(took_ms, why));
        }
    }

    #[test]
    fn a_long_absence_counts_only_for_who_still_looks() {
        let hour = 3_600_000;
        for (looks_again_ms, took_ms) in [(100, hour + 1_100), (STILL_LOOKS_FOR_MS + 1, 1_000)] {
            let mut look = Look::default();
            look.sees(AWAY, 0, NOW);
            let (back, again) = (NOW + hour, NOW + hour + looks_again_ms);
            assert_eq!(look.sees(COMING, back, again), None);
            let waited = look.sees(Has::AnAnswer, back, again + 1_000).unwrap();
            assert_eq!(waited.took, Duration::from_millis(took_ms));
        }
    }
}
