#[cfg(not(target_os = "linux"))]
mod mac;
mod orphans;
mod ports;

pub use orphans::{left_running, stop_left};
#[cfg(target_os = "linux")]
pub use ports::is_served_beside;
use ports::listening_on;

use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    process::Command,
    sync::Mutex,
    thread::sleep,
    time::{Duration, Instant},
};

#[cfg(not(target_os = "linux"))]
use mac::{all, first_words, memory_of, parents_and_groups, spent_by, under, words_of};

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

#[cfg(target_os = "linux")]
pub fn only_one_thread_runs_here() {}

#[cfg(not(target_os = "linux"))]
pub use mac::{only_one_thread_runs_here, only_this_one_knows_whose_something_is, started};

#[cfg(not(target_os = "linux"))]
pub async fn remember_whose_is_what() {
    let _ = meh_telemetry::blocking(mac::remember_whose_is_what).await;
}

pub fn stop_all(threads: &[ThreadId]) -> bool {
    stop_within(GRACE, || find(of(threads)))
}

pub fn stop_program(thread: ThreadId, is_it: impl Fn(&str) -> bool) -> bool {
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
    })
}

pub fn stop_server(thread: ThreadId, port: u16) -> bool {
    let what_serves = RefCell::new(BTreeSet::new());
    stop_within(GRACE, || {
        let of_the_thread = find(of(&[thread]));
        let mut its = what_serves.borrow_mut();
        for pid in listening_on(port, &of_the_thread) {
            its.extend(what_runs_with(&pid, &of_the_thread));
        }
        let is_one = |pid: &String| its.contains(pid);
        of_the_thread.into_iter().filter(is_one).collect()
    })
}

fn what_runs_with(pid: &str, of_the_thread: &[String]) -> Vec<String> {
    let mut its = pid.parse().map(|pid| under(&[pid])).unwrap_or_default();
    its.push(pid.to_owned());
    if let Some(group) = group_of(pid).filter(|group| !did_meh_start(*group, of_the_thread)) {
        let is_in_it = |pid: &&String| group_of(pid) == Some(group);
        its.extend(of_the_thread.iter().filter(is_in_it).cloned());
    }
    its
}

#[cfg(all(any(test, feature = "test"), target_os = "linux"))]
pub fn is_there_under(top: u32) -> bool {
    !under(&[top]).is_empty()
}

pub fn runs_something_besides(
    leads_a_group: u32,
    is_its_helper: impl Fn(&[String]) -> bool,
) -> bool {
    let all = parents_and_groups();
    let is_helper = |id: u32| is_its_helper(&words_of(id));
    let mut others = what_runs_besides(leads_a_group, &all, is_helper);
    others.next().is_some()
}

fn what_runs_besides(
    top: u32,
    all: &BTreeMap<u32, ParentAndGroup>,
    is_helper: impl Fn(u32) -> bool,
) -> impl Iterator<Item = u32> {
    let up_to_it = move |id: u32| {
        let parent = move |id: &u32| all.get(id).map(|(parent, _)| *parent);
        let and_up = std::iter::successors(Some(id), parent).take(all.len());
        and_up.take_while(move |up| *up != top)
    };
    let is_under =
        move |id: u32| up_to_it(id).any(|up| all.get(&up).is_some_and(|its| its.0 == top));
    let its = all
        .iter()
        .filter(move |(id, (_, group))| **id != top && (*group == top || is_under(**id)));
    its.map(|(id, _)| *id)
        .filter(move |id| !up_to_it(*id).any(&is_helper))
}

fn did_meh_start(leader: u32, of_the_thread: &[String]) -> bool {
    let is_the_threads = |id: u32| of_the_thread.contains(&id.to_string());
    let its_parent = parents().get(&leader).copied();
    is_the_threads(leader) && !its_parent.is_some_and(is_the_threads)
}

fn group_of(pid: &str) -> Option<u32> {
    let pid = rustix::process::Pid::from_raw(pid.parse().ok()?)?;
    let group = rustix::process::getpgid(Some(pid)).ok()?;
    Some(group.as_raw_pid().cast_unsigned())
}

#[cfg(target_os = "linux")]
pub fn stop_what_this_one_started_with(_variable: &str, grace: Duration) {
    stop_what_this_one_started(grace);
}

