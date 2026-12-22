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
    took: Duration,
    why: Option<&'static str>,
}

impl Waited {
    pub fn tell(self, what: &str) {
        let about = [
            ("rpc.method", what),
            ("error.type", self.why.unwrap_or_default()),
        ];
        meh_telemetry::timed("meh.ui.ready.duration", self.took, &about);
    }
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
        if self.is_over {
            return None;
        }
        if self.last_ms == 0 || self.was_absent(back_ms, now_ms) {
            (self.began_ms, self.was_away) = (now_ms, false);
        }
        self.last_ms = now_ms;
        if let Has::Nothing { is_away } = has {
            self.was_away |= is_away;
            return None;
        }
        self.is_over = true;
        Some(match has {
            Has::ARefusal => self.waited(now_ms, Some("refused")),
            _ => self.waited(now_ms, self.why_it_took_long(now_ms)),
        })
    }

    pub fn gives_up(&mut self, back_ms: u64, now_ms: u64) -> Option<Waited> {
        if self.is_over || self.last_ms == 0 || self.was_absent(back_ms, now_ms) {
            return None;
        }
        self.is_over = true;
        let why = self.why_it_took_long(now_ms)?;
        Some(self.waited(now_ms, Some(why)))
    }

    fn was_absent(&self, back_ms: u64, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.last_ms.max(back_ms)) > STILL_LOOKS_FOR_MS
    }

    fn why_it_took_long(&self, now_ms: u64) -> Option<&'static str> {
        match self.was_away {
            true => Some("away"),
            false => (now_ms.saturating_sub(self.began_ms) > SLOW_MS).then_some("slow"),
        }
    }

    fn waited(&self, now_ms: u64, why: Option<&'static str>) -> Waited {
        let took = Duration::from_millis(now_ms.saturating_sub(self.began_ms));
        Waited { took, why }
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
        assert_eq!(look.gives_up(0, NOW + 60_000), None);
    }

    #[test]
    fn who_leaves_before_anything_came_is_told_of_too() {
        for (nothing, took_ms, gave_up) in [
            (COMING, 400, None),
            (COMING, 3_000, waited(3_000, Some("slow"))),
            (AWAY, 400, waited(400, Some("away"))),
            (AWAY, STILL_LOOKS_FOR_MS + 1, None),
        ] {
            let mut look = Look::default();
            assert_eq!(look.sees(nothing, 0, NOW), None);
            assert_eq!(look.gives_up(0, NOW + took_ms), gave_up);
        }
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
