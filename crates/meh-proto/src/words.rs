use std::sync::{
    PoisonError, RwLock,
    atomic::{AtomicBool, Ordering},
};

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;

static TOLD: RwLock<Option<TimeZone>> = RwLock::new(None);
static CLOCK_24: AtomicBool = AtomicBool::new(true);

pub fn use_zone(zone: TimeZone) {
    *TOLD.write().unwrap_or_else(PoisonError::into_inner) = Some(zone);
}

pub fn use_24_hour(on: bool) {
    CLOCK_24.store(on, Ordering::Relaxed);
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
    format_clock(&local(ms), CLOCK_24.load(Ordering::Relaxed))
}

fn format_clock(at: &ZonedDateTime, is_24_hour: bool) -> String {
    if is_24_hour {
        at.strftime("%H:%M").to_string()
    } else {
        let hour = at.hour();
        let (hour12, period) = match hour {
            0 => (12, "AM"),
            1..=11 => (hour, "AM"),
            12 => (12, "PM"),
            _ => (hour - 12, "PM"),
        };
        format!("{hour12}:{:02} {period}", at.minute())
    }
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

pub fn without_ansi_codes(text: &str) -> String {
    let mut parts = text.split("\x1b[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|c: char| c.is_ascii_alphabetic());
        plain.push_str(end.map_or("", |end| &part[end + 1..]));
    }
    plain.trim_end().to_owned()
}

pub fn all(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

pub fn some(names: &[String], most: usize) -> String {
    if names.len() <= most {
        return all(names);
    }
    let (named, rest) = names.split_at(most.saturating_sub(1));
    format!("{} and {} more", named.join(", "), rest.len())
}

pub fn ago(ms: u64, now: u64) -> String {
    let past = now.saturating_sub(ms);
    if past < MINUTE {
        return "just now".into();
    }
    if past < HOUR {
        return format!("{} ago", count(past / MINUTE, "minute"));
    }
    if past < 12 * HOUR {
        return format!("{} ago", count(past / HOUR, "hour"));
    }
    match (local(now).date() - local(ms).date()).get_days() {
        0 => format!("{} ago", count(past / HOUR, "hour")),
        1 => "yesterday".into(),
        days @ 2..=6 => format!("{days} days ago"),
        7..=13 => "last week".into(),
        _ => local(ms).strftime("%-d %B").to_string(),
    }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

pub fn count(n: u64, thing: &str) -> String {
    let ending = match thing {
        _ if n == 1 => "",
        _ if thing.ends_with('s') || thing.ends_with("ch") => "es",
        _ => "s",
    };
    format!("{n} {thing}{ending}")
}

pub fn minutes(ms: u64) -> String {
    match (ms + 30_000) / 60_000 {
        0 | 1 => "a minute".to_owned(),
        many => format!("{many} minutes"),
    }
}

pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let first = digits.len() % 3;
    let mut said = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && at % 3 == first {
            said.push(',');
        }
        said.push(digit);
    }
    said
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
    fn clock_formats_both_24_hour_and_12_hour() {
        let at = |hour: i8, minute: i8| {
            local(1_797_307_202_000)
                .with()
                .hour(hour)
                .minute(minute)
                .build()
                .unwrap()
        };
        let cases = [
            (0, 5, "00:05", "12:05 AM"),
            (9, 30, "09:30", "9:30 AM"),
            (12, 0, "12:00", "12:00 PM"),
            (15, 16, "15:16", "3:16 PM"),
            (20, 0, "20:00", "8:00 PM"),
            (23, 59, "23:59", "11:59 PM"),
        ];
        for (hour, minute, c24, c12) in cases {
            let zdt = at(hour, minute);
            assert_eq!(format_clock(&zdt, true), c24);
            assert_eq!(format_clock(&zdt, false), c12);
        }
    }

    #[test]
    fn long_numbers_are_in_groups() {
        let said = [0, 12, 999, 1_000, 95_872, 1_234_567].map(grouped);
        assert_eq!(said, ["0", "12", "999", "1,000", "95,872", "1,234,567"]);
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
