use super::{GRACE, all, ancestors, marked, parents, ports::ports, stop_within};
use meh_link::api::Left;
use meh_proto::id::ThreadId;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const MOST_WORDS: usize = 4;
const UNKNOWN: u32 = 0;

type Parents = BTreeMap<u32, u32>;

pub fn left_running(runners: &[u32]) -> BTreeMap<ThreadId, Vec<Left>> {
    let (left, parents) = everything_left(runners);
    let tops = tops(&left, &parents);
    if tops.is_empty() {
        return BTreeMap::new();
    }
    let ports = ports(&left.keys().copied().collect());
    let port = |top: u32| {
        let is_its = |id: &u32| *id == top || ancestors(&parents, *id).any(|its| its == top);
        let its = ports.iter().filter(|(id, _)| is_its(id));
        its.map(|(_, port)| *port).min()
    };
    let mut threads = BTreeMap::<ThreadId, Vec<Left>>::new();
    for (id, name, since_ms) in described(&tops) {
        threads.entry(left[&id]).or_default().push(Left {
            id: id.to_string(),
            name,
            port: port(id),
            since_ms,
        });
    }
    threads
}

pub fn stop_left(thread: ThreadId, only: Option<&str>, runners: &[u32]) -> Vec<String> {
    let is_wanted = |top: &str| only.is_none_or(|only| only == top);
    let mut stopped = left_running(runners).remove(&thread).unwrap_or_default();
    stopped.retain(|its| is_wanted(&its.id));
    if stopped.is_empty() {
        return vec![];
    }
    let below = RefCell::new(BTreeSet::<u32>::new());
    stop_within(GRACE, || {
        let (left, parents) = everything_left(runners);
        let mut below = below.borrow_mut();
        let its = left.into_iter().filter(|(_, whose)| *whose == thread);
        let its = its.map(|(id, _)| id);
        let its = its.filter(|id| {
            let mut and_up = std::iter::once(*id).chain(ancestors(&parents, *id));
            and_up.any(|id| is_wanted(&id.to_string()) || below.contains(&id))
        });
        let its: Vec<_> = its.collect();
        below.extend(&its);
        its.iter().map(u32::to_string).collect()
    });
    stopped.into_iter().map(|its| its.name).collect()
}

fn everything_left(runners: &[u32]) -> (BTreeMap<u32, ThreadId>, Parents) {
    if runners.contains(&UNKNOWN) {
        return Default::default();
    }
    let whose = all(marked).into_iter();
    let whose = whose.filter_map(|(id, thread)| Some((id.to_string().parse().ok()?, thread)));
    let whose = whose.collect();
    let parents = parents();
    (without_what_runners_run(whose, &parents, runners), parents)
}

fn without_what_runners_run(
    whose: BTreeMap<u32, ThreadId>,
    parents: &Parents,
    runners: &[u32],
) -> BTreeMap<u32, ThreadId> {
    let mut left = whose;
    left.retain(|id, _| {
        let is_known = parents.contains_key(id) && !runners.contains(id);
        is_known && !ancestors(parents, *id).any(|its| runners.contains(&its))
    });
    left
}

fn tops(left: &BTreeMap<u32, ThreadId>, parents: &Parents) -> Vec<u32> {
    let is_top = |id: &u32| {
        let parent = parents.get(id).and_then(|parent| left.get(parent));
        parent != left.get(id)
    };
    left.keys().copied().filter(is_top).collect()
}

fn described(tops: &[u32]) -> Vec<(u32, String, Option<u64>)> {
    let ids: Vec<_> = tops.iter().map(|id| Pid::from_u32(*id)).collect();
    let Ok(mut system) = System::new() else {
        return vec![];
    };
    let what = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always);
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&ids), true, what);
    let found = ids.iter().filter_map(|id| system.process(*id));
    let described = found.map(|process| {
        let words = process.cmd().iter().map(|word| word.to_string_lossy());
        let words: Vec<_> = words.map(|word| word.into_owned()).collect();
        let name = called(&words).unwrap_or_else(|| process.name().to_string_lossy().into_owned());
        let since_ms = process.start_time().checked_mul(1000);
        (process.pid().as_u32(), name, since_ms)
    });
    described.collect()
}

