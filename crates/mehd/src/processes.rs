#[cfg(not(target_os = "linux"))]
mod mac;

use meh_proto::id::ThreadId;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

#[cfg(not(target_os = "linux"))]
use mac::{all, first_words, memory_of, under};

const MARK: &str = "MEH_THREAD";
const GRACE: Duration = Duration::from_secs(5);
const DYING: Duration = Duration::from_secs(2);

pub type Environment = BTreeMap<String, String>;

pub fn environment(thread: ThreadId, port: Option<u16>) -> Environment {
    let mut vars = Environment::from([(MARK.to_owned(), thread.to_string())]);
    vars.extend(port.map(|port| ("PORT".to_owned(), port.to_string())));
    vars
}

#[cfg(target_os = "linux")]
pub fn started(_leads_a_group: Option<u32>, _environment: &Environment) {}

#[cfg(target_os = "linux")]
pub async fn remember_whose_is_what() {}

#[cfg(not(target_os = "linux"))]
pub use mac::{only_this_one_knows_whose_something_is, started};

#[cfg(not(target_os = "linux"))]
pub async fn remember_whose_is_what() {
    let _ = meh_telemetry::blocking(mac::remember_whose_is_what).await;
}

pub fn stop(thread: ThreadId) {
    stop_all(&[thread]);
}

pub fn stop_all(threads: &[ThreadId]) {
    stop_within(GRACE, || find(of(threads)));
}

pub fn stop_program(thread: ThreadId, is_it: impl Fn(&str) -> bool) {
    let what_it_runs = RefCell::new(BTreeSet::new());
    stop_within(GRACE, || {
        let of_the_thread = all(|variable| of(&[thread])(variable).then_some(()));
        let mut its = what_it_runs.borrow_mut();
        for (pid, ()) in &of_the_thread {
            let pid_of_it = pid.to_string();
            if first_words(pid).iter().any(|word| is_it(word)) {
                its.extend(
                    pid_of_it
                        .parse()
                        .map(|pid| under(&[pid]))
                        .unwrap_or_default(),
                );
                its.insert(pid_of_it);
            }
        }
        let pids = of_the_thread.iter().map(|(pid, ())| pid.to_string());
        pids.filter(|pid| its.contains(pid)).collect()
    });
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
    stop_within(grace, || under(&[std::process::id()]));
}

pub fn stop_what_no_thread_left(grace: Duration) {
    let started_by = std::env::var(MARK).ok().and_then(|own| own.parse().ok());
    let is_a_threads = |variable: &str| {
        let thread = marked(variable)?;
        (Some(thread) != started_by).then_some(())
    };
    stop_within(grace, || {
        let own = under(&[std::process::id()]);
        let left = all(is_a_threads).into_iter();
        let left: Vec<_> = left
            .filter_map(|(pid, ())| pid.to_string().parse().ok())
            .collect();
        let mut stays: BTreeSet<_> = left.iter().map(u32::to_string).collect();
        stays.extend(under(&left));
        own.into_iter().filter(|pid| !stays.contains(pid)).collect()
    });
}

#[cfg(target_os = "linux")]
pub fn only_this_one_knows_whose_something_is() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn under(tops: &[u32]) -> Vec<String> {
    let parents = parents();
    let is_under = |id: &&u32| ancestors(&parents, **id).any(|parent| tops.contains(&parent));
    parents
        .keys()
        .filter(is_under)
        .map(u32::to_string)
        .collect()
}

#[cfg(target_os = "linux")]
fn parents() -> BTreeMap<u32, u32> {
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let stats = processes.filter_map(|it| std::fs::read_to_string(it.path().join("stat")).ok());
    stats.filter_map(|stat| with_its_parent(&stat)).collect()
}

