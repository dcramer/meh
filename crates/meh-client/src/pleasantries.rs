//! The words meh doesn't strictly need: a greeting, or what it says when there's nothing
//! to do. They all live here, so they stay in one voice.
//!
//! The voice is dry and brief. A line says something true, never cheers, never asks for
//! attention, and never takes the place of what you need to know. The first line of each
//! is the plain one. Which one you get changes with the day, not while you're looking.

use crate::words::local;

/// When there's something small to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// Before you've written anything. Goes in front of what to do there.
    NewThread,
    /// You looked for a thread that needs you, and none does.
    AllQuiet,
    /// You looked for something by name.
    NothingFound,
}

impl Moment {
    pub const ALL: [Self; 3] = [Self::NewThread, Self::AllQuiet, Self::NothingFound];

    /// Everything it can say at this hour.
    pub fn lines(self, hour: i8) -> &'static [&'static str] {
        match (self, hour) {
            (Self::NewThread, 5..=11) => &["Good morning.", "Morning."],
            (Self::NewThread, 12..=17) => &["Good afternoon.", "Afternoon."],
            (Self::NewThread, 18..=22) => &["Good evening.", "Evening."],
            (Self::NewThread, _) => &["It's late.", "It's late. This can run while you sleep."],
            (Self::AllQuiet, _) => &[
                "Nothing needs you.",
                "All quiet. Nothing needs you.",
                "Nothing needs you. Enjoy it.",
                "Nothing needs you. Meh.",
            ],
            (Self::NothingFound, _) => &[
                "Nothing by that name.",
                "Nothing by that name. Fewer letters might find it.",
            ],
        }
    }
}

/// The same all day, so it doesn't change while you look at it.
pub fn say(moment: Moment, now: u64) -> &'static str {
    let now = local(now);
    let lines = moment.lines(now.hour());
    // The day of the year alone would always give the same one to moments with as many lines.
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
    fn a_line_lasts_all_day() {
        let noon = 1_765_800_000_000;
        let start = crate::words::start_of_day(noon);
        let hours = |hours: u64| start + hours * 60 * 60 * 1000;
        let at = |hour| say(Moment::AllQuiet, hours(hour));
        assert_eq!(at(1), at(20));
        assert_ne!(at(1), at(25), "and the next day has another");
        assert!(say(Moment::NewThread, hours(8)) != say(Moment::NewThread, hours(20)));
    }
}
