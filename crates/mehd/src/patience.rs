use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    io,
    os::unix::process::CommandExt as _,
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
const TIDIES_UP_WITHIN: Duration = Duration::from_secs(5);
const IS_GONE_WITHIN: Duration = Duration::from_secs(1);

type Ends = [(Signal, Duration); 2];

const ENDS: Ends = [
    (Signal::TERM, TIDIES_UP_WITHIN),
    (Signal::KILL, IS_GONE_WITHIN),
];

pub fn output_within(limit: Duration, command: &mut Command) -> Option<io::Result<Output>> {
    heard_within(limit, ENDS, command)
}

fn heard_within(limit: Duration, ends: Ends, command: &mut Command) -> Option<io::Result<Output>> {
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let running = match command.process_group(0).spawn() {
        Ok(running) => running,
        Err(error) => return Some(Err(error)),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let tidies_up = output_within(within, &mut sh("trap 'exit 4' TERM; sleep 600 & wait"));
        assert_eq!(tidies_up.unwrap().unwrap().status.code(), Some(4));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nobody_waits_for_what_cant_be_ended() {
        let folder = meh_testing::Folder::new();
        let pid = folder.join("pid");
        let holds_on = format!(
            "setsid sh -c 'echo $$ > {}; exec sleep 60' &",
            pid.display()
        );
        let within = Duration::from_millis(50);
        let ends = ENDS.map(|(signal, _)| (signal, within));
        assert!(heard_within(within, ends, &mut sh(&holds_on)).is_none());
        let pid = std::fs::read_to_string(pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let ends = rustix::process::kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL);
        assert_eq!(ends, Ok(()), "it had gone out of its group");
    }
}
