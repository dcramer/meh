use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    io,
    os::unix::process::CommandExt as _,
    process::{Command, Output, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
const TIDIES_UP_WITHIN: Duration = Duration::from_secs(5);

pub fn output_within(limit: Duration, command: &mut Command) -> io::Result<Output> {
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let running = command.process_group(0).spawn()?;
    let group = Pid::from_child(&running);
    let (ended, ends) = mpsc::channel::<()>();
    thread::scope(|scope| {
        scope.spawn(move || {
            for (within, signal) in [(limit, Signal::TERM), (TIDIES_UP_WITHIN, Signal::KILL)] {
                if ends.recv_timeout(within) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
                let _ = kill_process_group(group, signal);
            }
        });
        let output = running.wait_with_output();
        drop(ended);
        output
    })
}

pub fn soon(command: &mut Command) -> Option<io::Result<Output>> {
    let output = output_within(ANSWERS_WITHIN, command.stdin(Stdio::null()));
    let was_ended = |output: &Output| output.status.code().is_none();
    (!output.as_ref().is_ok_and(was_ended)).then_some(output)
}

pub fn says(command: &mut Command) -> Option<String> {
    let said = soon(command)?.map(|output| output.stdout);
    Some(String::from_utf8_lossy(&said.unwrap_or_default()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_that_answers_in_time_is_heard_and_none_is_left_behind() {
        let sh = |script: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            command
        };
        assert_eq!(says(&mut sh("echo yes; exit 3")).as_deref(), Some("yes\n"));
        let is_gone = says(&mut Command::new("/opt/gone/program"));
        assert_eq!(is_gone.as_deref(), Some(""));
        assert_eq!(says(&mut sh("sleep 600")), None);
        let within = Duration::from_millis(50);
        let hangs = output_within(within, &mut sh("sleep 600 & sleep 600"));
        assert_eq!(hangs.unwrap().status.code(), None);
    }
}
