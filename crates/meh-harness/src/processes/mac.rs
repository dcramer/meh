use super::{Environment, PROGRAM_AND_SCRIPT, ParentAndGroup, Spent, marked};
use rustix::process::{Pid as Id, getpgid, getpgrp, getuid};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use sysinfo::{Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

const LAUNCHD: u32 = 1;
const OURS: &str = "MEH_";

type Marks = Arc<[String]>;
type Groups = BTreeMap<u32, Marks>;
type Everything = BTreeMap<u32, Seen>;

static GROUPS: Mutex<Groups> = Mutex::new(Groups::new());
static THREAD_OF_THE_ROOM: OnceLock<Mutex<Option<Marks>>> = OnceLock::new();

#[derive(Clone)]
enum Tells {
    Marks(Marks),
    Nothing,
}

#[derive(Clone)]
struct Seen {
    parent: u32,
    group: u32,
    tells: Tells,
    memory: u64,
    spent: Duration,
    first_words: Vec<String>,
}

#[derive(Clone, Copy)]
struct Own<'a> {
    id: u32,
    group: u32,
    has_orphans_of: Option<&'a Marks>,
}

impl<'a> Own<'a> {
    fn now(has_orphans_of: Option<&'a Marks>) -> Self {
        Self {
            has_orphans_of,
            id: std::process::id(),
            group: getpgrp().as_raw_pid().cast_unsigned(),
        }
    }
}

pub struct Pid {
    number: u32,
    memory: u64,
    spent: Duration,
    first_words: Vec<String>,
}

impl fmt::Display for Pid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.number.fmt(f)
    }
}

pub fn memory_of(pid: &Pid) -> u64 {
    pid.memory
}

pub fn spent_by(pid: &Pid) -> Spent {
    Spent {
        itself: pid.spent,
        with_what_it_ran: pid.spent,
    }
}

pub fn first_words(pid: &Pid) -> Vec<String> {
    pid.first_words.clone()
}

pub fn started(leads_a_group: Option<u32>, environment: &Environment) {
    let variables = environment.iter().map(|(name, is)| format!("{name}={is}"));
    let marks = marks(variables);
    if let Some(room) = THREAD_OF_THE_ROOM.get()
        && marks.iter().any(|mark| marked(mark).is_some())
    {
        *room.lock().unwrap() = Some(marks.clone());
    }
    if let Some(group) = leads_a_group {
        GROUPS.lock().unwrap().insert(group, marks);
    }
}

pub fn only_one_thread_runs_here() {
    THREAD_OF_THE_ROOM.get_or_init(Mutex::default);
}

fn thread_of_the_room() -> Option<Marks> {
    THREAD_OF_THE_ROOM.get()?.lock().unwrap().clone()
}

pub fn remember_whose_is_what() {
    marks_of_each();
}

pub fn all<T>(read: impl Fn(&str) -> Option<T>) -> Vec<(Pid, T)> {
    let each = marks_of_each().into_iter();
    each.filter_map(|(pid, marks)| Some((pid, marks.iter().find_map(|mark| read(mark))?)))
        .collect()
}

pub fn parents_and_groups() -> BTreeMap<u32, ParentAndGroup> {
    let everything = everything().into_iter();
    everything
        .map(|(id, its)| (id, (its.parent, its.group)))
        .collect()
}

pub fn parents() -> BTreeMap<u32, u32> {
    let everything = everything().into_iter();
    everything.map(|(id, its)| (id, its.parent)).collect()
}

pub fn words_of(id: u32) -> Vec<String> {
    let Ok(mut system) = System::new() else {
        return vec![];
    };
    let pid = sysinfo::Pid::from_u32(id);
    let what = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what);
    system.process(pid).map(words_in).unwrap_or_default()
}

fn words_in(process: &Process) -> Vec<String> {
    let words = process.cmd().iter().take(PROGRAM_AND_SCRIPT);
    words
        .map(|word| word.to_string_lossy().into_owned())
        .collect()
}

pub fn under(tops: &[u32]) -> Vec<String> {
    let everything = everything();
    let is_under = |id: &&u32| ancestors(&everything, **id).any(|its| tops.contains(&its.parent));
    let found = everything.keys().filter(is_under);
    found.map(u32::to_string).collect()
}

pub fn only_this_one_knows_whose_something_is() -> bool {
    let orphans = thread_of_the_room();
    let own = Own::now(orphans.as_ref());
    has_to_be_told_whose(everything(), &mut GROUPS.lock().unwrap(), own)
}

