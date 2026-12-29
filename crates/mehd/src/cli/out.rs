use crate::cli_error::{CliError, Result};
use serde::Serialize;
use serde_json::json;
use std::{
    fmt::Display,
    io::{IsTerminal, Write},
    process::ExitCode,
    time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub struct Out {
    pub json: bool,
    is_terminal: bool,
    shows_steps: bool,
    is_meh: bool,
}

const TICK: &str = "\x1b[32m✓\x1b[0m";
const TURNS: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const TURN: Duration = Duration::from_millis(100);

fn put(text: impl Display) {
    if writeln!(std::io::stdout(), "{text}").is_err() {
        end_because_the_reader_has_left();
    }
}

fn draw(text: impl Display) {
    let mut out = std::io::stdout();
    let _ = write!(out, "{text}").and_then(|()| out.flush());
}

fn draws(term: Option<&str>) -> bool {
    !matches!(term, None | Some("" | "dumb" | "linux"))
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
            shows_steps: is_terminal && !json && draws(std::env::var("TERM").ok().as_deref()),
            is_meh,
        }
    }

    pub fn say(&self, text: impl Display) {
        if !self.json {
            put(text);
        }
    }

    pub fn done(&self, text: impl Display) {
        match self.shows_steps {
            true => put(format_args!("{TICK} {text}")),
            false => self.say(text),
        }
    }

    pub async fn during<T>(&self, step: &str, work: impl Future<Output = T>) -> T {
        if !self.shows_steps {
            return work.await;
        }
        let turns = async {
            for turn in TURNS.iter().cycle() {
                draw(format_args!("\r{turn} {step}\x1b[K"));
                tokio::time::sleep(TURN).await;
            }
        };
        let done = tokio::select! {
            done = work => done,
            () = turns => unreachable!("it turns until the work is done"),
        };
        draw("\r\x1b[K");
        done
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
            self.say(table(rows, self.is_terminal));
        }
    }

    pub fn problem(&self, problem: &CliError) -> ExitCode {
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
            return Err(CliError::usage(text.trim_end()));
        }
        put(text.trim_end());
        Ok(())
    }
}

fn table(rows: &[Vec<String>], is_terminal: bool) -> String {
    if !is_terminal {
        let rows = rows.iter().map(|row| row.join("\t"));
        return rows.collect::<Vec<_>>().join("\n");
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
    let cells = |column: usize| rows.iter().filter_map(move |row| row.get(column));
    let widths = (0..columns).map(|at| cells(at).map(|cell| cell.chars().count()).max());
    let widths: Vec<_> = widths.map(Option::unwrap_or_default).collect();
    let line = |row: &Vec<String>| {
        let mut line = String::new();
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
        let rows = [row(["gpu-01", "", "offline"]), row(["fix-é", "", "online"])];
        assert_eq!(table(&rows, true), "gpu-01  offline\nfix-é   online");
        assert_eq!(table(&rows, false), "gpu-01\t\toffline\nfix-é\t\tonline");
    }
}
