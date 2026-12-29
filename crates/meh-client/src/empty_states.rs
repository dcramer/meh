use crate::formatting::local;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    NewThread,
    AllQuiet,
    NothingFound,
}

impl Moment {
    pub const ALL: [Self; 3] = [Self::NewThread, Self::AllQuiet, Self::NothingFound];

    pub fn lines(self, hour: i8) -> &'static [&'static str] {
        match (self, hour) {
            (Self::NewThread, 5..=11) => &["Good morning."],
            (Self::NewThread, 12..=16) => &["Good afternoon."],
            (Self::NewThread, _) => &["Good evening."],
            (Self::AllQuiet, _) => &[
                "Nothing needs you.",
                "All quiet. Nothing needs you.",
                "Nothing needs you. Go outside.",
                "Nothing needs you. Don't take it personally.",
                "Nothing needs you. Meh.",
            ],
            (Self::NothingFound, _) => &["No matches.", "No matches. Try fewer letters."],
        }
    }
}

pub fn say(moment: Moment, now: u64) -> &'static str {
    let now = local(now);
    let lines = moment.lines(now.hour());
    let day = now.day_of_year().unsigned_abs() as usize + moment as usize;
    lines[day % lines.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_keeps_the_voice() {
        for moment in Moment::ALL {
            for hour in 0..24 {
                for line in moment.lines(hour) {
                    assert!(line.ends_with('.'), "a sentence: {line}");
                    assert!(line.chars().count() <= 60, "brief: {line}");
                    assert!(!line.contains(['!', '…', '·', '—']), "calm: {line}");
                }
            }
        }
    }

    #[test]
    fn evening_starts_at_five() {
        assert!(Moment::NewThread.lines(16).contains(&"Good afternoon."));
        assert!(Moment::NewThread.lines(17).contains(&"Good evening."));
    }

    #[test]
    fn a_line_lasts_all_day() {
        let noon = 1_765_800_000_000;
        let start = crate::formatting::start_of_day(noon);
        let hours = |hours: u64| start + hours * 60 * 60 * 1000;
        let at = |hour| say(Moment::AllQuiet, hours(hour));
        assert_eq!(at(1), at(20));
        assert_ne!(at(1), at(25), "and the next day has another");
        assert!(say(Moment::NewThread, hours(8)) != say(Moment::NewThread, hours(20)));
    }
}
