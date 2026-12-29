use crate::formatting::count;
use meh_proto::formatting::without_ansi_codes;
use serde::Serialize;

const LINES: usize = 20;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const SILENT_MS: u64 = 5 * MINUTE;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Printed {
    line: Option<String>,
    last_ms: Option<u64>,
    silent_from_ms: Option<u64>,
    pub command: Option<String>,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Says {
    Line(String),
    When(String),
}

impl Printed {
    pub fn new(title: Option<&str>, command: &str, output: &str, last_ms: Option<u64>) -> Self {
        let command = command.trim();
        let is_in_title = title.is_some_and(|title| command.contains(title));
        let output = without_ansi_codes(output);
        let line = output.lines().map(str::trim).rfind(|it| !it.is_empty());
        Self {
            line: line.map(str::to_owned),
            last_ms,
            silent_from_ms: last_ms.map(|last| last + SILENT_MS),
            command: (!is_in_title).then(|| command.to_owned()),
            output: last_lines(&output),
        }
    }

    pub fn says(&self, is_open: bool, now: u64) -> Option<Says> {
        let past = self.last_ms.map(|last| now.saturating_sub(last));
        if is_open {
            let when = past.map_or("No output yet".into(), last_output);
            return Some(Says::When(when));
        }
        let is_silent = self.silent_from_ms.is_some_and(|from| now >= from);
        match past.filter(|_| is_silent) {
            Some(past) => Some(Says::When(format!("No output for {}", brief(past)))),
            None => self.line.clone().map(Says::Line),
        }
    }
}

fn last_output(past: u64) -> String {
    let long = match past {
        _ if past < MINUTE => return "Last output just now".into(),
        _ if past < HOUR => count(past / MINUTE, "minute"),
        _ if past < DAY => count(past / HOUR, "hour"),
        _ => count(past / DAY, "day"),
    };
    format!("Last output {long} ago")
}

fn last_lines(output: &str) -> String {
    let lines: Vec<_> = output.trim_end().lines().collect();
    let last = &lines[lines.len().saturating_sub(LINES)..];
    let indent = |line: &&str| line.len() - line.trim_start_matches(' ').len();
    let written = last.iter().filter(|line| !line.trim().is_empty());
    let shared = written.map(indent).min().unwrap_or_default();
    let lines = last
        .iter()
        .map(|line| line.get(shared..).unwrap_or_default());
    lines.collect::<Vec<_>>().join("\n")
}

fn brief(ms: u64) -> String {
    let minutes = ms / MINUTE;
    match minutes / 60 {
        0 => format!("{minutes}m"),
        hours => format!("{hours}h {:02}m", minutes % 60),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const NOW: u64 = 1_790_000_000_000;

    fn printed(output: &str, last_ms: Option<u64>) -> Printed {
        Printed::new(Some("Run the tests"), "npm test\n", output, last_ms)
    }

    pub fn every() -> Vec<(Printed, u64)> {
        let tests = printed("one\n  \x1b[32mok\x1b[0m  clippy \n\n", Some(NOW));
        let minutes = [0, 1, 4, 5, 10, 65, 20 * 60, 8 * 24 * 60];
        let later = minutes.map(|after| (tests.clone(), NOW + after * MINUTE));
        let never = (printed("", None), NOW);
        later.into_iter().chain([never]).collect()
    }

    #[test]
    fn closed_its_the_last_line_until_its_silent_and_nothing_if_it_never_printed() {
        let says = every().into_iter().map(|(it, now)| it.says(false, now));
        let line = || Some(Says::Line("ok  clippy".into()));
        let silent = |time: &str| Some(Says::When(format!("No output for {time}")));
        let all = [
            line(),
            line(),
            line(),
            silent("5m"),
            silent("10m"),
            silent("1h 05m"),
            silent("20h 00m"),
            silent("192h 00m"),
            None,
        ];
        assert_eq!(says.collect::<Vec<_>>(), all);
    }

    #[test]
    fn opened_it_says_when_it_last_printed() {
        let says = every().into_iter().map(|(it, now)| it.says(true, now));
        let all = [
            "Last output just now",
            "Last output 1 minute ago",
            "Last output 4 minutes ago",
            "Last output 5 minutes ago",
            "Last output 10 minutes ago",
            "Last output 1 hour ago",
            "Last output 20 hours ago",
            "Last output 8 days ago",
            "No output yet",
        ];
        assert_eq!(
            says.collect::<Vec<_>>(),
            all.map(|it| Some(Says::When(it.into())))
        );
    }

    #[test]
    fn opened_its_the_command_and_the_end_of_what_it_printed() {
        let many: String = (1..=30).map(|at| format!("line {at}\n")).collect();
        let all = printed(&many, Some(NOW));
        let lines: Vec<_> = all.output.lines().collect();
        assert_eq!(
            (all.command.as_deref(), lines.len()),
            (Some("npm test"), LINES)
        );
        assert_eq!((lines[0], lines[LINES - 1]), ("line 11", "line 30"));
        assert_eq!(printed("", None).output, "");
    }

    #[test]
    fn a_command_is_left_out_if_the_title_is_from_it_and_whole() {
        let command = |title| Printed::new(title, "cd web; npm test > a.log", "", None).command;
        assert_eq!(command(Some("npm test")), None);
        for other in [Some("Run the tests"), Some("cd web; npm…"), None] {
            assert!(command(other).is_some(), "{other:?}");
        }
    }

    #[test]
    fn what_every_line_is_indented_by_is_left_out() {
        let output = |output| printed(output, Some(NOW)).output;
        assert_eq!(output("    ok  a\n\n      b\n   \n"), "ok  a\n\n  b");
        assert_eq!(output("é\n  b"), "é\n  b");
    }
}
