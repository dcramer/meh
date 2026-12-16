use crate::problem::{Exit, Problem};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use meh_link::shared::Where;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

fn local(ms: u64) -> ZonedDateTime {
    let ms = i64::try_from(ms).unwrap_or(i64::MAX);
    let at = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(TimeZone::system())
}

pub fn when(ms: u64, now: u64) -> String {
    let (at, today) = (local(ms), local(now));
    let days = (at.date() - today.date()).get_days();
    let clock = at.strftime("%H:%M");
    match days {
        0 => clock.to_string(),
        1 => format!("tomorrow at {clock}"),
        -1 => format!("yesterday at {clock}"),
        -6..=6 => format!("{} at {clock}", at.strftime("%A")),
        _ => at.strftime("%-d %B").to_string(),
    }
}

pub fn stamp(ms: u64) -> String {
    local(ms).strftime("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn span(ms: u64) -> String {
    match ms {
        _ if ms < MINUTE => format!("{}s", ms / 1000),
        _ if ms < HOUR => format!("{}m", ms / MINUTE),
        _ if ms < DAY => format!("{}h", ms / HOUR),
        _ => format!("{}d", ms / DAY),
    }
}

pub fn count(n: usize, thing: &str) -> String {
    let ending = if n == 1 { "" } else { "s" };
    format!("{n} {thing}{ending}")
}

pub fn all(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

pub fn offline(name: &str, tag: Option<&str>, gone_ms: Option<u64>, now: u64) -> String {
    let tag = tag.map_or_else(String::new, |tag| format!(" ({tag})"));
    match gone_ms {
        Some(ms) => format!("{name}{tag} has been offline since {}.", when(ms, now)),
        None => format!("{name}{tag} is offline."),
    }
}

pub fn sentence(text: &str) -> String {
    let first = text.split_whitespace().next().unwrap_or_default();
    if matches!(first, "No" | "That" | "Every" | "Any" | "A") {
        format!("{}{}", first.to_lowercase(), &text[first.len()..])
    } else {
        text.to_owned()
    }
}

pub fn no_computer(
    why: String,
    on: &Where,
    wanted: &str,
    offline: Vec<(&str, Option<u64>)>,
    is_one_ready: bool,
) -> Problem {
    let exit = match (is_one_ready, offline.is_empty()) {
        (true, _) => Exit::Refused,
        (false, false) => Exit::Unreachable,
        (false, true) => Exit::Failed,
    };
    let tag = match on {
        Where::Tag { tag } => Some(tag.as_str()),
        Where::Anywhere | Where::Computer { .. } => None,
    };
    let now = crate::now_ms();
    let away = offline
        .into_iter()
        .map(|(name, gone_ms)| self::offline(name, tag, gone_ms, now));
    let away: Vec<_> = if is_one_ready { vec![] } else { away.collect() };
    let list = match tag {
        Some(tag) if exit != Exit::Failed => format!("meh computer list --tag {tag}"),
        _ => "meh computer list".to_owned(),
    };
    let hint = if wanted.eq_ignore_ascii_case("anywhere") {
        list
    } else {
        format!("--on anywhere, or {list}")
    };
    Problem::new(exit, why).details(away).hint(hint)
}

pub fn minutes(text: &str) -> Result<f64, String> {
    let wrong = || format!("\"{text}\" isn't a length of time. Write it like 30m, 2h or 1h30m");
    let text = text.trim();
    if let Ok(minutes) = text.parse::<f64>() {
        return if minutes.is_finite() && minutes > 0.0 {
            Ok(minutes)
        } else {
            Err(wrong())
        };
    }
    let (mut total, mut number) = (0.0, String::new());
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1.0 / 60.0,
            'm' => 1.0,
            'h' => 60.0,
            'd' => 24.0 * 60.0,
            _ => return Err(wrong()),
        };
        total += number.parse::<f64>().map_err(|_| wrong())? * unit;
        number.clear();
    }
    if number.is_empty() && total > 0.0 {
        Ok(total)
    } else {
        Err(wrong())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_of_time_is_written_the_way_people_write_it() {
        for (text, expected) in [
            ("30m", 30.0),
            ("2h", 120.0),
            ("1h30m", 90.0),
            ("90s", 1.5),
            ("1d", 1440.0),
            ("45", 45.0),
            ("0.5h", 30.0),
        ] {
            assert_eq!(minutes(text), Ok(expected), "{text}");
        }
        for wrong in ["", "soon", "h", "5x", "-5", "0", "1h30", "NaN", "inf"] {
            assert!(minutes(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_computer_that_left_says_since_when() {
        let now = 1_797_307_202_000;
        let said = offline("linux-02", Some("gpu"), Some(now - 6 * DAY), now);
        assert!(
            said.starts_with("linux-02 (gpu) has been offline since "),
            "{said}"
        );
        assert!(said.contains("day at "), "{said}");
        assert_eq!(offline("win-01", None, None, now), "win-01 is offline.");
    }

    #[test]
    fn a_thread_that_cant_run_says_who_is_away_and_what_to_try() {
        let gpu = Where::Tag { tag: "gpu".into() };
        let why = || sentence("No gpu computer is online");
        let problem = no_computer(why(), &gpu, "gpu", vec![("linux-02", None)], false);
        assert_eq!(problem.exit, Exit::Unreachable);
        assert_eq!(
            problem.to_string(),
            "no gpu computer is online\n  linux-02 (gpu) is offline.\n  \
             Try: --on anywhere, or meh computer list --tag gpu"
        );
        let problem = no_computer(why(), &gpu, "gpu", vec![], false);
        assert_eq!(problem.exit, Exit::Failed);
        assert_eq!(problem.hint.unwrap(), "--on anywhere, or meh computer list");
        let anywhere = Where::Anywhere;
        let problem = no_computer(why(), &anywhere, "anywhere", vec![("a", None)], true);
        assert_eq!((problem.exit, problem.details), (Exit::Refused, vec![]));
        assert_eq!(problem.hint.unwrap(), "meh computer list");
        assert_eq!(sentence("Atlas is offline"), "Atlas is offline");
    }

    #[test]
    fn names_are_listed_the_way_people_say_them() {
        let names =
            |names: &[&str]| all(&names.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(names(&["a"]), "a");
        assert_eq!(names(&["a", "b"]), "a and b");
        assert_eq!(names(&["a", "b", "c"]), "a, b and c");
    }
}
