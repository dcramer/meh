use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    io::{self, ErrorKind},
    os::unix::process::CommandExt as _,
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
const TIDIES_UP_WITHIN: Duration = Duration::from_secs(5);
const IS_GONE_WITHIN: Duration = Duration::from_secs(1);
const A_MOMENT: Duration = Duration::from_millis(20);

type Ends = [(Signal, Duration); 2];

const ENDS: Ends = [
    (Signal::TERM, TIDIES_UP_WITHIN),
    (Signal::KILL, IS_GONE_WITHIN),
];

pub fn output_within(limit: Duration, command: &mut Command) -> Option<io::Result<Output>> {
    match begun(command) {
        Ok(running) => heard_within(limit, ENDS, running),
        Err(error) => Some(Err(error)),
    }
}

fn begun(command: &mut Command) -> io::Result<Child> {
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    command.process_group(0).spawn()
}

fn heard_within(limit: Duration, ends: Ends, running: Child) -> Option<io::Result<Output>> {
    let group = Pid::from_child(&running);
    let (tells, hears) = mpsc::channel();
    thread::spawn(move || tells.send(running.wait_with_output()));
    if let Ok(output) = hears.recv_timeout(limit) {
        return Some(output);
    }
    let output = ends.into_iter().find_map(|(signal, within)| {
        let _ = kill_process_group(group, signal);
        hears.recv_timeout(within).ok()
    })?;
    unless_a_signal_ended_it(output)
}

fn unless_a_signal_ended_it(output: io::Result<Output>) -> Option<io::Result<Output>> {
    let was_ended = |output: &Output| output.status.code().is_none();
    (!output.as_ref().is_ok_and(was_ended)).then_some(output)
}

pub fn soon(command: &mut Command) -> Option<io::Result<Output>> {
    let output = output_within(ANSWERS_WITHIN, command.stdin(Stdio::null()))?;
    unless_a_signal_ended_it(output)
}

pub fn says(command: &mut Command) -> Option<String> {
    let said = soon(command)?.map(|output| output.stdout);
    Some(String::from_utf8_lossy(&said.unwrap_or_default()).into_owned())
}

struct EndsWithAll(Option<Pid>);

impl Drop for EndsWithAll {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            let _ = kill_process_group(group, Signal::KILL);
        }
    }
}

pub async fn answer_within(
    limit: Duration,
    command: impl Into<tokio::process::Command>,
) -> Option<io::Result<Output>> {
    let mut command = command.into();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let answers = async {
        let running = loop {
            match command.spawn() {
                Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => {
                    tokio::time::sleep(A_MOMENT).await;
                }
                running => break running?,
            }
        };
        let group = running.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        let mut ends = EndsWithAll(group);
        let output = running.wait_with_output().await;
        ends.0 = None;
        output
    };
    tokio::time::timeout(limit, answers).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::processes::is_there_under;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn only_a_program_that_answers_in_time_is_heard_and_none_is_left_behind() {
        assert_eq!(says(&mut sh("echo yes; exit 3")).as_deref(), Some("yes\n"));
        let is_gone = says(&mut Command::new("/opt/gone/program"));
        assert_eq!(is_gone.as_deref(), Some(""));
        assert_eq!(says(&mut sh("sleep 600")), None);
        assert_eq!(says(&mut sh("echo half; kill -9 $$")), None);
        let within = Duration::from_millis(50);
        let hangs = output_within(within, &mut sh("sleep 600 & sleep 600"));
        assert!(hangs.is_none());
    }

    async fn once_it_says_its_pid(script: &str) -> (Child, Pid) {
        let folder = meh_testing::TestDir::new();
        let says = folder.join("pid");
        let running = begun(sh(script).env("SAYS", &says)).unwrap();
        let pid = async || std::fs::read_to_string(&says).ok()?.trim().parse().ok();
        let pid = meh_testing::until(pid, Option::is_some).await;
        (running, pid.and_then(Pid::from_raw).unwrap())
    }

    #[tokio::test]
    async fn a_program_may_tidy_up_before_it_ends() {
        let script = "trap 'exit 4' TERM; echo $$ > $SAYS; sleep 600 & wait";
        let (running, _) = once_it_says_its_pid(script).await;
        let tidies_up = heard_within(Duration::from_millis(50), ENDS, running);
        assert_eq!(tidies_up.unwrap().unwrap().status.code(), Some(4));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn nobody_waits_for_what_cant_be_ended() {
        let holds_on = "setsid sh -c 'echo $$ > $SAYS; exec sleep 60' &";
        let (running, pid) = once_it_says_its_pid(holds_on).await;
        let within = Duration::from_millis(50);
        let ends = ENDS.map(|(signal, _)| (signal, within));
        assert!(heard_within(within, ends, running).is_none());
        let ends = rustix::process::kill_process(pid, Signal::KILL);
        assert_eq!(ends, Ok(()), "it had gone out of its group");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_program_and_what_it_started_end_when_nobody_waits_for_it() {
        let answer = answer_within(Duration::from_secs(60), sh("echo yes; exit 3")).await;
        let answer = answer.unwrap().unwrap();
        assert_eq!(
            (answer.stdout.as_slice(), answer.status.code()),
            (&b"yes\n"[..], Some(3))
        );
        let is_gone = answer_within(Duration::from_secs(60), Command::new("/opt/gone/program"));
        assert_eq!(
            is_gone.await.unwrap().unwrap_err().kind(),
            ErrorKind::NotFound
        );
        let none_is_left = async || {
            let left = async || is_there_under(std::process::id());
            meh_testing::until(left, |is_there| !is_there).await;
        };
        let within = Duration::from_millis(50);
        assert!(
            answer_within(within, sh("sleep 600 & sleep 600"))
                .await
                .is_none()
        );
        none_is_left().await;
        let asks = answer_within(Duration::from_secs(60), sh("sleep 600 & sleep 600"));
        let asks = tokio::spawn(asks);
        meh_testing::until(async || is_there_under(std::process::id()), |it| *it).await;
        asks.abort();
        none_is_left().await;
    }
}