fn has_to_be_told_whose(mut everything: Everything, groups: &mut Groups, own: Own) -> bool {
    let known = whose_is_what(&everything, groups, own);
    everything.remove(&own.id);
    for its in everything.values_mut().filter(|its| its.parent == own.id) {
        its.parent = LAUNCHD;
    }
    let another = Own {
        id: 0,
        group: 0,
        has_orphans_of: None,
    };
    let seen_by_another = whose_is_what(&everything, &mut Groups::new(), another);
    let thread = |marks: &Marks| marks.iter().find_map(|mark| marked(mark));
    known.iter().any(|(id, marks)| {
        let knows = seen_by_another.get(id).and_then(thread);
        thread(marks).is_some_and(|whose| knows != Some(whose))
    })
}

fn marks_of_each() -> Vec<(Pid, Marks)> {
    let orphans = thread_of_the_room();
    let mut groups = GROUPS.lock().unwrap();
    let everything = everything();
    let own = Own::now(orphans.as_ref());
    let found = whose_is_what(&everything, &mut groups, own).into_iter();
    found
        .map(|(number, marks)| {
            let its = &everything[&number];
            let pid = Pid {
                number,
                memory: its.memory,
                spent: its.spent,
                first_words: its.first_words.clone(),
            };
            (pid, marks)
        })
        .collect()
}

fn whose_is_what(everything: &Everything, groups: &mut Groups, own: Own) -> BTreeMap<u32, Marks> {
    groups.retain(|group, _| everything.values().any(|its| its.group == *group));
    let telling = everything.iter().filter_map(|(id, its)| match &its.tells {
        Tells::Marks(marks) if its.group != own.group => Some((*id, its.group, marks)),
        _ => None,
    });
    let (leaders, others): (Vec<_>, Vec<_>) = telling.partition(|(id, group, _)| id == group);
    for (_, group, marks) in leaders {
        groups.insert(group, marks.clone());
    }
    for (_, group, marks) in others.into_iter().filter(|(.., marks)| !marks.is_empty()) {
        groups.entry(group).or_insert_with(|| marks.clone());
    }
    let mut found = BTreeMap::new();
    for id in everything.keys().filter(|id| **id != own.id) {
        if let Some(marks) = marks_of(*id, everything, groups, own) {
            found.insert(*id, marks);
        }
    }
    for (id, marks) in &found {
        let group = everything[id].group;
        if group != own.group && !marks.is_empty() {
            groups.entry(group).or_insert_with(|| marks.clone());
        }
    }
    found
}

fn marks_of(id: u32, everything: &Everything, groups: &Groups, own: Own) -> Option<Marks> {
    let mut found: Option<Vec<String>> = None;
    for its in ancestors(everything, id) {
        if let Tells::Marks(marks) = &its.tells {
            found.get_or_insert_default().extend_from_slice(marks);
            if marks.iter().any(|mark| marked(mark).is_some()) {
                break;
            }
        } else if let Some(marks) = left_to(its, groups, own) {
            found.get_or_insert_default().extend_from_slice(marks);
        }
        if [LAUNCHD, own.id].contains(&its.parent) {
            break;
        }
    }
    found.map(Marks::from)
}

fn left_to<'a>(its: &Seen, groups: &'a Groups, own: Own<'a>) -> Option<&'a Marks> {
    let known = groups.get(&its.group);
    match its.parent {
        LAUNCHD => known.or(own.has_orphans_of),
        parent if parent == own.id => known,
        _ => None,
    }
}

fn ancestors(everything: &Everything, id: u32) -> impl Iterator<Item = &Seen> {
    let and_up = std::iter::successors(everything.get(&id), |its| everything.get(&its.parent));
    and_up.take(everything.len())
}

fn marks(variables: impl Iterator<Item = String>) -> Marks {
    variables.filter(|its| its.starts_with(OURS)).collect()
}

