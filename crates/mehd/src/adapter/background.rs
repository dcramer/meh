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

pub const LOOKS_EVERY: Duration = Duration::from_secs(2);
const SAYS_AGAIN_AFTER: u8 = 3;
const TAIL: u64 = 4096;
const COMMAND: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub task: String,
    pub command: String,
    pub output: PathBuf,
}

#[derive(Default)]
pub struct Watching {
    said: HashMap<String, (Live, u8)>,
}

impl Watching {
    pub async fn look(&mut self, jobs: &[Job]) -> Vec<Live> {
        self.said
            .retain(|task, _| jobs.iter().any(|job| job.task == *task));
        let mut news = vec![];
        for job in jobs {
            let Ok((output, last_output_ms)) = tail(&job.output).await else {
                continue;
            };
            let live = Live::Background {
                task: job.task.clone(),
                command: job.command.chars().take(COMMAND).collect(),
                output,
                last_output_ms,
            };
            let said = self.said.get(&job.task).filter(|(said, _)| *said == live);
            let looks = said.map_or(0, |(_, looks)| looks + 1) % SAYS_AGAIN_AFTER;
            if looks == 0 {
                news.push(live.clone());
            }
            self.said.insert(job.task.clone(), (live, looks));
        }
        news
    }
}

async fn tail(path: &Path) -> io::Result<(String, Option<u64>)> {
    let mut file = File::open(path).await?;
    let about = file.metadata().await?;
    if !about.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let from = about.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(from)).await?;
    let mut bytes = vec![];
    file.take(TAIL).read_to_end(&mut bytes).await?;
    let text = String::from_utf8_lossy(&bytes);
    let whole = match text.split_once('\n') {
        Some((_, rest)) if from > 0 => rest,
        _ => &text,
    };
    let lines: Vec<_> = whole.lines().map(as_a_terminal_leaves_it).collect();
    let written = about.modified()?.duration_since(UNIX_EPOCH);
    let written = written.map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(0));
    Ok((lines.join("\n"), (about.len() > 0).then_some(written)))
}

fn as_a_terminal_leaves_it(line: &str) -> &str {
    let mut parts = line.rsplit('\r');
    parts.find(|part| !part.is_empty()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let name = format!("meh-background-{:x}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn job(output: PathBuf) -> Job {
        Job {
            task: "b1".into(),
            command: "./dev test".into(),
            output,
        }
    }

    fn output(live: &Live) -> (&str, Option<u64>) {
        let Live::Background {
            output,
            last_output_ms,
            ..
        } = live
        else {
            panic!("{live:?}")
        };
        (output, *last_output_ms)
    }

    #[tokio::test]
    async fn a_job_tells_its_latest_output_when_it_changes_and_now_and_then() {
        let folder = Folder::new();
        let jobs = [job(folder.0.join("b1.output"))];
        let mut watching = Watching::default();
        assert_eq!(watching.look(&jobs).await, [], "it hasn't got a file yet");

        std::fs::write(&jobs[0].output, "").unwrap();
        let news = watching.look(&jobs).await;
        assert_eq!(output(&news[0]), ("", None), "it hasn't printed anything");

        std::fs::write(&jobs[0].output, "one\n10%\r55%\r100%\ntwo\r\n").unwrap();
        let news = watching.look(&jobs).await;
        let (text, last) = output(&news[0]);
        assert_eq!(text, "one\n100%\ntwo");
        assert!(last.unwrap() > 1_600_000_000_000);

        let mut said = vec![];
        for _ in 0..6 {
            said.push(watching.look(&jobs).await.len());
        }
        let for_those_who_come_later = [0, 0, 1, 0, 0, 1];
        assert_eq!(said, for_those_who_come_later);
    }

    #[tokio::test]
    async fn only_the_end_of_a_long_output_is_read_from_a_whole_line_on() {
        let folder = Folder::new();
        let jobs = [job(folder.0.join("b1.output"))];
        let lines: Vec<_> = (0..5000).map(|n| format!("line {n} é")).collect();
        std::fs::write(&jobs[0].output, lines.join("\n")).unwrap();
        let news = Watching::default().look(&jobs).await;
        let (text, _) = output(&news[0]);
        assert!(text.len() < 4096 && text.len() > 3000, "{}", text.len());
        assert!(text.starts_with("line 4"), "{text}");
        assert!(text.ends_with("line 4999 é"));
    }
}
