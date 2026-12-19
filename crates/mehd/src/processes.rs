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
    stop_within(GRACE, || find(of(threads)));
}

pub fn stop_with(variable: &str, grace: Duration) {
    stop_within(grace, || find(|its| its == variable));
}

#[cfg(target_os = "linux")]
pub fn adopt_what_is_orphaned() {
    let own = rustix::process::getpid();
    let _ = rustix::process::set_child_subreaper(Some(own));
}

#[cfg(not(target_os = "linux"))]
pub fn adopt_what_is_orphaned() {}

pub fn stop_what_this_one_started(grace: Duration) {
    stop_within(grace, || under(std::process::id()));
}

#[cfg(target_os = "linux")]
fn under(top: u32) -> Vec<String> {
    let mut parents = BTreeMap::<u32, Vec<u32>>::new();
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    for process in processes {
        let stat = std::fs::read_to_string(process.path().join("stat")).unwrap_or_default();
        if let Some((pid, parent)) = with_its_parent(&stat) {
            parents.entry(parent).or_default().push(pid);
        }
    }
    let (mut found, mut next) = (vec![], vec![top]);
    while let Some(parent) = next.pop() {
        let children = parents.remove(&parent).unwrap_or_default();
        found.extend(children.iter().map(u32::to_string));
        next.extend(children);
    }
    found
}

#[cfg(target_os = "linux")]
fn with_its_parent(stat: &str) -> Option<(u32, u32)> {
    let (pid, _) = stat.split_once(" (")?;
    let (_, after_its_name) = stat.rsplit_once(") ")?;
    let mut fields = after_its_name.split(' ');
    let has_ended = fields.next()? == "Z";
    let parent = fields.next()?.parse().ok()?;
    (!has_ended).then_some((pid.parse().ok()?, parent))
}

#[cfg(not(target_os = "linux"))]
fn under(_: u32) -> Vec<String> {
    vec![]
}

fn of(threads: &[ThreadId]) -> impl Fn(&str) -> bool {
    |variable| marked(variable).is_some_and(|thread| threads.contains(&thread))
}

fn stop_within(grace: Duration, find: impl Fn() -> Vec<String>) {
    let started = Instant::now();
    stop_as_time_passes(|| started.elapsed(), grace, find);
}

fn stop_as_time_passes(
    waited: impl Fn() -> Duration,
    grace: Duration,
    find: impl Fn() -> Vec<String>,
) {
    let mut asked = BTreeSet::new();
    loop {
        let found = find();
        let waited = waited();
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

pub fn memory_of_each() -> BTreeMap<ThreadId, u64> {
    let mut each = BTreeMap::new();
    for (pid, thread) in all(marked) {
        *each.entry(thread).or_default() += memory_of(&pid);
    }
    each
}

fn find(is_theirs: impl Fn(&str) -> bool) -> Vec<String> {
    let theirs = all(|variable| is_theirs(variable).then_some(()));
    theirs.iter().map(|(pid, ())| pid.to_string()).collect()
}

fn marked(variable: &str) -> Option<ThreadId> {
    variable.strip_prefix(MARK)?.strip_prefix('=')?.parse().ok()
}

pub async fn stop_soon(thread: ThreadId) {
    let _ = meh_telemetry::blocking(move || stop(thread)).await;
}

#[cfg(target_os = "linux")]
type Pid = String;

#[cfg(target_os = "linux")]
fn memory_of(pid: &Pid) -> u64 {
    let read = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"));
    not_given_back(&read.unwrap_or_default()) * 1024
}

#[cfg(target_os = "linux")]
fn not_given_back(rollup: &str) -> u64 {
    let field = |name: &str| {
        let line = rollup.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse::<u64>().ok()
    };
    match (field("Pss_Anon:"), field("Pss_Shmem:")) {
        (Some(own), shared) => own + shared.unwrap_or(0),
        (None, _) => field("Pss:").unwrap_or(0),
    }
}

#[cfg(target_os = "linux")]
fn all<T>(read: impl Fn(&str) -> Option<T>) -> Vec<(Pid, T)> {
    let own = std::process::id().to_string();
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return vec![];
    };
    processes
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.bytes().all(|b| b.is_ascii_digit()) && *name != own)
        .filter_map(|pid| {
            let environment = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
            let mut variables = environment.split(|&b| b == 0);
            let found = variables.find_map(|it| read(std::str::from_utf8(it).ok()?))?;
            Some((pid, found))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
struct Pid {
    number: String,
    kilobytes: u64,
}

#[cfg(not(target_os = "linux"))]
impl std::fmt::Display for Pid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.number)
    }
}

