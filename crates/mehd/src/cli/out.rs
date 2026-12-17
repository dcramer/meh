use crate::problem::{Problem, Result};
use serde::Serialize;
use serde_json::json;
use std::{
    fmt::Display,
    io::{IsTerminal, Write},
    process::ExitCode,
};

#[derive(Clone, Copy, Debug)]
pub struct Out {
    pub json: bool,
    is_terminal: bool,
    is_meh: bool,
}

fn put(text: impl Display) {
    if writeln!(std::io::stdout(), "{text}").is_err() {
        end_because_the_reader_has_left();
    }
}

fn end_because_the_reader_has_left() -> ! {
    std::process::exit(0)
}

impl Out {
    pub fn new(json: bool, is_meh: bool) -> Self {
        let is_terminal = std::io::stdout().is_terminal();
        Self {
            json,
            is_terminal,
            is_meh,
        }
    }

    pub fn is_for_a_person(&self) -> bool {
        self.is_terminal && !self.json
    }

    pub fn say(&self, text: impl Display) {
        if !self.json {
            put(text);
        }
    }

    pub fn data(&self, data: &impl Serialize) {
        if self.json {
            put(serde_json::to_string_pretty(data).expect("data always serializes"));
        }
    }

    pub fn line(&self, data: &impl Serialize) {
        if self.json {
            put(json!(data));
        }
    }

    pub fn table(&self, rows: &[Vec<String>]) {
        if !rows.is_empty() {
            self.say(table(rows, "", self.is_terminal));
        }
    }

    pub fn list(&self, rows: &[Vec<String>]) {
        if !rows.is_empty() {
            self.say(table(rows, "  ", true));
        }
    }

    pub fn aligned(&self, rows: &[Vec<String>]) -> Vec<String> {
        let text = table(rows, "  ", true);
        text.lines().map(str::to_owned).collect()
    }

    pub fn problem(&self, problem: &Problem) -> ExitCode {
        if self.json {
            eprintln!("{}", json!({"error": problem}));
        } else {
            let start = if self.is_meh { "error" } else { "meh" };
            eprintln!("{start}: {problem}");
        }
        ExitCode::from(problem.exit as u8)
    }

    pub fn not_run(&self, error: &clap::Error) -> Result<()> {
        let text = error.to_string();
        if error.use_stderr() {
            let text = text.strip_prefix("error: ").unwrap_or(&text);
            return Err(Problem::usage(text.trim_end()));
        }
        put(text.trim_end());
        Ok(())
    }
}

fn table(rows: &[Vec<String>], before: &str, is_terminal: bool) -> String {
    if !is_terminal {
        let rows = rows.iter().map(|row| row.join("\t"));
        return rows.collect::<Vec<_>>().join("\n");
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
    let cells = |column: usize| rows.iter().filter_map(move |row| row.get(column));
    let widths = (0..columns).map(|at| cells(at).map(|cell| cell.chars().count()).max());
    let widths: Vec<_> = widths.map(Option::unwrap_or_default).collect();
    let line = |row: &Vec<String>| {
        let mut line = before.to_owned();
        for (cell, width) in row.iter().zip(&widths) {
            if *width > 0 {
                line.push_str(&format!("{cell:<width$}  "));
            }
        }
        line.trim_end().to_owned()
    };
    rows.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up_for_people_and_split_at_tabs_for_programs() {
        let row = |cells: [&str; 3]| cells.map(str::to_owned).to_vec();
        let rows = [
            row(["bump-sqlx", "", "needs you"]),
            row(["fix-é", "", "running"]),
        ];
        assert_eq!(
            table(&rows, "  ", true),
            "  bump-sqlx  needs you\n  fix-é      running"
        );
        assert_eq!(
            table(&rows, "", false),
            "bump-sqlx\t\tneeds you\nfix-é\t\trunning"
        );
    }
}
