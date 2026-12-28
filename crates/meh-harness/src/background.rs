use crate::{home_folder, shell_command::log_files};
use meh_proto::event::Live;
use std::{
    collections::HashMap,
    io::{self, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt as _, AsyncSeekExt as _},
};

pub const POLL_INTERVAL: Duration = Duration::from_secs(2);
pub const TAIL_BYTES: usize = 4096;
const REPEAT_EVERY: u8 = 3;
const MAX_COMMAND_CHARS: usize = 2000;
const SWITCH_AFTER_MS: u64 = 10_000;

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tail {
    pub text: String,
    pub written_ms: Option<u64>,
}

impl Tail {
    pub async fn read(path: &Path) -> io::Result<Self> {
        if !tokio::fs::metadata(path).await?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut file = File::open(path).await?;
        let about = file.metadata().await?;
        let from = about.len().saturating_sub(TAIL_BYTES as u64);
        file.seek(SeekFrom::Start(from)).await?;
        let mut bytes = vec![];
        file.take(TAIL_BYTES as u64).read_to_end(&mut bytes).await?;
        let text = String::from_utf8_lossy(&bytes);
        let whole = match from > 0 {
            true => skip_partial_line(&text),
            false => &text,
        };
        let written = about.modified()?.duration_since(UNIX_EPOCH);
        let written = written.map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(0));
        Ok(Self {
            text: whole.to_owned(),
            written_ms: (about.len() > 0).then_some(written),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandLogs {
    files: Vec<PathBuf>,
    started_ms: u64,
}

impl CommandLogs {
    pub fn new(command: &str, folder: &Path, started_ms: u64) -> Self {
        Self {
            files: log_files(command, folder, &home_folder()),
            started_ms,
        }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }
}

#[derive(Default)]
pub struct LogReader(HashMap<String, Option<PathBuf>>);

impl LogReader {
    pub fn retain(&mut self, runs: impl Fn(&str) -> bool) {
        self.0.retain(|task, _| runs(task));
    }

    pub async fn latest(&mut self, task: &str, own: Tail, logs: &CommandLogs) -> Tail {
        let mut tails = vec![(None, own)];
        for file in &logs.files {
            let Ok(tail) = Tail::read(file).await else {
                continue;
            };
            let is_from_this_run = tail.written_ms.is_some_and(|at| at >= logs.started_ms);
            if is_from_this_run && !tail.text.contains('\0') {
                tails.push((Some(file.clone()), tail));
            }
        }
        let shown = self.0.get(task);
        let newest = tails.iter().filter_map(|(_, tail)| tail.written_ms).max();
        let is_current = |(file, tail): &(Option<PathBuf>, Tail)| {
            let until = tail.written_ms.map(|at| at + SWITCH_AFTER_MS);
            shown == Some(file) && until >= newest && until.is_some()
        };
        let at = tails.iter().position(is_current);
        let at = at.or_else(|| tails.iter().position(|(_, tail)| tail.written_ms == newest));
        let (file, tail) = tails.swap_remove(at.unwrap_or_default());
        self.0.insert(task.to_owned(), file);
        tail
    }
}

pub fn output_update(task: &str, command: &str, tail: &Tail) -> Live {
    let lines: Vec<_> = tail.text.lines().map(after_carriage_return).collect();
    Live::Background {
        task: task.to_owned(),
        command: command.chars().take(MAX_COMMAND_CHARS).collect(),
        output: lines.join("\n"),
        last_output_ms: tail.written_ms,
    }
}

pub fn skip_partial_line(tail: &str) -> &str {
    tail.split_once('\n').map_or(tail, |(_, rest)| rest)
}

fn after_carriage_return(line: &str) -> &str {
    let mut parts = line.rsplit('\r');
    parts.find(|part| !part.is_empty()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};

    const NOW: u64 = 1_790_000_000_000;

    fn write(path: &Path, text: &str, at_ms: u64) {
        fs::write(path, text).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        let at: SystemTime = UNIX_EPOCH + Duration::from_millis(at_ms);
        file.set_modified(at).unwrap();
    }

    fn tail(text: &str, at_ms: u64) -> Tail {
        Tail {
            text: text.to_owned(),
            written_ms: Some(at_ms),
        }
    }

    #[tokio::test]
    async fn a_command_that_writes_to_a_log_shows_the_log() {
        let folder = meh_testing::TestDir::new();
        let log = folder.join("test.log");
        let logs = CommandLogs::new("make > test.log 2>&1; tail test.log", &folder, NOW);
        let mut reader = LogReader::default();
        let nothing = Tail::default;
        assert_eq!(reader.latest("b1", nothing(), &logs).await, nothing());
        write(&log, "from an earlier run", NOW - 1);
        assert_eq!(reader.latest("b1", nothing(), &logs).await, nothing());
        write(&log, "", NOW);
        assert_eq!(reader.latest("b1", nothing(), &logs).await, nothing());
        write(&log, "ok\n", NOW + 5);
        assert_eq!(
            reader.latest("b1", nothing(), &logs).await,
            tail("ok\n", NOW + 5)
        );
        let own = tail("starts\n", NOW + 1);
        assert_eq!(reader.latest("b2", own, &logs).await, tail("ok\n", NOW + 5));
        write(&log, "a\0b", NOW + 6);
        assert_eq!(reader.latest("b3", nothing(), &logs).await, nothing());
    }

    #[tokio::test]
    async fn two_logs_written_at_once_dont_take_turns() {
        let folder = meh_testing::TestDir::new();
        let [one, two] = ["one", "two"].map(|name| folder.join(name));
        let logs = CommandLogs::new("make > one & lint > two & wait", &folder, NOW);
        let mut reader = LogReader::default();
        write(&one, "1", NOW);
        let mut latest = async || reader.latest("b1", Tail::default(), &logs).await.text;
        assert_eq!(latest().await, "1");
        write(&two, "2", NOW + 2000);
        assert_eq!(latest().await, "1");
        write(&two, "2", NOW + SWITCH_AFTER_MS + 1);
        assert_eq!(latest().await, "2", "the first has stopped");
        write(&one, "1", NOW + SWITCH_AFTER_MS + 2);
        assert_eq!(latest().await, "2");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pipe_is_never_opened() {
        let folder = meh_testing::TestDir::new();
        let pipe = folder.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert!(Tail::read(&pipe).await.is_err());
    }
}