#[cfg(not(target_os = "linux"))]
fn memory_of(pid: &Pid) -> u64 {
    pid.kilobytes * 1024
}

#[cfg(not(target_os = "linux"))]
fn all<T>(read: impl Fn(&str) -> Option<T>) -> Vec<(Pid, T)> {
    let own = std::process::id().to_string();
    let Ok(output) = Command::new("ps")
        .args(["-Eww", "-o", "pid=,rss=,command="])
        .output()
    else {
        return vec![];
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let number = words.next().filter(|pid| *pid != own)?.to_owned();
            let kilobytes = words.next()?.parse().ok()?;
            let found = words.find_map(&read)?;
            Some((Pid { number, kilobytes }, found))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::until;

    fn memory(thread: ThreadId) -> u64 {
        memory_of_each().remove(&thread).unwrap_or(0)
    }

    async fn has_two(thread: ThreadId) {
        until(async || find(of(&[thread])), |found| found.len() == 2).await;
    }

    #[tokio::test]
    async fn a_threads_memory_is_that_of_everything_it_started() {
        const MANY: u64 = 60_000_000;
        let thread = ThreadId::made_at(1);
        let program = "import time; held = memoryview(bytearray(60_000_000))\n\
                       for at in range(0, 60_000_000, 4096): held[at] = 1\n\
                       time.sleep(60)";
        if Command::new("python3").arg("-V").output().is_err() {
            return;
        }
        let mut command = Command::new("python3");
        command.args(["-c", program]);
        let mut greedy = command.envs(environment(thread, None)).spawn().unwrap();
        let using = until(async || memory(thread), |using| *using >= MANY).await;
        greedy.kill().unwrap();
        greedy.wait().unwrap();
        assert!(using < MANY * 2, "{using}");
        assert_eq!(memory(thread), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_programs_share_and_the_system_can_take_back_isnt_counted() {
        let rollup = "Rss: 900 kB\nPss: 500 kB\nPss_Dirty: 1 kB\nPss_Anon: 300 kB\nPss_File: 180 kB\nPss_Shmem: 20 kB\n";
        assert_eq!(not_given_back(rollup), 320);
        assert_eq!(not_given_back("Rss: 9 kB\nPss: 5 kB\n"), 5);
        assert_eq!(not_given_back(""), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_can_call_itself_anything() {
        let stat = "42 (a) R 7 (b)) S 17 42 42 0";
        assert_eq!(with_its_parent(stat), Some((42, 17)));
        assert_eq!(with_its_parent("42 (gone) Z 17 42 42 0"), None);
        assert_eq!(with_its_parent(""), None);
    }

    #[tokio::test]
    async fn asks_what_starts_meanwhile_to_stop_too() {
        let thread = ThreadId::made_at(1);
        let mut command = Command::new("sh");
        command.args(["-c", "trap 'sleep 600 & exit' TERM; sleep 600 & wait"]);
        let mut late = command.envs(environment(thread, None)).spawn().unwrap();
        has_two(thread).await;
        let reaper = std::thread::spawn(move || late.wait());
        let never_long_enough_to_kill = || Duration::ZERO;
        stop_as_time_passes(never_long_enough_to_kill, GRACE, || find(of(&[thread])));
        reaper.join().unwrap().unwrap();
        assert_eq!(find(of(&[thread])), Vec::<String>::new());
    }

    #[tokio::test]
    async fn stops_what_the_thread_started_and_nothing_else() {
        let start = |thread| {
            let mut command = Command::new("sh");
            command.args(["-c", "trap '' TERM; sleep 60 & wait; sleep 60"]);
            command.envs(environment(thread, Some(1))).spawn().unwrap()
        };
        let grace = Duration::from_millis(500);
        let (ours, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let (mut stubborn, mut untouched) = (start(ours), start(other));
        has_two(ours).await;
        has_two(other).await;
        let reaper = std::thread::spawn(move || stubborn.wait());
        stop_within(grace, || find(of(&[ours])));
        reaper.join().unwrap().unwrap();
        assert_eq!(find(of(&[ours])), Vec::<String>::new());
        assert!(untouched.try_wait().unwrap().is_none());
        stop_within(grace, || find(of(&[other])));
        untouched.wait().unwrap();
    }
}
