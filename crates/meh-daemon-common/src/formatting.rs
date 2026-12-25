use crate::cli_error::{CliError, ExitCode};
use meh_link::{api::Asks, shared::Where};
use meh_proto::formatting::local;
pub use meh_proto::formatting::{all as join_list, count as pluralize, when as relative_time};

pub fn error_string(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn root_cause_message(error: &dyn std::error::Error) -> String {
    let mut current = error;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

pub fn truncate(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(max_bytes);
    format!("{}…", &text[..end])
}

pub fn format_question(asks: &Asks) -> String {
    let choices = (1..).zip(&asks.choices).map(|(number, choice)| {
        let is_its_pick = asks.pick.map(|pick| pick + 1) == Some(number);
        let its_pick = if is_its_pick { " (its pick)" } else { "" };
        format!("\n{number}. {choice}{its_pick}")
    });
    let choices: String = choices.collect();
    match choices.is_empty() {
        true => asks.question.clone(),
        false => format!("{}\n{choices}", asks.question),
    }
}

pub fn format_timestamp(ms: u64) -> String {
    local(ms).strftime("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn format_offline_device(
    name: &str,
    tag: Option<&str>,
    gone_ms: Option<u64>,
    now: u64,
) -> String {
    let tag = tag.map_or_else(String::new, |tag| format!(" ({tag})"));
    match gone_ms {
        Some(ms) => format!(
            "{name}{tag} has been offline since {}.",
            relative_time(ms, now)
        ),
        None => format!("{name}{tag} is offline."),
    }
}

pub fn format_sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    let end = text.ends_with(char::is_alphanumeric).then_some('.');
    first.into_iter().chain(letters).chain(end).collect()
}

pub fn lowercase_leading_determiner(text: &str) -> String {
    let first = text.split_whitespace().next().unwrap_or_default();
    if matches!(first, "No" | "That" | "Every" | "Any" | "A") {
        format!("{}{}", first.to_lowercase(), &text[first.len()..])
    } else {
        text.to_owned()
    }
}

pub fn no_device_problem(
    why: String,
    on: &Where,
    offline: Vec<(&str, Option<u64>)>,
    is_one_ready: bool,
) -> CliError {
    let exit = match (is_one_ready, offline.is_empty()) {
        (true, _) => ExitCode::Refused,
        (false, false) => ExitCode::Unreachable,
        (false, true) => ExitCode::Failed,
    };
    let tag = match on {
        Where::Tag { tag } => Some(tag.as_str()),
        Where::Anywhere | Where::Computer { .. } => None,
    };
    let now = crate::now_ms();
    let away = offline
        .into_iter()
        .map(|(name, gone_ms)| format_offline_device(name, tag, gone_ms, now));
    let away: Vec<_> = if is_one_ready { vec![] } else { away.collect() };
    CliError::new(exit, why).details(away)
}

pub fn parse_duration_minutes(text: &str) -> Result<f64, String> {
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
            assert_eq!(parse_duration_minutes(text), Ok(expected), "{text}");
        }
        for wrong in ["", "soon", "h", "5x", "-5", "0", "1h30", "NaN", "inf"] {
            assert!(parse_duration_minutes(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_a_letter_or_digit_at_the_end_gets_a_period() {
        for (text, expected) in [
            ("sign in again", "Sign in again."),
            ("it answered 503", "It answered 503."),
            ("it stopped (exit status: 1)", "It stopped (exit status: 1)"),
            (r#"500 {"type":"error"}"#, r#"500 {"type":"error"}"#),
            ("trying again...", "Trying again..."),
            ("", ""),
        ] {
            assert_eq!(format_sentence(text), expected);
        }
    }

    const DAY: u64 = 24 * 60 * 60_000;

    #[test]
    fn a_computer_that_left_says_since_when() {
        let now = 1_797_307_202_000;
        let said = format_offline_device("linux-02", Some("gpu"), Some(now - 6 * DAY), now);
        assert!(
            said.starts_with("linux-02 (gpu) has been offline since "),
            "{said}"
        );
        assert!(said.contains("day at "), "{said}");
        assert_eq!(
            format_offline_device("win-01", None, None, now),
            "win-01 is offline."
        );
    }

    #[test]
    fn a_thread_that_cant_run_says_who_is_away() {
        let gpu = Where::Tag { tag: "gpu".into() };
        let why = || lowercase_leading_determiner("No gpu device is online");
        let problem = no_device_problem(why(), &gpu, vec![("linux-02", None)], false);
        assert_eq!(problem.exit, ExitCode::Unreachable);
        assert_eq!(
            problem.to_string(),
            "no gpu device is online\n  linux-02 (gpu) is offline."
        );
        let problem = no_device_problem(why(), &gpu, vec![], false);
        assert_eq!(problem.exit, ExitCode::Failed);
        let problem = no_device_problem(why(), &Where::Anywhere, vec![("a", None)], true);
        assert_eq!((problem.exit, problem.details), (ExitCode::Refused, vec![]));
        assert_eq!(
            lowercase_leading_determiner("Atlas is offline"),
            "Atlas is offline"
        );
    }
}
