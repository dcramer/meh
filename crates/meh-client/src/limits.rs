use crate::words::{self, Room, ago, clock, when};
use meh_link::api::{Index, UsageReport};
use meh_proto::{
    id::ProfileId,
    profile::{Account, Harness},
    quota::Reading,
};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const LOW: f64 = 25.0;
const TREND: u64 = 10 * MINUTE;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chip {
    pub is_known: bool,
    pub meter: Option<f64>,
    pub words: Option<String>,
    pub old: bool,
}

pub fn chip(room: &Room, now: u64) -> Chip {
    match room {
        Room::Left {
            percent,
            window,
            as_of_ms,
        } if *percent < LOW => Chip {
            is_known: true,
            meter: Some(*percent),
            words: Some(format!("{percent:.0}% of {window} left")),
            old: is_old(*as_of_ms, now),
        },
        Room::Left { .. } => Chip {
            is_known: true,
            ..Chip::default()
        },
        Room::Out { until_ms } => Chip {
            is_known: true,
            meter: Some(0.0),
            words: Some(format!("out until {}", when(*until_ms, now))),
            old: false,
        },
        Room::PerUse | Room::Unknown => Chip::default(),
    }
}

fn is_old(as_of_ms: u64, now: u64) -> bool {
    now.saturating_sub(as_of_ms) >= HOUR
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub name: String,
    pub left: Option<f64>,
    pub words: String,
    pub resets: String,
    pub old: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub windows: Vec<Window>,
    pub pace: Option<String>,
    pub about: String,
}

pub fn limits(index: &Index, id: ProfileId, past: &[&UsageReport], now: u64) -> Limits {
    let Some(profile) = index.state.profiles.get(&id) else {
        return Limits::default();
    };
    let latest = index.quotas.get(&id).map_or(&[][..], |readings| readings);
    let past: Vec<&Reading> = past
        .iter()
        .filter_map(|report| report.readings.get(&id))
        .flatten()
        .collect();
    let about = match &profile.account {
        account if account.pays_per_use() => {
            "Billed for what you use, with no limit of its own.".to_owned()
        }
        Account::Subscription { .. } if profile.harness == Harness::Antigravity => {
            "Antigravity only tells you once you've hit a limit, and when it resets. Google has said that \
             using an account outside its own apps risks a suspension. An API key or Agent \
             Platform doesn't."
                .to_owned()
        }
        Account::ChatGpt { .. } => {
            "OpenAI doesn't say how much is left of a plan your gateway is signed in to.".to_owned()
        }
        _ => match latest.iter().map(|r| r.as_of_ms).max() {
            None => "Its limits show here after its first reply.".to_owned(),
            Some(as_of) => format!("As of {}. {}", ago(as_of, now), elsewhere(profile.harness)),
        },
    };
    Limits {
        windows: latest.iter().map(|reading| window(reading, now)).collect(),
        pace: latest.iter().find_map(|reading| pace(reading, &past, now)),
        about,
    }
}

fn elsewhere(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => {
            "Claude on the web and on other devices uses the same limits, and shows up here after this profile's next reply."
        }
        Harness::Codex => {
            "Codex on the web and on other devices uses the same limits, and shows up here after this profile's next reply."
        }
        Harness::Antigravity => "Antigravity on other devices uses the same limits.",
    }
}

fn window(reading: &Reading, now: u64) -> Window {
    let length = capital(&reading.window);
    let name = if words::is_general(reading) {
        length
    } else {
        format!("{}, {}", capital(&reading.limit), reading.window)
    };
    let left = reading.left_percent(now);
    let old = left.is_some() && is_old(reading.as_of_ms, now);
    let words = match (left, reading.resets_at_ms) {
        (None, Some(at)) => format!("Reset at {}", clock(at)),
        (Some(left), Some(at)) => format!("{left:.0}% left, resets {}", when(at, now)),
        (left, None) => format!("{:.0}% left", left.unwrap_or_default()),
    };
    let resets = match (left, reading.resets_at_ms) {
        (_, None) => String::new(),
        (None, Some(at)) => format!("Reset {}", at_or_on(at, now)),
        (Some(_), Some(at)) => format!("Resets {}", at_or_on(at, now)),
    };
    let read = ago(reading.as_of_ms, now);
    let (words, resets) = match (old, resets.is_empty()) {
        (false, _) => (words, resets),
        (true, true) => (format!("{words}, {read}"), format!("Read {read}")),
        (true, false) => (format!("{words}, {read}"), format!("{resets}. Read {read}")),
    };
    Window {
        name,
        left,
        words,
        resets,
        old,
    }
}