#[cfg(target_os = "linux")]
fn ancestors(parents: &BTreeMap<u32, u32>, id: u32) -> impl Iterator<Item = u32> {
    let and_up = std::iter::successors(parents.get(&id).copied(), |id| parents.get(id).copied());
    and_up.take(parents.len())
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

fn of(threads: &[ThreadId]) -> impl Fn(&str) -> bool {
    |variable| marked(variable).is_some_and(|thread| threads.contains(&thread))
}

fn also_what_started_while_it_looked(find: impl Fn() -> Vec<String>) -> Vec<String> {
    let found = find();
    if found.is_empty() { find() } else { found }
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
    let (mut asked, mut has_insisted) = (BTreeSet::new(), false);
    loop {
        let found = also_what_started_while_it_looked(&find);
        let waited = waited();
        if found.is_empty() || (has_insisted && waited >= grace + DYING) {
            return;
        }
        let insists = waited >= grace;
        has_insisted |= insists;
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

const PROGRAM_AND_SCRIPT: usize = 2;

#[cfg(target_os = "linux")]
fn first_words(pid: &Pid) -> Vec<String> {
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let words = line.split(|&b| b == 0).take(PROGRAM_AND_SCRIPT);
    words
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect()
}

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
fn all<T: Copy>(read: impl Fn(&str) -> Option<T>) -> Vec<(Pid, T)> {
    let own = std::process::id();
    let parents = parents();
    let others = parents.keys().filter(|id| **id != own);
    let says: BTreeMap<_, _> = others
        .filter_map(|id| Some((*id, said_by(*id, &read)?)))
        .collect();
    let whose = |id: u32| {
        let and_up = std::iter::once(id).chain(ancestors(&parents, id));
        let mut each = and_up.take_while(|id| *id != own);
        each.find_map(|id| match says.get(&id)? {
            Says::Nothing => None,
            Says::AnotherThread => Some(None),
            Says::This(found) => Some(Some(*found)),
        })?
    };
    let found = says.keys().map(|id| Some((id.to_string(), whose(*id)?)));
    found.flatten().collect()
}

#[cfg(target_os = "linux")]
enum Says<T> {
    Nothing,
    AnotherThread,
    This(T),
}

#[cfg(target_os = "linux")]
fn said_by<T>(id: u32, read: impl Fn(&str) -> Option<T>) -> Option<Says<T>> {
    let environment = std::fs::read(format!("/proc/{id}/environ")).ok()?;
    let variables = environment.split(|&b| b == 0);
    let variables = variables.filter_map(|it| std::str::from_utf8(it).ok());
    if let Some(found) = variables.clone().find_map(read) {
        return Some(Says::This(found));
    }
    let is_marked = variables.into_iter().any(|it| marked(it).is_some());
    Some(if is_marked {
        Says::AnotherThread
    } else {
        Says::Nothing
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::until;
    use std::{cell::Cell, os::unix::process::CommandExt, path::Path, process::Child};

    fn start(thread: ThreadId, script: &str) -> Child {
        let environment = environment(thread, Some(1));
        let mut command = Command::new("sh");
        command.args(["-c", script]).envs(&environment);
        let child = command.process_group(0).spawn().unwrap();
        started(Some(child.id()), &environment);
        child
    }

    fn after_asking_once(then: Duration) -> impl Fn() -> Duration {
        let has_asked = Cell::new(false);
        move || match has_asked.replace(true) {
            true => then,
            false => Duration::ZERO,
        }
    }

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

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_lost_its_mark_belongs_to_what_started_it() {
        let folder = meh_testing::Folder::new();
        let started = folder.join("started");
        let (ours, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let path = started.display();
        let script = format!(
            "env -i sleep 600 & echo $! >> {path}
             MEH_THREAD={other} sleep 600 & echo $! >> {path}; wait"
        );
        let mut server = start(ours, &script);
        has_two(ours).await;
        until(async || find(of(&[other])), |found| found.len() == 1).await;
        let text = std::fs::read_to_string(&started).unwrap();
        let [unmarked, others] = text.lines().collect::<Vec<_>>()[..] else {
            panic!("{text}");
        };
        let its = BTreeSet::from_iter(find(of(&[ours])));
        assert_eq!(its, [server.id().to_string(), unmarked.to_owned()].into());
        assert_eq!(find(of(&[other])), [others]);
        let reaper = std::thread::spawn(move || server.wait());
        stop_all(&[ours, other]);
        reaper.join().unwrap().unwrap();
    }

    #[tokio::test]
    async fn asks_what_starts_meanwhile_to_stop_too() {
        let thread = ThreadId::made_at(1);
        let folder = meh_testing::Folder::new();
        let ready = folder.join("ready");
        let late = "trap 'trap - TERM; sleep 600 & exit' TERM";
        let script = format!("sleep 600 & {late}; : > '{}'; wait", ready.display());
        let mut late = start(thread, &script);
        until(async || ready.exists(), |is_ready| *is_ready).await;
        let reaper = std::thread::spawn(move || late.wait());
        let never_long_enough_to_kill = || Duration::ZERO;
        stop_as_time_passes(never_long_enough_to_kill, GRACE, || find(of(&[thread])));
        reaper.join().unwrap().unwrap();
        assert_eq!(find(of(&[thread])), Vec::<String>::new());
    }

    #[tokio::test]
    async fn stops_an_agent_with_what_it_runs_and_not_what_it_left_running() {
        let folder = meh_testing::Folder::new();
        let [agent, left, ready] = ["agent", "left", "ready"].map(|name| folder.join(name));
        std::os::unix::fs::symlink("/bin/sh", &agent).unwrap();
        let script = "(sleep 60 & echo $! > left); sleep 60 & touch ready; wait";
        let thread = ThreadId::made_at(1);
        let environment = environment(thread, None);
        let mut command = Command::new(&agent);
        command.args(["-c", script]).envs(&environment);
        command.current_dir(&*folder);
        let mut runs = command.process_group(0).spawn().unwrap();
        started(Some(runs.id()), &environment);
        until(async || ready.exists(), |is_ready| *is_ready).await;
        let reaper = std::thread::spawn(move || runs.wait());
        stop_program(thread, |program| Path::new(program) == agent);
        reaper.join().unwrap().unwrap();
        let left = std::fs::read_to_string(left).unwrap();
        assert_eq!(find(of(&[thread])), [left.trim()]);
        stop(thread);
    }

    #[tokio::test]
    async fn stops_a_threads_agent_and_not_what_started_it() {
        let folder = meh_testing::Folder::new();
        let agent = folder.join("agent");
        std::os::unix::fs::symlink("/bin/sleep", &agent).unwrap();
        let script = format!("{} 60 & exec sleep 60", agent.display());
        let (ours, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let (mut server, mut untouched) = (start(ours, &script), start(other, &script));
        has_two(ours).await;
        has_two(other).await;
        stop_program(ours, |program| Path::new(program) == agent);
        assert_eq!(find(of(&[ours])), [server.id().to_string()]);
        assert_eq!(find(of(&[other])).len(), 2);
        stop_within(Duration::from_millis(500), || find(of(&[ours, other])));
        server.wait().unwrap();
        untouched.wait().unwrap();
    }

    #[tokio::test]
    async fn one_that_started_while_it_looked_is_stopped_too() {
        let thread = ThreadId::made_at(1);
        let mut missed = start(thread, "sleep 600 & wait");
        has_two(thread).await;
        let looks = std::cell::Cell::new(0);
        let misses_it_at_first = || {
            looks.set(looks.get() + 1);
            match looks.get() {
                1 => vec![],
                _ => find(of(&[thread])),
            }
        };
        let reaper = std::thread::spawn(move || missed.wait());
        stop_within(GRACE, misses_it_at_first);
        assert_eq!(find(of(&[thread])), Vec::<String>::new());
        reaper.join().unwrap().unwrap();
    }

    #[tokio::test]
    async fn stops_what_the_thread_started_and_nothing_else() {
        let insists = "trap '' TERM; sleep 600 & wait; sleep 600";
        let (ours, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let (mut stubborn, mut untouched) = (start(ours, insists), start(other, insists));
        has_two(ours).await;
        has_two(other).await;
        let reaper = std::thread::spawn(move || stubborn.wait());
        stop_as_time_passes(after_asking_once(GRACE), GRACE, || find(of(&[ours])));
        reaper.join().unwrap().unwrap();
        assert_eq!(find(of(&[ours])), Vec::<String>::new());
        assert!(untouched.try_wait().unwrap().is_none());
        let reaper = std::thread::spawn(move || untouched.wait());
        stop_as_time_passes(after_asking_once(GRACE), GRACE, || find(of(&[other])));
        reaper.join().unwrap().unwrap();
    }

    #[tokio::test]
    async fn insists_even_if_looking_took_longer_than_it_would_wait() {
        let thread = ThreadId::made_at(1);
        let mut stubborn = start(thread, "trap '' TERM; sleep 600 & wait; sleep 600");
        has_two(thread).await;
        let too_late = after_asking_once(GRACE + DYING);
        stop_as_time_passes(too_late, GRACE, || find(of(&[thread])));
        stubborn.wait().unwrap();
    }
}