#[cfg(not(target_os = "linux"))]
pub fn stop_what_this_one_started_with(variable: &str, grace: Duration) {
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
    let (mut under, mut next) = (BTreeSet::new(), tops.to_vec());
    while let Some(id) = next.pop() {
        next.extend(
            children_of(id)
                .into_iter()
                .filter(|child| under.insert(*child)),
        );
    }
    let stat = |id: &u32| std::fs::read_to_string(format!("/proc/{id}/stat")).ok();
    let is_there =
        |id: &u32| stat(id).is_some_and(|stat| with_its_parent_and_group(&stat).is_some());
    under
        .iter()
        .filter(|id| is_there(id))
        .map(u32::to_string)
        .collect()
}

#[cfg(target_os = "linux")]
fn children_of(id: u32) -> Vec<u32> {
    let threads = std::fs::read_dir(format!("/proc/{id}/task"))
        .into_iter()
        .flatten()
        .flatten();
    let each = threads.filter_map(|it| std::fs::read_to_string(it.path().join("children")).ok());
    let ids = each.flat_map(|ids| {
        ids.split(' ')
            .filter_map(|id| id.parse().ok())
            .collect::<Vec<_>>()
    });
    ids.collect()
}

type ParentAndGroup = (u32, u32);

#[cfg(target_os = "linux")]
fn parents_and_groups() -> BTreeMap<u32, ParentAndGroup> {
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let stats = processes.filter_map(|it| std::fs::read_to_string(it.path().join("stat")).ok());
    stats
        .filter_map(|stat| with_its_parent_and_group(&stat))
        .collect()
}

fn parents() -> BTreeMap<u32, u32> {
    let all = parents_and_groups().into_iter();
    all.map(|(id, (parent, _))| (id, parent)).collect()
}

fn ancestors(parents: &BTreeMap<u32, u32>, id: u32) -> impl Iterator<Item = u32> {
    let and_up = std::iter::successors(parents.get(&id).copied(), |id| parents.get(id).copied());
    and_up.take(parents.len())
}

#[cfg(target_os = "linux")]
fn with_its_parent_and_group(stat: &str) -> Option<(u32, ParentAndGroup)> {
    let (pid, _) = stat.split_once(" (")?;
    let (_, after_its_name) = stat.rsplit_once(") ")?;
    let mut fields = after_its_name.split(' ');
    let has_ended = fields.next()? == "Z";
    let mut number = || fields.next()?.parse().ok();
    let its = (number()?, number()?);
    (!has_ended).then_some((pid.parse().ok()?, its))
}

fn of(threads: &[ThreadId]) -> impl Fn(&str) -> bool {
    |variable| marked(variable).is_some_and(|thread| threads.contains(&thread))
}

fn also_what_started_while_it_looked(find: impl Fn() -> Vec<String>) -> Vec<String> {
    let found = find();
    if found.is_empty() { find() } else { found }
}

type Asked = BTreeMap<u32, u32>;

fn still_there(asked: &Asked) -> Vec<String> {
    if asked.is_empty() {
        return vec![];
    }
    let now = parents_and_groups();
    let is_the_same = |(id, group): &(&u32, &u32)| now.get(id).is_some_and(|its| its.1 == **group);
    let still = asked.iter().filter(is_the_same);
    still.map(|(id, _)| id.to_string()).collect()
}

fn stop_within(grace: Duration, find: impl Fn() -> Vec<String>) -> bool {
    let started = Instant::now();
    stop_as_time_passes(|| started.elapsed(), grace, find)
}