fn everything() -> Everything {
    let Ok(mut system) = System::new() else {
        return Everything::new();
    };
    let what = ProcessRefreshKind::nothing()
        .with_memory()
        .with_cpu()
        .with_cmd(UpdateKind::Always)
        .with_environ(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let own = getuid().as_raw();
    let all = system.processes().iter();
    all.filter(|(_, process)| process.user_id().is_some_and(|user| **user == own))
        .filter(|(_, process)| process.status() != ProcessStatus::Zombie)
        .filter_map(|(id, process)| Some((id.as_u32(), seen(id.as_u32(), process)?)))
        .collect()
}

fn seen(id: u32, process: &Process) -> Option<Seen> {
    let group = getpgid(Id::from_raw(id.cast_signed())).ok()?;
    let environment = process.environ();
    let variables = environment
        .iter()
        .map(|its| its.to_string_lossy().into_owned());
    Some(Seen {
        parent: process.parent()?.as_u32(),
        group: group.as_raw_pid().cast_unsigned(),
        tells: match environment {
            [] => Tells::Nothing,
            _ => Tells::Marks(marks(variables)),
        },
        memory: process.memory(),
        spent: Duration::from_millis(process.accumulated_cpu_time()),
        first_words: words_in(process),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Own = Own {
        id: 10,
        group: 10,
        has_orphans_of: None,
    };
    const A: &str = "MEH_THREAD=01ARZ3NDEKTSV4RRFFQ69G5FAV";
    const B: &str = "MEH_THREAD=01ARZ3NDEKTSV4RRFFQ69G5FAW";

    fn seen(id: u32, parent: u32, group: u32, tells: Option<&str>) -> (u32, Seen) {
        let tells = tells.map_or(Tells::Nothing, |mark| {
            Tells::Marks(marks([mark.to_owned()].into_iter()))
        });
        let its = Seen {
            parent,
            group,
            tells,
            memory: 0,
            spent: Duration::ZERO,
            first_words: vec![],
        };
        (id, its)
    }

    fn of_a(found: &BTreeMap<u32, Marks>) -> Vec<u32> {
        let is_a = |(_, marks): &(&u32, &Marks)| marks.iter().any(|mark| mark == A);
        found.iter().filter(is_a).map(|(id, _)| *id).collect()
    }

    #[test]
    fn what_doesnt_say_whose_it_is_belongs_to_what_started_it() {
        let mut groups = Groups::new();
        let mut now = Everything::from([
            seen(10, 1, 10, Some("MEH_HOME=/")),
            seen(11, 10, 10, None),
            seen(20, 10, 20, Some(A)),
            seen(21, 20, 21, None),
            seen(22, 21, 21, None),
            seen(23, 21, 21, Some("PATH=/")),
            seen(24, 23, 21, None),
            seen(26, 21, 26, Some("MEH_SOCKET=s")),
            seen(27, 26, 27, Some("PATH=/")),
            seen(28, 21, 28, Some(B)),
            seen(29, 28, 29, Some("PATH=/")),
            seen(30, 1, 30, None),
            seen(31, 30, 30, None),
        ]);
        let found = whose_is_what(&now, &mut groups, OWN);
        assert_eq!(of_a(&found), [20, 21, 22, 23, 24, 26, 27]);

        now.remove(&20);
        now.remove(&21);
        now.extend([seen(22, 1, 21, None), seen(25, 1, 21, None)]);
        let found = whose_is_what(&now, &mut groups, OWN);
        assert_eq!(of_a(&found), [22, 25], "once what started it has ended");

        now.retain(|_, its| its.group != 21);
        whose_is_what(&now, &mut groups, OWN);
        now.extend([seen(21, 1, 21, None)]);
        let found = whose_is_what(&now, &mut groups, OWN);
        assert_eq!(of_a(&found), [0; 0], "another one can get its number");
    }

    #[test]
    fn what_was_started_for_a_thread_is_its_own_even_if_nothing_says_so() {
        let mut groups = Groups::from([(20, marks([A.to_owned()].into_iter()))]);
        let now = Everything::from([
            seen(10, 1, 10, Some("MEH_HOME=/")),
            seen(20, 10, 20, None),
            seen(21, 20, 20, None),
            seen(22, 10, 22, None),
        ]);
        assert_eq!(of_a(&whose_is_what(&now, &mut groups, OWN)), [20, 21]);
    }

    #[test]
    fn in_a_room_what_nothing_leads_to_belongs_to_its_only_thread() {
        let now = Everything::from([
            seen(10, 9, 10, Some("MEH_HOME=/")),
            seen(20, 1, 20, None),
            seen(21, 20, 21, None),
            seen(30, 10, 30, None),
        ]);
        let whose = |own| of_a(&whose_is_what(&now, &mut Groups::new(), own));
        assert_eq!(whose(OWN), [0; 0], "on the host it could be anyone's");
        let its = marks([A.to_owned()].into_iter());
        let has_orphans_of = Some(&its);
        assert_eq!(
            whose(Own {
                has_orphans_of,
                ..OWN
            }),
            [20, 21]
        );
    }

    #[test]
    fn a_runner_may_go_once_another_finds_all_that_threads_left() {
        let thread = format!("MEH_THREAD={}", meh_proto::id::ThreadId::made_at(1));
        let ours = || marks([thread.clone()].into_iter());
        let runner = seen(10, 1, 10, Some("MEH_HOME=/"));
        let says_so = Everything::from([
            runner.clone(),
            seen(20, 10, 20, Some(&thread)),
            seen(21, 20, 21, None),
            seen(30, 1, 31, None),
            seen(32, 1, 31, Some(&thread)),
            seen(40, 10, 40, None),
        ]);
        let mut groups = Groups::from([(31, ours())]);
        assert!(!has_to_be_told_whose(says_so, &mut groups, OWN));

        for parent in [10, LAUNCHD] {
            let hides = Everything::from([runner.clone(), seen(20, parent, 20, None)]);
            let mut groups = Groups::from([(20, ours())]);
            assert!(has_to_be_told_whose(hides, &mut groups, OWN), "{parent}");
        }
    }
}
