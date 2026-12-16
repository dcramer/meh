//! Finds and stops what a thread left running, such as a dev server (C2).
//!
//! Everything started in a thread carries its ID in the environment, and passes it
//! on to whatever that starts. A process group wouldn't be enough: anything can
//! leave one, and dev servers do.

use meh_proto::id::ThreadId;
use std::{
    collections::BTreeMap,
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

const MARK: &str = "MEH_THREAD";
const GRACE: Duration = Duration::from_secs(5);
const DYING: Duration = Duration::from_secs(2);

pub type Environment = BTreeMap<String, String>;

/// What every process in a thread is given.
pub fn environment(thread: ThreadId, port: Option<u16>) -> Environment {
    let mut vars = Environment::from([(MARK.to_owned(), thread.to_string())]);
    vars.extend(port.map(|port| ("PORT".to_owned(), port.to_string())));
    vars
}

/// Ask them to stop, then insist. Blocks for up to a few seconds.
pub fn stop(thread: ThreadId) {
    stop_all(&[thread]);
}

/// The same for several threads at once, for when mehd itself is stopping.
pub fn stop_all(threads: &[ThreadId]) {
    let started = Instant::now();
    let mut has_asked = false;
    loop {
        let found = find(threads);
        let waited = started.elapsed();
        if found.is_empty() || waited >= GRACE + DYING {
            return;
        }
        let insists = waited >= GRACE;
        if insists || !has_asked {
            let signal = if insists { "-KILL" } else { "-TERM" };
            let _ = Command::new("kill")
                .arg(signal)
                .arg("--")
                .args(&found)
                .output();
            has_asked = true;
        }
        sleep(Duration::from_millis(50));
    }
}

/// How much memory a thread's agent and everything it started are using. Claude
/// threads share one sidecar, which isn't counted.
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

/// [`stop`], without holding up other threads.
pub async fn stop_soon(thread: ThreadId) {
    let _ = tokio::task::spawn_blocking(move || stop(thread)).await;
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
            // Unreadable means it's another user's, so not ours to stop.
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
    fn stops_what_the_thread_started_and_nothing_else() {
        let start = |thread| {
            let mut command = Command::new("sh");
            // Ignores the polite request, in a session of its own.
            command.args(["-c", "trap '' TERM; sleep 60 & wait; sleep 60"]);
            command.envs(environment(thread, Some(1))).spawn().unwrap()
        };
        let (ours, other) = (ThreadId::new(1), ThreadId::new(1));
        let (mut stubborn, mut untouched) = (start(ours), start(other));
        while find(&[ours]).len() < 2 || find(&[other]).len() < 2 {
            sleep(Duration::from_millis(10));
        }
        // Reaped here, or it would stay behind as a zombie.
        let reaper = std::thread::spawn(move || stubborn.wait());
        stop(ours);
        reaper.join().unwrap().unwrap();
        assert_eq!(find(&[ours]), Vec::<String>::new());
        assert!(untouched.try_wait().unwrap().is_none());
        stop(other);
        untouched.wait().unwrap();
    }
}
