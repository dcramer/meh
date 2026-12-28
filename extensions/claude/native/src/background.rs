use meh_harness::background::{CommandLogs, LogReader, RecentUpdates, Tail, output_update};
use meh_proto::event::{Live, workflow::Workflow};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub task: String,
    pub command: String,
    pub output: PathBuf,
    pub logs: CommandLogs,
}

#[derive(Default)]
pub struct Watching {
    recent: RecentUpdates,
    logs: LogReader,
}

impl Watching {
    pub async fn look(&mut self, jobs: &[Job], workflows: Vec<(String, Workflow)>) -> Vec<Live> {
        self.recent.retain(|task| {
            let is_a_job = jobs.iter().any(|job| job.task == *task);
            is_a_job || workflows.iter().any(|(its, _)| its == task)
        });
        let mut news = vec![];
        self.logs
            .retain(|task| jobs.iter().any(|job| job.task == task));
        for (task, workflow) in workflows {
            let live = Live::Workflow {
                task: task.clone(),
                workflow,
            };
            news.extend(self.recent.unless_repeated(&task, live));
        }
        for job in jobs {
            let Ok(own) = Tail::read(&job.output).await else {
                continue;
            };
            let tail = self.logs.latest(&job.task, own, &job.logs).await;
            let live = output_update(&job.task, &job.command, &tail);
            news.extend(self.recent.unless_repeated(&job.task, live));
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(meh_testing::TestDir);

    impl Folder {
        fn new() -> Self {
            Self(meh_testing::TestDir::new())
        }
    }

    fn job(output: PathBuf) -> Job {
        Job {
            task: "b1".into(),
            command: "./dev test".into(),
            logs: CommandLogs::new("./dev test", &output, 0),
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
        assert_eq!(
            watching.look(&jobs, vec![]).await,
            [],
            "it hasn't got a file yet"
        );

        std::fs::write(&jobs[0].output, "").unwrap();
        let news = watching.look(&jobs, vec![]).await;
        assert_eq!(output(&news[0]), ("", None), "it hasn't printed anything");

        std::fs::write(&jobs[0].output, "one\n10%\r55%\r100%\ntwo\r\n").unwrap();
        let news = watching.look(&jobs, vec![]).await;
        let (text, last) = output(&news[0]);
        assert_eq!(text, "one\n100%\ntwo");
        assert!(last.unwrap() > 1_600_000_000_000);

        let mut said = vec![];
        for _ in 0..6 {
            said.push(watching.look(&jobs, vec![]).await.len());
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
        let news = Watching::default().look(&jobs, vec![]).await;
        let (text, _) = output(&news[0]);
        assert!(text.len() < 4096 && text.len() > 3000, "{}", text.len());
        assert!(text.starts_with("line 4"), "{text}");
        assert!(text.ends_with("line 4999 é"));
    }
}
