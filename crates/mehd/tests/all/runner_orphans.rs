use crate::runner_updates::{parent_pid, pid_is_alive};
use meh_proto::id::ThreadId;
use mehd::{
    adapter::Work,
    home::Home,
    runner::{CallContext, HostCall, ScriptKind, StartScript, client::Runners},
};
use serde_json::Value;
use std::{path::Path, sync::Arc};

struct Nobody;

impl HostCall for Nobody {
    fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
        Box::pin(async { Value::Null })
    }
}

struct Started(Arc<Runners>);

impl Drop for Started {
    fn drop(&mut self) {
        self.0.kill_spawned_now();
    }
}

#[cfg(target_os = "linux")]
fn kill(pid: u32, signal: &str) {
    let mut kill = std::process::Command::new("kill");
    assert!(
        kill.args([signal, &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
}

fn pids(file: &Path) -> Vec<u32> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().filter_map(|line| line.parse().ok()).collect()
}

fn script(folder: &Path, thread: u64, script: String) -> StartScript {
    StartScript {
        thread: ThreadId::made_at(thread),
        kind: ScriptKind::Setup,
        script,
        folder: folder.to_owned(),
        port: None,
        path: None,
        limit_ms: 60_000,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn orphans_are_collected_while_what_the_runner_started_says_how_it_ended() {
    let folder = meh_testing::Folder::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let program = env!("CARGO_BIN_EXE_mehd").into();
    let started = Started(Runners::new(home.clone(), program, Arc::new(Nobody)));
    let runtime = started.0.runtime();

    let mut scripts = vec![];
    for code in 1..=8 {
        let leaves = "(sh -c 'exit 99' & echo $! >> orphans)";
        let says = format!("for each in 1 2 3 4 5; do {leaves}; done; exit {code}");
        let spec = script(&folder, code, says);
        scripts.push((code, runtime.start_script(spec).await.unwrap()));
    }
    for (code, mut script) in scripts {
        let ended = meh_testing::soon(&mut script.done).await;
        assert_eq!(ended, Err(format!("exit status: {code}")));
    }

    let orphans = pids(&folder.join("orphans"));
    assert_eq!(orphans.len(), 40);
    let left = async || orphans.iter().filter(|pid| pid_is_alive(**pid)).count();
    meh_testing::until(left, |left| *left == 0).await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_runner_leaves_nothing_behind_unless_it_crashes() {
    for crashes in [false, true] {
        end_a_runner(crashes).await;
    }
}

#[cfg(target_os = "linux")]
async fn end_a_runner(crashes: bool) {
    let folder = meh_testing::Folder::new();
    let home = Home(folder.join("home"));
    std::fs::create_dir_all(&home.0).unwrap();
    let program = env!("CARGO_BIN_EXE_mehd").into();
    let started = Started(Runners::new(home.clone(), program, Arc::new(Nobody)));
    let runtime = started.0.runtime();
    let unmarked = "(env -u MEH_THREAD setsid sleep 600 > /dev/null & echo $! > left)";
    let spec = script(&folder, 1, unmarked.to_owned());
    let mut leaves = runtime.start_script(spec).await.unwrap();
    assert_eq!(meh_testing::soon(&mut leaves.done).await, Ok(()));
    let left = pids(&folder.join("left"))[0];
    assert!(pid_is_alive(left));

    let run = std::fs::read_dir(home.0.join("run")).unwrap();
    let files = run.map(|file| file.unwrap().path());
    let mut of_runners = files.filter(|file| file.extension().is_some_and(|it| it == "pid"));
    let runner = pids(&of_runners.next().unwrap())[0];
    let collector = parent_pid(runner);
    match crashes {
        true => kill(runner, "-KILL"),
        false => started.0.shutdown_all().await,
    }
    let has_ended = |pid: u32| {
        let line = std::fs::read(format!("/proc/{pid}/cmdline"));
        line.unwrap_or_default().is_empty()
    };
    let both = async || !pid_is_alive(runner) && has_ended(collector);
    meh_testing::until(both, |ended| *ended).await;
    assert_eq!(pid_is_alive(left), crashes);
    if crashes {
        kill(left, "-TERM");
    }
}