fn stop_as_time_passes(
    waited: impl Fn() -> Duration,
    grace: Duration,
    find: impl Fn() -> Vec<String>,
) -> bool {
    let (mut asked, mut has_insisted) = (Asked::new(), false);
    loop {
        let mut found = BTreeSet::from_iter(also_what_started_while_it_looked(&find));
        found.extend(still_there(&asked));
        let waited = waited();
        if found.is_empty() {
            return true;
        }
        if has_insisted && waited >= grace + DYING {
            return false;
        }
        let insists = waited >= grace;
        has_insisted |= insists;
        let signal = if insists { "-KILL" } else { "-TERM" };
        let was_asked = |pid: &String| pid.parse().is_ok_and(|id| asked.contains_key(&id));
        let is_next = |pid: &&String| insists || !was_asked(pid);
        let next: Vec<_> = found.iter().filter(is_next).cloned().collect();
        if !next.is_empty() {
            let ids = next
                .iter()
                .filter_map(|pid| Some((pid.parse().ok()?, group_of(pid)?)));
            asked.extend(ids);
            let mut kill = Command::new("kill");
            let _ = kill.arg(signal).arg("--").args(&next).output();
        }
        sleep(Duration::from_millis(50));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uses {
    pub memory: BTreeMap<ThreadId, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<BTreeMap<ThreadId, u8>>,
}

impl Uses {
    pub fn keep_only(&mut self, stays: impl Fn(ThreadId) -> bool) {
        self.memory.retain(|thread, _| stays(*thread));
        if let Some(cpu) = &mut self.cpu {
            cpu.retain(|thread, _| stays(*thread));
        }
    }

    pub fn all_memory(&self) -> u64 {
        self.memory.values().sum()
    }

    pub fn all_cpu(&self) -> Option<u8> {
        let each = self.cpu.as_ref()?.values().copied().map(u32::from);
        Some(each.sum::<u32>().min(100) as u8)
    }

    pub fn or_what_another_saw(&mut self, other: Self) {
        for (thread, bytes) in other.memory {
            let known = self.memory.entry(thread).or_default();
            *known = bytes.max(*known);
        }
        for (thread, percent) in other.cpu.iter().flatten() {
            let cpu = self.cpu.get_or_insert_default();
            let known = cpu.entry(*thread).or_default();
            *known = (*percent).max(*known);
        }
        if other.cpu.is_some() {
            self.cpu.get_or_insert_default();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Spent {
    itself: Duration,
    with_what_it_ran: Duration,
}

struct Reading {
    at: Instant,
    each: BTreeMap<String, (ThreadId, Spent)>,
}

static LAST_READING: Mutex<Option<Reading>> = Mutex::new(None);

impl Reading {
    fn cpu_since(&self, before: &Self, cores: usize) -> BTreeMap<ThreadId, u8> {
        let mut itself = BTreeMap::<ThreadId, Duration>::new();
        let mut in_all = BTreeMap::<ThreadId, [Duration; 2]>::new();
        for (pid, (thread, spent)) in &self.each {
            let had = before.each.get(pid).map_or_else(Spent::default, |it| it.1);
            *itself.entry(*thread).or_default() += spent.itself.saturating_sub(had.itself);
            in_all.entry(*thread).or_default()[1] += spent.with_what_it_ran;
        }
        for (thread, spent) in before.each.values() {
            in_all.entry(*thread).or_default()[0] += spent.with_what_it_ran;
        }
        let could = self.at.saturating_duration_since(before.at).as_secs_f64() * cores as f64;
        let percent = |(thread, itself): (ThreadId, Duration)| {
            let [had, has] = in_all[&thread];
            let spent = itself.max(has.saturating_sub(had)).as_secs_f64();
            let percent = if could > 0. { spent / could * 100. } else { 0. };
            (thread, percent.round().min(100.) as u8)
        };
        itself.into_iter().map(percent).collect()
    }
}

pub fn used_by_each() -> Uses {
    let mut memory = BTreeMap::new();
    let mut each = BTreeMap::new();
    for (pid, thread) in all(marked) {
        *memory.entry(thread).or_default() += memory_of(&pid);
        each.insert(pid.to_string(), (thread, spent_by(&pid)));
    }
    let at = Instant::now();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let now = Reading { at, each };
    let mut last = LAST_READING.lock().unwrap();
    let cpu = last.as_ref().map(|before| now.cpu_since(before, cores));
    *last = Some(now);
    Uses { memory, cpu }
}

fn find(is_theirs: impl Fn(&str) -> bool) -> Vec<String> {
    let theirs = all(|variable| is_theirs(variable).then_some(()));
    theirs.iter().map(|(pid, ())| pid.to_string()).collect()
}

fn marked(variable: &str) -> Option<ThreadId> {
    variable.strip_prefix(MARK)?.strip_prefix('=')?.parse().ok()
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
fn words_of(id: u32) -> Vec<String> {
    first_words(&id.to_string())
}

#[cfg(target_os = "linux")]
fn memory_of(pid: &Pid) -> u64 {
    let read = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup"));
    not_given_back(&read.unwrap_or_default()) * 1024
}

#[cfg(target_os = "linux")]
fn spent_by(pid: &Pid) -> Spent {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
    spent_in(&stat.unwrap_or_default()).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn spent_in(stat: &str) -> Option<Spent> {
    const FIRST_TIME: usize = 11;
    let (_, after_its_name) = stat.rsplit_once(") ")?;
    let times = after_its_name.split(' ').skip(FIRST_TIME).take(4);
    let ticks: Vec<u64> = times.map_while(|it| it.parse().ok()).collect();
    let [user, system, user_of_others, system_of_others] = ticks[..] else {
        return None;
    };
    let a_second = rustix::param::clock_ticks_per_second().max(1);
    let time = |ticks: u64| Duration::from_millis(ticks * 1000 / a_second);
    Some(Spent {
        itself: time(user + system),
        with_what_it_ran: time(user + system + user_of_others + system_of_others),
    })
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
        used_by_each().memory.remove(&thread).unwrap_or(0)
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
        meh_testing::require(meh_testing::Requirement::Program("python3"));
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

    #[test]
    fn a_threads_cpu_is_what_its_programs_spent_since_the_last_reading() {
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let start = Instant::now();
        let seconds = Duration::from_secs;
        let reading = |at, each: &[(&str, ThreadId, u64, u64)]| Reading {
            at: start + seconds(at),
            each: each
                .iter()
                .map(|(pid, thread, itself, in_all)| {
                    let spent = Spent {
                        itself: seconds(*itself),
                        with_what_it_ran: seconds(*in_all),
                    };
                    ((*pid).to_owned(), (*thread, spent))
                })
                .collect(),
        };
        let before = reading(0, &[("1", one, 100, 100), ("2", one, 30, 30)]);
        let goes_on = reading(60, &[("1", one, 160, 160), ("2", one, 90, 90)]);
        assert_eq!(goes_on.cpu_since(&before, 4), [(one, 50)].into());
        let has_ended = reading(60, &[("1", one, 100, 190)]);
        assert_eq!(has_ended.cpu_since(&before, 4), [(one, 25)].into());
        let left_nothing = reading(60, &[("1", one, 100, 100), ("3", one, 24, 24)]);
        assert_eq!(left_nothing.cpu_since(&before, 4), [(one, 10)].into());
        let began = reading(60, &[("9", other, 120, 120)]);
        assert_eq!(began.cpu_since(&before, 4), [(other, 50)].into());
        let too_much = reading(60, &[("9", other, 900, 900)]);
        assert_eq!(too_much.cpu_since(&before, 4), [(other, 100)].into());
        assert_eq!(before.cpu_since(&before, 4), [(one, 0)].into());
    }

    #[tokio::test]
    async fn what_a_thread_runs_counts_as_its_cpu() {
        let thread = ThreadId::made_at(1);
        assert_eq!(used_by_each().cpu, None, "there's nothing to compare with");
        let mut busy = start(thread, "while :; do :; done");
        let spent = async || {
            let its = all(marked)
                .into_iter()
                .filter(|(_, whose)| *whose == thread);
            its.map(|(pid, _)| spent_by(&pid).itself).sum::<Duration>()
        };
        until(spent, |spent| *spent >= Duration::from_millis(50)).await;
        assert!(used_by_each().cpu.unwrap().contains_key(&thread));
        busy.kill().unwrap();
        busy.wait().unwrap();
    }

    #[test]
    fn what_two_runners_saw_isnt_counted_twice() {
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let mut uses = Uses {
            memory: [(one, 5)].into(),
            cpu: None,
        };
        uses.or_what_another_saw(Uses {
            memory: [(one, 7), (other, 1)].into(),
            cpu: Some([(one, 3)].into()),
        });
        uses.or_what_another_saw(Uses {
            memory: [(one, 6)].into(),
            cpu: Some([(one, 2), (other, 4)].into()),
        });
        let all = Uses {
            memory: [(one, 7), (other, 1)].into(),
            cpu: Some([(one, 3), (other, 4)].into()),
        };
        assert_eq!(uses, all);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_a_process_spent_includes_what_it_waited_for() {
        let stat = "42 (a) b) S 17 42 42 0 -1 4194304 9 9 0 0 100 50 300 50 20 0 1 0";
        let spent = spent_in(stat).unwrap();
        assert_eq!(spent.with_what_it_ran, spent.itself.saturating_mul(10) / 3);
        assert_eq!(spent_in("42 (gone) Z 17"), None);
        assert_eq!(spent_in(""), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_can_call_itself_anything() {
        let stat = "42 (a) R 7 (b)) S 17 42 42 0";
        assert_eq!(with_its_parent_and_group(stat), Some((42, (17, 42))));
        assert_eq!(with_its_parent_and_group("42 (gone) Z 17 42 42 0"), None);
        assert_eq!(with_its_parent_and_group(""), None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn under_one_is_all_it_started_and_none_that_ended() {
        let folder = meh_testing::TestDir::new();
        let ended = folder.join("ended");
        let script = format!(
            "(until grep -q sleep /proc/$$/comm; do sleep 0.01; done) & echo $! > '{}'; \
             sh -c 'sleep 600 & wait' & exec sleep 600",
            ended.display()
        );
        let thread = ThreadId::made_at(1);
        let mut top = start(thread, &script);
        let nobody_waited_for_it = |stat: &String| stat.contains(") Z ");
        let stat = async || {
            let ended = std::fs::read_to_string(&ended).unwrap_or_default();
            std::fs::read_to_string(format!("/proc/{}/stat", ended.trim())).unwrap_or_default()
        };
        until(stat, nobody_waited_for_it).await;
        let found = until(async || under(&[top.id()]), |found| found.len() == 2).await;
        let ended = std::fs::read_to_string(&ended).unwrap();
        assert!(!found.contains(&ended.trim().to_owned()));
        assert!(!found.contains(&top.id().to_string()));
        assert_eq!(under(&[top.id(), top.id()]), found);
        top.kill().unwrap();
        top.wait().unwrap();
        stop_all(&[thread]);
    }

    #[test]
    fn what_an_agent_left_running_isnt_its_helper() {
        const AGENT: u32 = 20;
        let quiet = [
            (10, (1, 10)),
            (AGENT, (10, AGENT)),
            (21, (AGENT, AGENT)),
            (22, (21, 22)),
            (30, (10, 30)),
            (31, (30, 30)),
        ];
        let besides = |more: &[(u32, ParentAndGroup)]| -> Vec<u32> {
            let all = quiet.iter().chain(more).copied().collect();
            what_runs_besides(AGENT, &all, |id| id == 21).collect()
        };
        assert_eq!(besides(&[]), [0; 0]);
        assert_eq!(besides(&[(23, (AGENT, 23)), (24, (23, 23))]), [23, 24]);
        assert_eq!(besides(&[(25, (1, AGENT))]), [25], "it lost its parent");
    }

    #[tokio::test]
    async fn an_agent_with_only_its_helpers_runs_nothing_else() {
        let runs = |script: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", script]).process_group(0);
            command.spawn().unwrap()
        };
        let is_helper = |words: &[String]| words.iter().any(|word| word == "sleep");
        for (script, runs_more) in [
            ("sleep 600 & sleep 600 & wait", false),
            ("sleep 600 & tail -f /dev/null & wait", true),
            ("(tail -f /dev/null &); exec sleep 600", true),
        ] {
            let mut agent = runs(script);
            let id = agent.id();
            until(
                async || under(&[id]).len(),
                |found| *found > 0 || script.contains("exec"),
            )
            .await;
            until(
                async || runs_something_besides(id, is_helper),
                |more| *more == runs_more,
            )
            .await;
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{id}")])
                .output();
            agent.wait().unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_lost_its_mark_belongs_to_what_started_it() {
        let folder = meh_testing::TestDir::new();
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
        let folder = meh_testing::TestDir::new();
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
        let folder = meh_testing::TestDir::new();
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
        let is_agent = |program: &String| Path::new(program) == agent;
        let not_yet_programs_of_their_own = || {
            let its = all(|variable| of(&[thread])(variable).then_some(()));
            let copies = its
                .iter()
                .filter(|(pid, ())| first_words(pid).iter().any(is_agent));
            copies.count() - 1
        };
        until(
            async || ready.exists() && not_yet_programs_of_their_own() == 0,
            |is_ready| *is_ready,
        )
        .await;
        let reaper = std::thread::spawn(move || runs.wait());
        stop_program(thread, |program| Path::new(program) == agent);
        reaper.join().unwrap().unwrap();
        let left = std::fs::read_to_string(left).unwrap();
        assert_eq!(find(of(&[thread])), [left.trim()]);
        stop_all(&[thread]);
    }

    #[tokio::test]
    async fn stops_a_threads_agent_and_not_what_started_it() {
        let folder = meh_testing::TestDir::new();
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

    const SERVER: &str = "import socket, sys, time\n\
                          it = socket.create_server((\"127.0.0.1\", 0))\n\
                          open(sys.argv[1], \"w\").write(str(it.getsockname()[1]))\n\
                          time.sleep(600)";

    async fn port_in(file: &Path) -> u16 {
        let read = async || std::fs::read_to_string(file).unwrap_or_default();
        let port = until(read, |port| !port.is_empty()).await;
        port.parse().unwrap()
    }

    #[tokio::test]
    async fn stops_a_server_with_what_watches_it_and_no_other() {
        meh_testing::require(meh_testing::Requirement::Program("python3"));
        let folder = meh_testing::TestDir::new();
        let [program, one, other] = ["server.py", "one", "other"].map(|name| folder.join(name));
        std::fs::write(&program, SERVER).unwrap();
        let serve = |port: &Path| format!("python3 '{}' '{}'", program.display(), port.display());
        let leads =
            "import os, sys; os.setpgid(0, 0); os.execvp(\"sh\", [\"sh\", \"-c\", sys.argv[1]])";
        let script = format!(
            "python3 -c '{leads}' \"while :; do {}; sleep 0.1; done\" & {} & wait",
            serve(&one),
            serve(&other)
        );
        let thread = ThreadId::made_at(1);
        let mut agent = start(thread, &script);
        let (one, other) = (port_in(&one).await, port_in(&other).await);
        stop_server(ThreadId::made_at(2), one);
        assert_eq!(listening_on(one, &find(of(&[thread]))).len(), 1);
        stop_server(thread, one);
        let left = BTreeSet::from_iter(find(of(&[thread])));
        let served = listening_on(other, &find(of(&[thread])));
        assert_eq!(served.len(), 1);
        assert_eq!(left, [agent.id().to_string(), served[0].clone()].into());
        let reaper = std::thread::spawn(move || agent.wait());
        stop_all(&[thread]);
        reaper.join().unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_server_in_its_agents_group_stops_without_the_agent() {
        meh_testing::require(meh_testing::Requirement::Program("python3"));
        let folder = meh_testing::TestDir::new();
        let [program, port] = ["server.py", "port"].map(|name| folder.join(name));
        std::fs::write(&program, SERVER).unwrap();
        let (program, says) = (program.display(), port.display());
        let thread = ThreadId::made_at(1);
        let script = format!("python3 '{program}' '{says}' & wait; exec sleep 600");
        let mut agent = start(thread, &script);
        stop_server(thread, port_in(&port).await);
        assert_eq!(find(of(&[thread])), [agent.id().to_string()]);
        agent.kill().unwrap();
        agent.wait().unwrap();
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
    async fn insists_on_what_only_its_parent_led_to_once_that_has_gone() {
        let folder = meh_testing::TestDir::new();
        let left = folder.join("left");
        let script = format!(
            "env -u {MARK} sh -c 'trap \"\" TERM; echo $$ > \"{}\"; while :; do sleep 0.1; done' & wait",
            left.display()
        );
        let thread = ThreadId::made_at(1);
        let mut parent = start(thread, &script);
        let read = async || std::fs::read_to_string(&left).unwrap_or_default();
        let left = until(read, |pid| pid.ends_with('\n')).await;
        let reaper = std::thread::spawn(move || parent.wait());
        stop_within(Duration::from_millis(500), || find(of(&[thread])));
        reaper.join().unwrap().unwrap();
        let left = left.trim().parse().unwrap();
        assert!(!parents_and_groups().contains_key(&left));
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

    #[test]
    fn a_sweep_that_leaves_something_says_so() {
        let at_deadline = || GRACE + DYING;
        let survives = || vec!["99999999".to_owned()];
        assert!(!stop_as_time_passes(at_deadline, GRACE, survives));
        assert!(stop_as_time_passes(at_deadline, GRACE, Vec::new));
    }
}
