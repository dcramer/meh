use std::sync::{PoisonError, RwLock};

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

static TOLD: RwLock<Option<TimeZone>> = RwLock::new(None);

pub fn use_zone(zone: TimeZone) {
    *TOLD.write().unwrap_or_else(PoisonError::into_inner) = Some(zone);
}

fn zone() -> TimeZone {
    let told = TOLD.read().unwrap_or_else(PoisonError::into_inner);
    told.clone().unwrap_or_else(TimeZone::system)
}

pub fn read_time(written: &str) -> Option<u64> {
    let at: Timestamp = written.parse().ok()?;
    u64::try_from(at.as_millisecond()).ok()
}

pub fn local(ms: u64) -> ZonedDateTime {
    let ms = i64::try_from(ms).unwrap_or(i64::MAX);
    let at = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(zone())
}

pub fn clock(ms: u64) -> String {
    local(ms).strftime("%H:%M").to_string()
}

pub fn when(ms: u64, now: u64) -> String {
    let (at, today) = (local(ms), local(now));
    let days = (at.date() - today.date()).get_days();
    match days {
        0 => clock(ms),
        1 => format!("tomorrow at {}", clock(ms)),
        -1 => format!("yesterday at {}", clock(ms)),
        -6..=6 => format!("{} at {}", at.strftime("%A"), clock(ms)),
        _ => at.strftime("%-d %B").to_string(),
    }
}

pub fn all(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

pub fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{}k", (n + 500) / 1_000),
        999_500..999_995_000 => format!("{:.2}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60_000;

    #[test]
    fn a_day_this_week_has_its_name_before_and_after() {
        let noon = local(1_797_307_202_000)
            .with()
            .hour(12)
            .minute(0)
            .build()
            .unwrap();
        let now = noon.timestamp().as_millisecond() as u64;
        for days in 2..=6 {
            for at in [now - days * DAY, now + days * DAY] {
                let expected = format!("{} at {}", local(at).strftime("%A"), clock(at));
                assert_eq!(when(at, now), expected);
            }
        }
        assert_eq!(when(now, now), "12:00");
        assert!(when(now - DAY, now).starts_with("yesterday at "));
        assert!(when(now + DAY, now).starts_with("tomorrow at "));
        for at in [now - 7 * DAY, now + 7 * DAY] {
            assert_eq!(when(at, now), local(at).strftime("%-d %B").to_string());
        }
    }

    #[test]
    fn tokens_are_short() {
        let said = [
            (999, "999"),
            (1_000, "1k"),
            (412_499, "412k"),
            (999_499, "999k"),
            (999_500, "1.00M"),
            (1_390_000, "1.39M"),
            (999_994_999, "999.99M"),
            (999_995_000, "1.00B"),
            (4_241_370_000, "4.24B"),
        ];
        for (n, expected) in said {
            assert_eq!(tokens(n), expected);
        }
    }

    #[test]
    fn names_are_listed_the_way_people_say_them() {
        let said = |names: &[&str]| all(&names.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(
            [
                said(&[]),
                said(&["a"]),
                said(&["a", "b"]),
                said(&["a", "b", "c"])
            ],
            ["", "a", "a and b", "a, b and c"]
        );
    }
}
