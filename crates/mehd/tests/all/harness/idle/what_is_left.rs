use super::*;
use meh_proto::id::ThreadId;

fn names_of(thread: ThreadId) -> Vec<String> {
    let name = |pid: &String| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
    let mut names: Vec<_> = processes_of(thread).iter().filter_map(name).collect();
    names.sort();
    names.iter().map(|name| name.trim().to_owned()).collect()
}

async fn only_the_server_is_left(thread: ThreadId) {
    meh_testing::until(async || names_of(thread), |names| *names == ["sleep"]).await;
}

async fn stops_while_idle_and_comes_back(harness: Harness) {
    let bench = Bench::pretend(harness, false).await;
    let limits = Limits {
        rests_after: SOON,
        ..Limits::default()
    };
    let (_agents, worker) = bench.start_with(limits);
    let mut updates = worker.updates();
    let serve = "up=$(mktemp -u); setsid nohup sh -c \"touch $up; exec sleep 60\" \
                 < /dev/null > /dev/null 2>&1 & until [ -e $up ]; do sleep 0.01; done";
    let (serve, runs_on) = match harness {
        Harness::ClaudeCode => (
            format!("Use Bash {}", json!({"command": serve})),
            json!({"command": "sleep 9", "run_in_background": true}),
        ),
        Harness::Codex => (
            format!("Use exec_command {}", json!({"cmd": serve})),
            json!({"cmd": "sleep 9", "yield_time_ms": 300}),
        ),
        Harness::Antigravity => (
            format!("Use run_command {}", json!({"CommandLine": serve})),
            json!({"CommandLine": "sleep 9", "runs_on": true}),
        ),
        Harness::Added(_) => panic!("the kit in adapted.rs tests it"),
    };
    let thread = bench.thread(&worker, &serve).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    let session = worker.local(thread).unwrap().session.unwrap();
    let mut used = vec![];
    for said in ["Is it dry?", "Is it dry now?"] {
        only_the_server_is_left(thread).await;
        bench.say(&worker, thread, said).await;
        let (end, usage) = ends_with(&mut updates).await;
        assert_eq!(end, TurnEnd::Finished, "{harness:?}");
        used.push(usage);
        let heard = bench.last_heard(said);
        assert_eq!(heard.matches(said).count(), 1, "{heard}");
        assert!(heard.contains("setsid nohup"), "{heard}");
        assert_eq!(worker.local(thread).unwrap().session, Some(session.clone()));
    }

    assert!(used[0].output > 0);
    assert_eq!(used[0], used[1], "a turn counts once");

    let tool = serve.split(' ').nth(1).unwrap();
    let runs_on = format!("Use {tool} {runs_on}");
    bench.say(&worker, thread, &runs_on).await;
    assert_eq!(ends(&mut updates).await, TurnEnd::Finished);
    meh_testing::pretend_it_takes(SOON * 4).await;
    let names = names_of(thread);
    let sleeps = names.iter().filter(|name| *name == "sleep").count();
    assert_eq!(sleeps, 2, "what it left running died: {names:?}");
    only_the_server_is_left(thread).await;
    worker.delete(thread).await.unwrap();
    assert!(names_of(thread).is_empty());
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn claude_stops_while_idle_and_comes_back() {
    without_the_internet(stops_while_idle_and_comes_back(Harness::ClaudeCode));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn codex_stops_while_idle_and_comes_back() {
    without_the_internet(stops_while_idle_and_comes_back(Harness::Codex));
}

#[test]
#[ignore = "needs scripts/agents-for-tests.sh"]
fn antigravity_stops_while_idle_and_comes_back() {
    without_the_internet(stops_while_idle_and_comes_back(Harness::Antigravity));
}
