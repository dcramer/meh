use crate::formatting::local;
use rand::seq::SliceRandom as _;

fn greeting(hour: i8) -> (&'static str, &'static [&'static str]) {
    match hour {
        5..=11 => ("morning", &["Good morning."]),
        12..=16 => ("afternoon", &["Good afternoon."]),
        _ => ("evening", &["Good evening."]),
    }
}

pub struct Illustrations {
    objects: [&'static str; 3],
    at: usize,
}

impl Default for Illustrations {
    fn default() -> Self {
        let mut objects = ["lamp", "typewriter", "spool"];
        objects.shuffle(&mut rand::rng());
        Self { objects, at: 0 }
    }
}

impl Illustrations {
    pub fn drawing(&self, now: u64) -> String {
        let (time, _) = greeting(local(now).hour());
        format!("{}-{time}", self.objects[self.at])
    }

    pub fn advance(&mut self) {
        let last = self.objects[self.at];
        self.at += 1;
        if self.at == self.objects.len() {
            *self = Self::default();
            if self.objects[0] == last {
                self.objects.swap(0, 1);
            }
        }
    }
}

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
            (Self::NewThread, _) => greeting(hour).1,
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
    fn drawings_follow_the_greeting_and_rotate_without_repeating() {
        let mut art = Illustrations::default();
        let start = crate::formatting::start_of_day(1_765_800_000_000);
        let mut previous = String::new();
        for _ in 0..6 {
            let mut seen = std::collections::HashSet::new();
            for _ in 0..3 {
                let object = art.objects[art.at];
                assert!(seen.insert(object));
                assert_ne!(object, previous);
                for hour in [4, 5, 11, 12, 16, 17, 23] {
                    let now = start + hour * 3_600_000;
                    let time = say(Moment::NewThread, now)
                        .trim_start_matches("Good ")
                        .trim_end_matches('.');
                    assert_eq!(art.drawing(now), format!("{object}-{time}"));
                }
                previous = object.to_owned();
                art.advance();
            }
        }
    }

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