fn at_or_on(at: u64, now: u64) -> String {
    if words::same_day(at, now) {
        format!("at {}", clock(at))
    } else {
        when(at, now)
    }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

fn pace(latest: &Reading, past: &[&Reading], now: u64) -> Option<String> {
    let resets = latest.resets_at_ms.filter(|at| *at > now)?;
    let same = |reading: &&&Reading| {
        let near = reading
            .resets_at_ms
            .is_some_and(|at| at.abs_diff(resets) < 5 * MINUTE);
        reading.limit == latest.limit && reading.window == latest.window && near
    };
    let first = past
        .iter()
        .filter(same)
        .min_by_key(|reading| reading.as_of_ms)?;
    let took = latest.as_of_ms.checked_sub(first.as_of_ms)?;
    let used = latest.used_percent - first.used_percent;
    let left = latest.left_percent(now)?;
    if took < TREND || used <= 0.0 || left < 1.0 {
        return None;
    }
    let lasts = left / used * took as f64;
    let out = latest.as_of_ms + lasts as u64;
    let early = resets
        .checked_sub(out)
        .filter(|early| *early >= 5 * MINUTE)?;
    let window = if words::is_general(latest) {
        latest.window.clone()
    } else {
        format!("{} {}", capital(&latest.limit), latest.window)
    };
    Some(format!(
        "At this pace the {window} runs out around {}, {} before it resets.",
        when(out.max(now), now),
        words::span(early)
    ))
}

pub fn meters(readings: &[Reading], now: u64) -> Vec<(String, f64, bool)> {
    let mut general: Vec<_> = readings
        .iter()
        .filter(|reading| words::is_general(reading))
        .filter_map(|reading| {
            let left = reading.left_percent(now)?;
            Some((reading.window.clone(), left, is_old(reading.as_of_ms, now)))
        })
        .collect();
    if general.len() > 2 {
        general.drain(1..general.len() - 1);
    }
    general
}

pub fn spent(past: &[&UsageReport], id: ProfileId, now: u64) -> Option<String> {
    let month = words::local(now).strftime("%Y-%m").to_string();
    let micros: u64 = past
        .iter()
        .flat_map(|report| &report.turns)
        .filter(|turn| turn.profile == id)
        .filter(|turn| words::local(turn.at_ms).strftime("%Y-%m").to_string() == month)
        .filter_map(|turn| turn.usage.cost_micros)
        .sum();
    (micros > 0).then(|| format!("{} this month", words::dollars(micros)))
}

pub fn notice(name: &str, room: &Room, others: bool, now: u64) -> Option<String> {
    let Room::Out { until_ms } = room else {
        return None;
    };
    let until = when(*until_ms, now);
    Some(if others {
        format!(
            "{name} is out of usage until {until}. Send it anyway and it'll wait, or pick another profile."
        )
    } else {
        format!("{name} is out of usage until {until}. Send it anyway and it'll wait.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::shared::Profile;

    const NOW: u64 = 1_797_300_000_000;

    fn reading(limit: &str, window: &str, used: f64, as_of: u64, resets: u64) -> Reading {
        Reading {
            limit: limit.into(),
            window: window.into(),
            used_percent: used,
            resets_at_ms: Some(resets),
            as_of_ms: as_of,
        }
    }

    fn left(percent: f64, as_of_ms: u64) -> Room {
        Room::Left {
            percent,
            window: "5-hour".into(),
            as_of_ms,
        }
    }

    #[test]
    fn the_chip_only_shows_whats_left_when_thats_little() {
        assert_eq!(
            chip(&left(71.0, NOW), NOW),
            Chip {
                is_known: true,
                ..Chip::default()
            }
        );
        let low = chip(&left(9.2, NOW), NOW);
        assert_eq!(low.meter, Some(9.2));
        assert_eq!(low.words.unwrap(), "9% of 5-hour left");
        assert!(chip(&left(9.2, NOW - 2 * HOUR), NOW).old);
        let out = Room::Out {
            until_ms: NOW + HOUR,
        };
        let shown = chip(&out, NOW);
        assert_eq!(shown.meter, Some(0.0));
        assert_eq!(
            shown.words.unwrap(),
            format!("out until {}", when(NOW + HOUR, NOW))
        );
        assert_eq!(chip(&Room::PerUse, NOW), Chip::default());
        assert_eq!(chip(&Room::Unknown, NOW), Chip::default(), "never a guess");
    }

    #[test]
    fn says_when_a_window_will_run_out_only_if_thats_before_it_resets() {
        let resets = NOW + 2 * HOUR;
        let first = reading("claude", "5-hour", 20.0, NOW - 2 * HOUR, resets);
        let before = reading("claude", "5-hour", 95.0, NOW - 4 * HOUR, NOW - 3 * HOUR);
        let now = |used| reading("claude", "5-hour", used, NOW, resets);
        assert_eq!(
            pace(&now(80.0), &[&before, &first], NOW).unwrap(),
            format!(
                "At this pace the 5-hour runs out around {}, 80 minutes before it resets.",
                clock(NOW + 40 * MINUTE)
            )
        );
        assert_eq!(pace(&now(40.0), &[&first], NOW), None, "on track");
        assert_eq!(pace(&now(20.0), &[&first], NOW), None, "unused");
        assert_eq!(pace(&now(80.0), &[], NOW), None, "nothing to go by");
        assert_eq!(
            pace(&now(80.0), &[&before], NOW),
            None,
            "that was another window"
        );
        let just = reading("claude", "5-hour", 78.0, NOW - MINUTE, resets);
        assert_eq!(
            pace(&now(80.0), &[&just], NOW),
            None,
            "one turn isn't a pace"
        );
    }

    #[test]
    fn a_window_says_what_it_knows_and_how_old_that_is() {
        let words = |r: &Reading| {
            let shown = window(r, NOW);
            format!("{}: {}", shown.name, shown.words)
        };
        let soon = NOW + HOUR;
        assert_eq!(
            words(&reading("claude", "5-hour", 91.0, NOW, soon)),
            format!("5-hour: 9% left, resets {}", when(soon, NOW))
        );
        assert_eq!(
            words(&reading("opus", "week", 80.0, NOW - 2 * HOUR, soon)),
            format!(
                "Opus, week: 20% left, resets {}, 2 hours ago",
                when(soon, NOW)
            )
        );
        assert_eq!(
            words(&reading("claude", "week", 80.0, NOW - 2 * HOUR, NOW - HOUR)),
            format!("Week: Reset at {}", clock(NOW - HOUR))
        );
    }

    #[test]
    fn a_picker_has_the_short_window_and_the_long_one() {
        let all = [
            reading("claude", "5-hour", 8.0, NOW, NOW + 1),
            reading("claude", "1-day", 30.0, NOW, NOW + 1),
            reading("opus", "week", 80.0, NOW, NOW + 1),
            reading("claude", "week", 20.0, NOW, NOW + 1),
        ];
        assert_eq!(
            meters(&all, NOW),
            [("5-hour".into(), 92.0, false), ("week".into(), 80.0, false)]
        );
    }

    #[test]
    fn an_account_says_where_its_numbers_come_from() {
        let mut bench = Bench::new();
        let id = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let profile = Profile {
            name: "Work".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        bench.index.state.profiles.insert(id, profile);
        assert_eq!(
            limits(&bench.index, id, &[], NOW).about,
            "Its limits show here after its first reply."
        );
        let latest = reading("claude", "5-hour", 9.0, NOW - 2 * MINUTE, NOW + HOUR);
        bench.index.quotas.insert(id, vec![latest]);
        let shown = limits(&bench.index, id, &[], NOW);
        assert!(shown.about.starts_with("As of 2 minutes ago. Claude"));
        assert_eq!((shown.windows.len(), shown.pace), (1, None));
    }

    #[test]
    fn running_out_offers_the_others_and_never_switches() {
        let out = Room::Out {
            until_ms: NOW + HOUR,
        };
        let until = when(NOW + HOUR, NOW);
        assert_eq!(
            notice("Work", &out, true, NOW).unwrap(),
            format!(
                "Work is out of usage until {until}. Send it anyway and it'll wait, or pick another profile."
            )
        );
        assert_eq!(
            notice("Work", &out, false, NOW).unwrap(),
            format!("Work is out of usage until {until}. Send it anyway and it'll wait.")
        );
        assert_eq!(notice("Work", &left(3.0, NOW), true, NOW), None);
    }
}