fn called(words: &[String]) -> Option<String> {
    let may_be_shown = |word: &&String| {
        *word == "-m" || !(word.starts_with('-') || word.contains(['=', '@', ' ', '\n']))
    };
    let shown = words.iter().take_while(may_be_shown).take(MOST_WORDS);
    let shown: Vec<_> = shown
        .map(|word| {
            let name = Path::new(word)
                .file_name()
                .filter(|_| word.starts_with('/'));
            name.map_or_else(|| word.clone(), |name| name.to_string_lossy().into_owned())
        })
        .collect();
    (!shown.is_empty()).then(|| shown.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::{environment, started};
    use meh_testing::until;
    use std::{os::unix::process::CommandExt, process::Command};

    const RUNNER: u32 = 10;

    #[test]
    fn what_a_runner_still_runs_isnt_left_and_only_the_top_of_the_rest_is_shown() {
        let [one, two] = [1, 2].map(ThreadId::made_at);
        let parents = Parents::from([
            (RUNNER, 1),
            (20, RUNNER),
            (21, 20),
            (30, 1),
            (31, 30),
            (32, 31),
            (40, 30),
        ]);
        let whose = [(20, one), (21, one), (30, one), (31, one), (32, one)];
        let whose = whose.into_iter().chain([(40, two), (50, two)]).collect();
        let left = without_what_runners_run(whose, &parents, &[RUNNER]);
        let ids: Vec<_> = left.keys().copied().collect();
        assert_eq!(ids, [30, 31, 32, 40], "50 started while it looked");
        assert_eq!(tops(&left, &parents), [30, 40]);
    }

    #[test]
    fn its_name_leaves_out_what_could_be_a_key() {
        let called = |line: &str| {
            let words: Vec<_> = line.split('|').map(str::to_owned).collect();
            called(&words)
        };
        let is = |name: &str| Some(name.to_owned());
        assert_eq!(
            called("/usr/bin/node|astro.mjs|preview"),
            is("node astro.mjs preview")
        );
        assert_eq!(
            called("python3|-m|http.server|8000"),
            is("python3 -m http.server 8000")
        );
        assert_eq!(called("server|--token|abc"), is("server"));
        assert_eq!(called("mysql|-pabc"), is("mysql"));
        assert_eq!(called("psql|postgres://me:abc@db"), is("psql"));
        assert_eq!(called("env|KEY=abc|server"), is("env"));
        assert_eq!(called("sh|-c|curl abc"), is("sh"));
        assert_eq!(called(""), is(""));
    }

    #[tokio::test]
    async fn a_server_a_thread_left_is_found_with_its_port_and_stopped() {
        let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let start = |thread, command: &mut Command| {
            let environment = environment(thread, None);
            let child = command.envs(&environment).process_group(0).spawn();
            let child = child.unwrap();
            started(Some(child.id()), &environment);
            child
        };
        let serves = format!(
            "import socket, time; s = socket.create_server(('127.0.0.1', {port})); time.sleep(600)"
        );
        let mut server = start(thread, Command::new("python3").args(["-c", &serves]));
        let mut others = start(other, Command::new("sleep").arg("600"));

        let found = async || left_running(&[]).remove(&thread).unwrap_or_default();
        let has_a_port = |left: &Vec<Left>| left.iter().any(|its| its.port.is_some());
        let left = until(found, has_a_port).await;
        let [its] = &left[..] else { panic!("{left:?}") };
        assert!(its.name.to_lowercase().starts_with("python"), "{its:?}");
        assert_eq!(its.port, Some(port));
        assert!(its.since_ms.is_some());
        let of_a_runner = left_running(&[std::process::id()]);
        assert!(!of_a_runner.contains_key(&thread), "a runner still has it");

        assert_eq!(stop_left(thread, None, &[std::process::id()]), [""; 0]);
        assert_eq!(stop_left(thread, Some("1"), &[]), [""; 0]);
        assert!(server.try_wait().unwrap().is_none());
        let id = its.id.clone();
        let stopped = std::thread::spawn(move || stop_left(thread, Some(&id), &[]));
        server.wait().unwrap();
        assert_eq!(stopped.join().unwrap(), std::slice::from_ref(&its.name));
        assert!(
            others.try_wait().unwrap().is_none(),
            "it's another thread's"
        );
        others.kill().unwrap();
        others.wait().unwrap();
    }
}
