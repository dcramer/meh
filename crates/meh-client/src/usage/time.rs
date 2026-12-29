use crate::formatting;
use meh_link::api::usage::{SpentOn, Stretch};

const MINUTE: u64 = 60_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Time {
    pub says: String,
    pub waited: Option<Waited>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Waited {
    pub rows: Vec<(&'static str, String)>,
    pub ends: [String; 2],
    parts: Vec<Part>,
    is_going: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    spent: SpentOn,
    from_ms: u64,
    to_ms: u64,
}

impl Part {
    fn ms_between(&self, from_ms: u64, to_ms: u64) -> u64 {
        self.to_ms
            .min(to_ms)
            .saturating_sub(self.from_ms.max(from_ms))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub spent: SpentOn,
    pub share: f32,
    pub needs_you: bool,
    pub says: String,
}

pub fn of_time(all: &[Stretch], now: u64) -> Option<Time> {
    let parts = all.iter().map(|it| Part {
        spent: it.spent,
        from_ms: it.from_ms,
        to_ms: it.to_ms.unwrap_or(now).max(it.from_ms),
    });
    let parts: Vec<_> = parts.collect();
    let (from_ms, to_ms) = (parts.first()?.from_ms, parts.last()?.to_ms);
    let on = |spent| {
        let its = parts.iter().filter(|part| part.spent == spent);
        its.map(|part| part.to_ms - part.from_ms).sum::<u64>()
    };
    let worked = on(SpentOn::Work);
    if worked == 0 {
        return None;
    }
    let waits = [
        (heading(SpentOn::You), on(SpentOn::You)),
        (heading(SpentOn::Waiting), on(SpentOn::Waiting)),
    ];
    let waits = waits.into_iter().filter(|(_, ms)| *ms >= MINUTE);
    let waits: Vec<_> = waits
        .map(|(name, ms)| (name, formatting::spent(ms)))
        .collect();
    if waits.is_empty() {
        return Some(Time {
            says: format!("Worked {}", formatting::spent(worked)),
            waited: None,
        });
    }
    let is_going = all.last()?.to_ms.is_none();
    let end = if is_going {
        "Now".to_owned()
    } else {
        formatting::when(to_ms, now)
    };
    let first = (heading(SpentOn::Work), formatting::spent(worked));
    Some(Time {
        says: format!(
            "Worked {} of {}",
            formatting::spent(worked),
            formatting::spent(to_ms.saturating_sub(from_ms))
        ),
        waited: Some(Waited {
            rows: std::iter::once(first).chain(waits).collect(),
            ends: [formatting::when(from_ms, now), end],
            parts,
            is_going,
        }),
    })
}

fn heading(spent: SpentOn) -> &'static str {
    match spent {
        SpentOn::Work => "Worked",
        SpentOn::You => "Waited for you",
        SpentOn::Waiting => "Waited for something else",
    }
}

impl Waited {
    pub fn slices(&self, most: u64) -> Vec<Slice> {
        let (Some(first), Some(last)) = (self.parts.first(), self.parts.last()) else {
            return vec![];
        };
        let (from_ms, whole) = (first.from_ms, last.to_ms - first.from_ms);
        let edge =
            |at: u64| from_ms + (u128::from(whole) * u128::from(at) / u128::from(most)) as u64;
        let mut runs: Vec<(SpentOn, u64, u64)> = vec![];
        let mut parts = &self.parts[..];
        for at in 0..most {
            let (from, to) = (edge(at), edge(at + 1));
            while parts.first().is_some_and(|part| part.to_ms <= from) {
                parts = &parts[1..];
            }
            let within = parts.iter().take_while(|part| part.from_ms < to);
            let Some(spent) = within.map(|part| part.spent).min() else {
                continue;
            };
            match runs.last_mut() {
                Some((last, _, end)) if *last == spent => *end = at + 1,
                _ => runs.push((spent, at, at + 1)),
            }
        }
        let is_last = runs.len().saturating_sub(1);
        let slices = runs.into_iter().enumerate().map(|(at, (spent, from, to))| {
            let its = self.parts.iter().filter(|part| part.spent == spent);
            let ms = its.map(|part| part.ms_between(edge(from), edge(to))).sum();
            Slice {
                spent,
                share: (to - from) as f32 / most as f32,
                needs_you: self.is_going && at == is_last && last.spent == SpentOn::You,
                says: format!("{}: {}", heading(spent), formatting::spent(ms)),
            }
        });
        slices.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * MINUTE;
    const START: u64 = 1_797_300_000_000;

    fn stretches(all: &[(SpentOn, u64)], is_going: bool) -> Vec<Stretch> {
        let mut from_ms = START;
        let mut found: Vec<_> = all
            .iter()
            .map(|(spent, minutes)| {
                let to_ms = from_ms + minutes * MINUTE;
                let stretch = Stretch {
                    spent: *spent,
                    from_ms,
                    to_ms: Some(to_ms),
                };
                from_ms = to_ms;
                stretch
            })
            .collect();
        if let Some(last) = found.last_mut().filter(|_| is_going) {
            last.to_ms = None;
        }
        found
    }

    use SpentOn::{Waiting, Work, You};

    #[test]
    fn it_says_how_long_it_worked_and_how_long_that_took() {
        let all = [(Work, 18), (You, 255), (Work, 54), (Waiting, 13)];
        let time = of_time(&stretches(&all, false), START + DAY).unwrap();
        assert_eq!(time.says, "Worked 1h 12m of 5h 40m");
        let rows = time.waited.unwrap().rows;
        let rows: Vec<_> = rows.iter().map(|(name, ms)| (*name, &ms[..])).collect();
        let expected = [
            ("Worked", "1h 12m"),
            ("Waited for you", "4h 15m"),
            ("Waited for something else", "13m"),
        ];
        assert_eq!(rows, expected);
    }

    #[test]
    fn one_that_never_waited_says_it_once_and_one_that_never_worked_nothing() {
        let all = stretches(&[(Work, 8)], false);
        let time = of_time(&all, START + DAY).unwrap();
        assert_eq!((time.says.as_str(), time.waited), ("Worked 8m", None));
        let starts = stretches(&[(Waiting, 3)], true);
        assert_eq!(of_time(&starts, START + 9 * MINUTE), None);
        assert_eq!(of_time(&[], START), None);
    }

    #[test]
    fn what_goes_on_grows_until_now() {
        let all = stretches(&[(Work, 10), (You, 0)], true);
        let time = of_time(&all, START + 30 * MINUTE).unwrap();
        assert_eq!(time.says, "Worked 10m of 30m");
        let waited = time.waited.unwrap();
        assert_eq!(waited.ends[1], "Now");
        let slices = waited.slices(30);
        let needs: Vec<_> = slices.iter().map(|it| it.needs_you).collect();
        assert_eq!(needs, [false, true]);
        assert_eq!(slices[1].says, "Waited for you: 20m");
    }

    #[test]
    fn a_little_work_in_a_long_time_still_shows() {
        let all = [(Work, 5), (You, 4000), (Work, 1), (Waiting, 4000)];
        let time = of_time(&stretches(&all, false), START + 9 * DAY).unwrap();
        let slices = time.waited.unwrap().slices(60);
        let kinds: Vec<_> = slices.iter().map(|it| it.spent).collect();
        assert_eq!(kinds, [Work, You, Work, Waiting]);
        assert_eq!(slices[2].says, "Worked: 1m");
        assert!(slices.iter().all(|it| !it.needs_you));
        let whole: f32 = slices.iter().map(|it| it.share).sum();
        assert!((whole - 1.).abs() < 0.001);
    }
}
