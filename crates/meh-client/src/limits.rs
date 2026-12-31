use crate::{
    formatting::{self, ago, capital, clock, when},
    harness,
};
use meh_link::api::{
    Index,
    profiles::{Meter, ProfileState, Room},
};
use meh_proto::{id::ProfileId, quota::Reading};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
pub const LOW: f64 = 25.0;
const TREND: u64 = 10 * MINUTE;

fn is_old(as_of_ms: u64, now: u64) -> bool {
    now.saturating_sub(as_of_ms) >= HOUR
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub name: String,
    pub left: Option<f64>,
    pub resets: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limits {
    pub windows: Vec<Window>,
    pub pace: Option<String>,
    pub about: String,
}

pub fn limits(index: &Index, id: ProfileId, past: &[Reading], now: u64) -> Limits {
    let Some(profile) = index.state.profiles.get(&id) else {
        return Limits::default();
    };
    let its = index.profile(id, now);
    let latest = &its.meters;
    let about = if index.state.pays_per_use(profile) {
        "Billed for what you use, with no limit of its own.".to_owned()
    } else if let Some(elsewhere) = harness::limits_seen_elsewhere(&profile.account) {
        elsewhere.about.to_owned()
    } else {
        let elsewhere = match profile.account.provider() {
            Some(_) => String::new(),
            None => harness::shown(&index.state, profile.harness).limits_elsewhere,
        };
        match latest.iter().map(|its| its.reading.as_of_ms).max() {
            None if profile.account.provider().is_some() => {
                "Its limits aren't known yet.".to_owned()
            }
            None => "Its limits show here after its first reply.".to_owned(),
            Some(as_of) => format!("As of {}. {elsewhere}", ago(as_of, now))
                .trim_end()
                .to_owned(),
        }
    };
    Limits {
        windows: latest.iter().map(|its| window(its, now)).collect(),
        pace: latest.iter().find_map(|its| pace(its, past, now)),
        about,
    }
}

fn window(its: &Meter, now: u64) -> Window {
    let reading = &its.reading;
    let length = capital(&reading.window);
    let name = if reading.is_general() {
        length
    } else {
        format!("{}, {}", capital(reading.limit_name()), reading.window)
    };
    let left = its.left_percent;
    let old = left.is_some() && is_old(reading.as_of_ms, now);
    let resets = match (left, reading.resets_at_ms) {
        (_, None) => String::new(),
        (None, Some(at)) => format!("Reset {}", at_or_on(at, now)),
        (Some(_), Some(at)) => format!("Resets {}", at_or_on(at, now)),
    };
    let read = ago(reading.as_of_ms, now);
    let resets = match (old, resets.is_empty()) {
        (false, _) => resets,
        (true, true) => format!("Read {read}"),
        (true, false) => format!("{resets}. Read {read}"),
    };
    Window { name, left, resets }
}

fn at_or_on(at: u64, now: u64) -> String {
    if formatting::same_day(at, now) {
        format!("at {}", clock(at))
    } else {
        when(at, now)
    }
}

fn pace(its: &Meter, past: &[Reading], now: u64) -> Option<String> {
    let latest = &its.reading;
    let resets = latest.resets_at_ms.filter(|at| *at > now)?;
    let same = |reading: &&Reading| {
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
    let left = its.left_percent?;
    if took < TREND || used <= 0.0 || left < 1.0 {
        return None;
    }
    let lasts = left / used * took as f64;
    let out = latest.as_of_ms + lasts as u64;
    let early = resets
        .checked_sub(out)
        .filter(|early| *early >= 5 * MINUTE)?;
    let window = if latest.is_general() {
        latest.window.clone()
    } else {
        format!("{} {}", capital(latest.limit_name()), latest.window)
    };
    Some(format!(
        "At this pace the {window} runs out around {}, {} before it resets.",
        when(out.max(now), now),
        formatting::span(early)
    ))
}

pub fn meters(its: &ProfileState, now: u64) -> Vec<(String, f64, bool)> {
    let general = its.meters.iter().filter(|its| its.is_for_any_model);
    let general = general.filter_map(|its| {
        let is_old = is_old(its.reading.as_of_ms, now);
        Some((its.reading.window.clone(), its.left_percent?, is_old))
    });
    let mut general: Vec<_> = general.collect();
    if general.len() > 2 {
        general.drain(1..general.len() - 1);
    }
    general
}

pub fn in_short(room: &Room, now: u64) -> String {
    match room {
        Room::Left { percent, .. } => format!("{percent:.0}%"),
        Room::Out { .. } => formatting::room(room, now),
        Room::PerUse | Room::Unknown => String::new(),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub words: String,
    pub age: Option<String>,
    pub is_low: bool,
    pub percent: Option<f64>,
    remaining: Option<String>,
}

impl Summary {
    pub fn plain(words: String) -> Self {
        Self {
            words,
            ..Self::default()
        }
    }

    pub fn in_full(&self) -> String {
        match &self.age {
            Some(age) => format!("{}, {age}", self.words),
            None => self.words.clone(),
        }
    }

    pub fn remaining(&self) -> &str {
        self.remaining
            .as_deref()
            .unwrap_or(match self.words.as_str() {
                "" => "—",
                words => words.strip_suffix(" left").unwrap_or(words),
            })
    }
}

fn back_at(until: u64, now: u64) -> String {
    let at = formatting::local(until);
    match (at.date() - formatting::local(now).date()).get_days() {
        0 => format!("Back {}", clock(until)),
        1..=6 => format!("Back {} {}", at.strftime("%a"), clock(until)),
        _ => format!("Back {}", at.strftime("%-d %b")),
    }
}

fn remaining_share(percent: f64, window: &str) -> String {
    let duration = window.split_once('-').and_then(|(number, unit)| {
        let count = number.parse().ok()?;
        matches!(unit, "minute" | "hour" | "day").then(|| formatting::count(count, unit))
    });
    format!("{percent:.0}% of {}", duration.as_deref().unwrap_or(window))
}

pub fn summary(its: &ProfileState, credit: Option<String>, now: u64) -> Summary {
    match its.known_room(now) {
        Some(Room::Left {
            percent,
            window,
            as_of_ms,
            ..
        }) => Summary {
            words: formatting::share_left(percent, &window),
            age: is_old(as_of_ms, now).then(|| ago(as_of_ms, now)),
            is_low: percent < LOW,
            percent: Some(percent),
            remaining: Some(remaining_share(percent, &window)),
        },
        Some(room @ Room::Out { until_ms }) => Summary {
            is_low: true,
            percent: Some(0.),
            remaining: Some(back_at(until_ms, now)),
            ..Summary::plain(formatting::room(&room, now))
        },
        Some(room) => Summary::plain(formatting::room(&room, now)),
        None => Summary::plain(
            credit
                .or_else(|| last_reset(its, now))
                .unwrap_or_else(|| formatting::room(&its.room, now)),
        ),
    }
}

fn last_reset(its: &ProfileState, now: u64) -> Option<String> {
    let reset = its.meters.iter().filter(|its| its.is_for_any_model);
    let reset = reset.filter(|its| its.left_percent.is_none());
    let last = reset.max_by_key(|its| its.reading.resets_at_ms)?;
    Some(window(last, now).resets).filter(|words| !words.is_empty())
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

pub fn thread_notice(name: &str, room: &Room, now: u64) -> Option<String> {
    match room {
        _ if room.has_reset(now) => None,
        Room::Left { percent, .. } if *percent < LOW => Some(formatting::room(room, now)),
        _ => notice(name, room, false, now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::shared::Profile;
    use meh_proto::profile::Account;
    use meh_proto::profile::Harness;

    const NOW: u64 = 1_797_300_000_000;

    fn meter(reading: &Reading) -> Meter {
        Meter {
            reading: reading.clone(),
            left_percent: reading.left_percent(NOW),
            is_for_any_model: reading.is_general(),
        }
    }

    fn reading(limit: &str, window: &str, used: f64, as_of: u64, resets: u64) -> Reading {
        Reading {
            name: None,
            limit: limit.into(),
            window: window.into(),
            used_percent: used,
            resets_at_ms: Some(resets),
            as_of_ms: as_of,
        }
    }

    #[test]
    fn remaining_shows_the_meter_only_for_a_known_limit() {
        let remaining = |room| {
            let its = ProfileState {
                room,
                ..ProfileState::default()
            };
            summary(&its, Some("$4.00 left".into()), NOW)
        };
        let left = remaining(Room::Left {
            percent: 9.4,
            window: "5-hour".into(),
            as_of_ms: NOW - HOUR,
            resets_at_ms: None,
        });
        assert_eq!(left.remaining(), "9% of 5 hours");
        assert_eq!(left.percent, Some(9.4));
        assert_eq!(left.in_full(), "9% of 5-hour left, 1 hour ago");
        assert_eq!(remaining_share(95., "week"), "95% of week");
        assert_eq!(remaining_share(15., "1-day"), "15% of 1 day");

        let until = NOW + 36 * HOUR;
        let out = remaining(Room::Out { until_ms: until });
        let day = formatting::local(until).strftime("%a").to_string();
        assert_eq!(out.remaining(), format!("Back {day} {}", clock(until)));
        assert_eq!(out.percent, Some(0.));
        assert_eq!(out.in_full(), format!("Out until {}", when(until, NOW)));
        let credit = remaining(Room::PerUse);
        assert_eq!(credit.remaining(), "$4.00");
        assert_eq!(credit.percent, None);
        assert_eq!(Summary::default().remaining(), "—");
    }

    #[test]
    fn a_summary_always_says_a_limit_thats_known() {
        let resets = NOW + 2 * HOUR;
        let state = |room, readings: &[Reading]| ProfileState {
            room,
            meters: readings.iter().map(meter).collect(),
            ..ProfileState::default()
        };
        let says = |its: &ProfileState, credit: Option<&str>| {
            let summary = summary(its, credit.map(str::to_owned), NOW);
            (summary.in_full(), summary.is_low)
        };
        let left = |percent| Room::Left {
            percent,
            window: "week".into(),
            as_of_ms: NOW,
            resets_at_ms: Some(resets),
        };
        let credit = Some("$4.00 left");
        assert_eq!(
            says(&state(left(41.0), &[]), credit),
            ("41% of week left".into(), false)
        );
        assert_eq!(
            says(&state(left(22.0), &[]), None),
            ("22% of week left".into(), true)
        );
        let out = Room::Out { until_ms: resets };
        assert!(says(&state(out.clone(), &[]), None).1);
        let spent = [reading("all", "week", 99.9, NOW, resets)];
        assert_eq!(
            says(&state(Room::PerUse, &spent), None),
            says(&state(out, &[]), None)
        );
        let old = summary(&state(left(41.0), &[]), None, NOW + HOUR);
        assert_eq!(old.words, "41% of week left");
        assert_eq!(old.in_full(), "41% of week left, 1 hour ago");
        let live = [
            reading("all", "5-hour", 10.0, NOW, resets),
            reading("all", "month", 80.0, NOW, resets),
        ];
        assert_eq!(
            says(&state(Room::PerUse, &live), credit),
            ("20% of month left".into(), true),
            "also when it's billed per use"
        );
        assert_eq!(
            says(&state(Room::PerUse, &[]), credit),
            ("$4.00 left".into(), false)
        );
        assert_eq!(
            says(&state(Room::PerUse, &[]), None),
            ("Billed per use".into(), false)
        );
        let past = [
            reading("all", "week", 10.0, NOW - 9 * HOUR, NOW - HOUR),
            reading("all", "5-hour", 80.0, NOW - 9 * HOUR, NOW - 5 * HOUR),
        ];
        let of_one_model = reading("fable", "week", 99.9, NOW, resets);
        let all = [past[0].clone(), past[1].clone(), of_one_model];
        let (words, is_low) = says(&state(Room::Unknown, &all), None);
        assert_eq!(words, window(&meter(&past[0]), NOW).resets);
        assert!(words.starts_with("Reset ") && !is_low, "{words}");
        assert_eq!(
            says(&state(Room::Unknown, &[]), None),
            (String::new(), false)
        );
    }

    #[test]
    fn says_when_a_window_will_run_out_only_if_thats_before_it_resets() {
        let resets = NOW + 2 * HOUR;
        let first = reading("claude", "5-hour", 20.0, NOW - 2 * HOUR, resets);
        let before = reading("claude", "5-hour", 95.0, NOW - 4 * HOUR, NOW - 3 * HOUR);
        let now = |used| reading("claude", "5-hour", used, NOW, resets);
        assert_eq!(
            pace(&meter(&now(80.0)), &[before.clone(), first.clone()], NOW).unwrap(),
            format!(
                "At this pace the 5-hour runs out around {}, 80 minutes before it resets.",
                clock(NOW + 40 * MINUTE)
            )
        );
        assert_eq!(
            pace(&meter(&now(40.0)), std::slice::from_ref(&first), NOW),
            None,
            "on track"
        );
        assert_eq!(
            pace(&meter(&now(20.0)), std::slice::from_ref(&first), NOW),
            None,
            "unused"
        );
        assert_eq!(pace(&meter(&now(80.0)), &[], NOW), None, "nothing to go by");
        assert_eq!(
            pace(&meter(&now(80.0)), std::slice::from_ref(&before), NOW),
            None,
            "that was another window"
        );
        let just = reading("claude", "5-hour", 78.0, NOW - MINUTE, resets);
        assert_eq!(
            pace(&meter(&now(80.0)), std::slice::from_ref(&just), NOW),
            None,
            "one turn isn't a pace"
        );
    }

    #[test]
    fn a_window_says_what_it_knows_and_how_old_that_is() {
        let words = |r: &Reading| {
            let shown = window(&meter(r), NOW);
            let left = shown.left.map(|left| format!("{left:.0}% left"));
            [Some(shown.name), left, Some(shown.resets)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ")
        };
        let soon = NOW + HOUR;
        assert_eq!(
            words(&reading("claude", "5-hour", 91.0, NOW, soon)),
            format!("5-hour, 9% left, Resets {}", at_or_on(soon, NOW))
        );
        assert_eq!(
            words(&reading("opus", "week", 80.0, NOW - 2 * HOUR, soon)),
            format!(
                "Opus, week, 20% left, Resets {}. Read 2 hours ago",
                at_or_on(soon, NOW)
            )
        );
        assert_eq!(
            words(&reading("claude", "week", 80.0, NOW - 2 * HOUR, NOW - HOUR)),
            format!("Week, Reset {}", at_or_on(NOW - HOUR, NOW))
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
        let mut bench = Bench::new();
        let id = ProfileId::made_at(1);
        let profile = Profile {
            name: "Work".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
                organization: None,
            },
            group: None,
        };
        bench.index.state.profiles.insert(id, profile);
        bench.index.quotas.insert(id, all.into());
        assert_eq!(
            meters(&bench.index.profile(id, NOW), NOW),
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
            organization: None,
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
        let little = Room::Left {
            percent: 3.0,
            window: "5-hour".into(),
            as_of_ms: NOW,
            resets_at_ms: None,
        };
        assert_eq!(notice("Work", &little, true, NOW), None);
    }

    #[test]
    fn a_thread_warns_when_its_limit_is_low_until_it_resets() {
        let left = |percent, resets_at_ms| Room::Left {
            percent,
            window: "5-hour".into(),
            as_of_ms: NOW,
            resets_at_ms: Some(resets_at_ms),
        };
        let said = |room| thread_notice("Work", &room, NOW);
        assert_eq!(said(left(LOW, NOW + HOUR)), None);
        assert_eq!(said(left(9.0, NOW + HOUR)).unwrap(), "9% of 5-hour left");
        assert_eq!(said(left(9.0, NOW)), None);
        let until_ms = NOW + HOUR;
        let out = Room::Out { until_ms };
        assert_eq!(said(out.clone()), notice("Work", &out, false, NOW));
        assert_eq!(said(Room::Out { until_ms: NOW }), None);
    }
}
