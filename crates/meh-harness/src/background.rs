use meh_proto::event::Live;
use std::{collections::HashMap, time::Duration};

pub const POLL_INTERVAL: Duration = Duration::from_secs(2);
pub const TAIL_BYTES: usize = 4096;
const REPEAT_EVERY: u8 = 3;
const MAX_COMMAND_CHARS: usize = 2000;

#[derive(Default)]
pub struct RecentUpdates(HashMap<String, (Live, u8)>);

impl RecentUpdates {
    pub fn retain(&mut self, runs: impl Fn(&str) -> bool) {
        self.0.retain(|task, _| runs(task));
    }

    pub fn unless_repeated(&mut self, task: &str, live: Live) -> Option<Live> {
        let last = self.0.get(task).filter(|(last, _)| *last == live);
        let repeats = last.map_or(0, |(_, repeats)| repeats + 1) % REPEAT_EVERY;
        self.0.insert(task.to_owned(), (live.clone(), repeats));
        (repeats == 0).then_some(live)
    }
}

pub fn output_update(task: &str, command: &str, tail: &str, last_output_ms: Option<u64>) -> Live {
    let lines: Vec<_> = tail.lines().map(after_carriage_return).collect();
    Live::Background {
        task: task.to_owned(),
        command: command.chars().take(MAX_COMMAND_CHARS).collect(),
        output: lines.join("\n"),
        last_output_ms,
    }
}

pub fn skip_partial_line(tail: &str) -> &str {
    tail.split_once('\n').map_or(tail, |(_, rest)| rest)
}

fn after_carriage_return(line: &str) -> &str {
    let mut parts = line.rsplit('\r');
    parts.find(|part| !part.is_empty()).unwrap_or_default()
}
