use crate::words;

const LINES: usize = 20;
const SILENT_MS: u64 = 5 * 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printed {
    pub command: String,
    pub output: String,
    pub last_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Latest {
    Line(String),
    When(String),
}

impl Printed {
    pub fn latest(&self, is_open: bool, now: u64) -> Latest {
        let is_silent = |last: u64| now.saturating_sub(last) >= SILENT_MS;
        let Some(last) = self.last_ms else {
            return Latest::When("No output yet".into());
        };
        let output = without_colours(&self.output);
        let line = output.lines().map(str::trim).rfind(|it| !it.is_empty());
        match line.filter(|_| !is_open && !is_silent(last)) {
            Some(line) => Latest::Line(line.to_owned()),
            None => Latest::When(format!("Last output {}", words::ago(last, now))),
        }
    }

    pub fn whole(&self) -> Vec<String> {
        let output = without_colours(&self.output);
        let lines: Vec<_> = output.trim_end().lines().collect();
        let command = self.command.trim().lines().enumerate();
        let command = command.map(|(at, line)| match at {
            0 => format!("$ {line}"),
            _ => line.to_owned(),
        });
        let last = &lines[lines.len().saturating_sub(LINES)..];
        command
            .chain(last.iter().map(|line| (*line).to_owned()))
            .collect()
    }
}

fn without_colours(output: &str) -> String {
    let mut parts = output.split("\x1b[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find(|it: char| it.is_ascii_alphabetic());
        plain.push_str(end.map_or("", |at| &part[at + 1..]));
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_790_000_000_000;

    fn printed(output: &str, last_ms: Option<u64>) -> Printed {
        Printed {
            command: "npm test\n".into(),
            output: output.into(),
            last_ms,
        }
    }

    #[test]
    fn a_row_has_its_last_line_until_its_open_or_silent() {
        let tests = printed("one\n  \x1b[32mok\x1b[0m  clippy \n\n", Some(NOW));
        let when = |words: &str| Latest::When(words.into());
        assert_eq!(tests.latest(false, NOW), Latest::Line("ok  clippy".into()));
        assert_eq!(tests.latest(true, NOW), when("Last output just now"));
        assert_eq!(
            tests.latest(false, NOW + 2 * SILENT_MS),
            when("Last output 10 minutes ago")
        );
        assert_eq!(printed("", None).latest(false, NOW), when("No output yet"));
    }

    #[test]
    fn opened_its_the_command_and_the_end_of_what_it_printed() {
        let many: String = (1..=30).map(|at| format!("line {at}\n")).collect();
        let whole = printed(&many, Some(NOW)).whole();
        assert_eq!(whole.len(), 1 + LINES);
        assert_eq!((&*whole[0], &*whole[1]), ("$ npm test", "line 11"));
        assert_eq!(whole.last().unwrap(), "line 30");
        assert_eq!(printed("", None).whole(), ["$ npm test"]);
    }
}
