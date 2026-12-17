use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

const MARK: &str = "MEH_THREAD";
const GRACE: Duration = Duration::from_secs(5);
const DYING: Duration = Duration::from_secs(2);

pub type Environment = BTreeMap<String, String>;

pub fn environment(thread: ThreadId, port: Option<u16>) -> Environment {
    let mut vars = Environment::from([(MARK.to_owned(), thread.to_string())]);
    vars.extend(port.map(|port| ("PORT".to_owned(), port.to_string())));
    vars
}

pub fn stop(thread: ThreadId) {
    stop_all(&[thread]);
}

pub fn stop_all(threads: &[ThreadId]) {
    stop_within(GRACE, threads);
}

fn stop_within(grace: Duration, threads: &[ThreadId]) {
    let started = Instant::now();
    let mut asked = BTreeSet::new();
    loop {
        let found = find(threads);
        let waited = started.elapsed();
        if found.is_empty() || waited >= grace + DYING {
            return;
        }
        let insists = waited >= grace;
        let signal = if insists { "-KILL" } else { "-TERM" };
        let is_next = |pid: &&String| insists || !asked.contains(*pid);
        let next: Vec<_> = found.iter().filter(is_next).cloned().collect();
        if !next.is_empty() {
            let mut kill = Command::new("kill");
            let _ = kill.arg(signal).arg("--").args(&next).output();
            asked.extend(next);
        }
        sleep(Duration::from_millis(50));
    }
}

pub fn memory(thread: ThreadId) -> u64 {
    let found = find(&[thread]);
    if found.is_empty() {
        return 0;
    }
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &found.join(",")])
        .output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    let kilobytes = String::from_utf8_lossy(&output);
    kilobytes
        .split_whitespace()
        .filter_map(|n| n.parse::<u64>().ok())
        .sum::<u64>()
        * 1024
}

pub async fn stop_soon(thread: ThreadId) {
    let _ = meh_telemetry::blocking(move || stop(thread)).await;
}

#[cfg(target_os = "linux")]
fn find(threads: &[ThreadId]) -> Vec<String> {
    let marks: Vec<_> = threads
        .iter()
        .map(|id| format!("{MARK}={id}").into_bytes())
        .collect();
    let own = std::process::id().to_string();
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return vec![];
    };
    processes
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.bytes().all(|b| b.is_ascii_digit()) && *name != own)
        .filter(|pid| {
            let environment = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
            environment
                .split(|&b| b == 0)
                .any(|var| marks.iter().any(|mark| mark == var))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn find(threads: &[ThreadId]) -> Vec<String> {
    let marks: Vec<_> = threads.iter().map(|id| format!("{MARK}={id}")).collect();
    let own = std::process::id().to_string();
    let Ok(output) = Command::new("ps")
        .args(["-Eww", "-o", "pid=,command="])
        .output()
    else {
        return vec![];
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| {
            line.split_whitespace()
                .any(|word| marks.iter().any(|mark| mark == word))
        })
        .filter_map(|line| line.split_whitespace().next())
        .filter(|pid| *pid != own)
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_what_starts_meanwhile_to_stop_too() {
        let thread = ThreadId::made_at(1);
        let mut command = Command::new("sh");
        command.args(["-c", "trap 'sleep 60 & exit' TERM; sleep 60 & wait"]);
        let mut late = command.envs(environment(thread, None)).spawn().unwrap();
        while find(&[thread]).len() < 2 {
            sleep(Duration::from_millis(10));
        }
        let reaper = std::thread::spawn(move || late.wait());
        let started = Instant::now();
        stop(thread);
        assert!(started.elapsed() < GRACE, "it had to be killed");
        reaper.join().unwrap().unwrap();
        assert_eq!(find(&[thread]), Vec::<String>::new());
    }

    #[test]
    fn stops_what_the_thread_started_and_nothing_else() {
        let start = |thread| {
            let mut command = Command::new("sh");
            command.args(["-c", "trap '' TERM; sleep 60 & wait; sleep 60"]);
            command.envs(environment(thread, Some(1))).spawn().unwrap()
        };
        let grace = Duration::from_millis(500);
        let (ours, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let (mut stubborn, mut untouched) = (start(ours), start(other));
        while find(&[ours]).len() < 2 || find(&[other]).len() < 2 {
            sleep(Duration::from_millis(10));
        }
        let reaper = std::thread::spawn(move || stubborn.wait());
        stop_within(grace, &[ours]);
        reaper.join().unwrap().unwrap();
        assert_eq!(find(&[ours]), Vec::<String>::new());
        assert!(untouched.try_wait().unwrap().is_none());
        stop_within(grace, &[other]);
        untouched.wait().unwrap();
    }
}
