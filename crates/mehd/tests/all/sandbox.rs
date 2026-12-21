mod life;

use crate::runner_updates::runs;
use meh_link::release::Version;
use meh_proto::id::ThreadId;
use mehd::{
    adapter::Work,
    habitat::sandbox::{
        room::Room,
        starting::InRoom,
        wall::{Behind, Bubblewrap, Wall, toolchains},
    },
    runner::{CallContext, HostCall, ScriptKind, StartScript, client::Runners},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::Arc,
};

struct Nobody;

impl HostCall for Nobody {
    fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
        Box::pin(async { Value::Null })
    }
}

struct Sandboxed {
    folder: meh_testing::Folder,
    thread: ThreadId,
    room: Room,
    work: PathBuf,
    runners: Arc<Runners>,
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        self.runners.kill_spawned_now();
    }
}

fn runners(room: &Room, work: &Path) -> Arc<Runners> {
    let program = PathBuf::from(env!("CARGO_BIN_EXE_mehd"));
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let mut reads = toolchains(&home);
    reads.push(program.clone());
    let own = room.home().display().to_string();
    let environment = [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", &own),
        ("LANG", "C.UTF-8"),
    ];
    let environment = environment.map(|(key, value)| (key.to_owned(), value.to_owned()));
    let starts = InRoom {
        wall: Arc::new(Bubblewrap { home }),
        behind: Behind {
            room: room.clone(),
            work: work.to_owned(),
            reads,
            writes: vec![],
            environment: BTreeMap::from(environment),
        },
        program,
    };
    let host = Arc::new(Nobody);
    Runners::started_by(Arc::new(starts), room.sockets(), host, Version::own())
}

impl Sandboxed {
    fn new() -> Self {
        let folder = meh_testing::Folder::new();
        let thread = ThreadId::made_at(1);
        let room = Room::of(&folder.join("rooms"), thread);
        room.make().unwrap();
        let work = folder.join("work");
        fs::create_dir_all(&work).unwrap();
        let runners = runners(&room, &work);
        Self {
            folder,
            thread,
            room,
            work,
            runners,
        }
    }

    async fn runs(&self, script: &str) -> Result<(), String> {
        let spec = StartScript {
            thread: self.thread,
            kind: ScriptKind::Setup,
            script: script.to_owned(),
            folder: self.work.clone(),
            port: None,
            path: None,
            limit_ms: 60_000,
        };
        let mut script = self.runners.runtime().start_script(spec).await?;
        meh_testing::soon(&mut script.done).await
    }

    async fn says(&self, script: &str) -> String {
        let said = self.work.join("said");
        let _ = fs::remove_file(&said);
        let done = self.runs(&format!("{{ {script}\n}} > said 2>&1")).await;
        let said = fs::read_to_string(said).unwrap_or_default();
        format!("{}{}", said, done.err().unwrap_or_default())
    }

    async fn leaves_one_running(&self) -> Vec<u32> {
        self.runs("setsid sh -c 'echo > left; exec sleep 986' > /dev/null 2>&1 &")
            .await
            .unwrap();
        let left = self.work.join("left");
        meh_testing::until(|| async { left.exists() }, |there| *there).await;
        let all = fs::read_dir("/proc").unwrap().flatten();
        let pids = all.filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
        let works_here = |pid: &u32| {
            let cwd = fs::read_link(format!("/proc/{pid}/cwd"));
            cwd.is_ok_and(|cwd| cwd == self.work)
        };
        let its = pids.filter(works_here).collect::<Vec<_>>();
        assert!(!its.is_empty());
        its
    }
}

async fn all_end(pids: &[u32]) {
    let any_runs = || async { pids.iter().any(|pid| runs(*pid)) };
    meh_testing::until(any_runs, |any| !any).await;
}

async fn may_make_one() {
    let home = PathBuf::from("/");
    let may = Bubblewrap { home }.check().await;
    may.expect("these need bubblewrap, and Ubuntu needs leave to run it");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bubblewrap"]
async fn a_thread_works_behind_the_wall() {
    may_make_one().await;
    let its = Sandboxed::new();
    assert_eq!(its.says("echo made > here; cat here").await, "made\n");
    assert_eq!(fs::read_to_string(its.work.join("here")).unwrap(), "made\n");
    let kept = "echo kept > \"$HOME/kept\"; cat \"$HOME/kept\"";
    assert_eq!(its.says(kept).await, "kept\n");
    assert!(its.room.home().join("kept").exists());
    assert_eq!(its.runs("exit 3").await, Err("exit status: 3".to_owned()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bubblewrap"]
async fn whats_outside_cant_be_read_written_or_reached() {
    may_make_one().await;
    let its = Sandboxed::new();
    let secret = its.folder.join("secret");
    fs::write(&secret, "a secret").unwrap();
    let real_home = std::env::var("HOME").unwrap();
    let (secret, doors) = (secret.display(), its.room.doors());
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();

    let reads = its
        .says(&format!(
            "cat {secret}; ls -A {real_home}/.ssh {real_home}/.meh/accounts"
        ))
        .await;
    assert!(!reads.contains("a secret"), "{reads}");
    assert_eq!(reads.matches("No such file").count(), 3, "{reads}");
    for sockets in ["/run/user", "/var/run/docker.sock", "/run/dbus"] {
        assert!(its.runs(&format!("test -e {sockets}")).await.is_err());
    }
    for place in ["/usr/planted", "/etc/planted", "/planted"] {
        assert!(its.runs(&format!("echo x > {place}")).await.is_err());
    }
    let door = format!("echo x > {}/planted", doors.display());
    assert!(its.runs(&door).await.is_err());
    let reach = |to: &str| format!("exec 3<>/dev/tcp/{to}");
    let localhost = format!("bash -c '{}'", reach(&format!("127.0.0.1/{port}")));
    assert!(its.runs(&localhost).await.is_err());
    let internet = format!("bash -c '{}'", reach("1.1.1.1/443"));
    assert!(its.runs(&internet).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bubblewrap"]
async fn it_sees_no_other_process_and_ends_with_all_it_started() {
    may_make_one().await;
    let its = Sandboxed::new();
    let mut outside = std::process::Command::new("sleep")
        .arg("987")
        .spawn()
        .unwrap();
    let seen = its.says("cat /proc/[0-9]*/cmdline | tr '\\0' ' '").await;
    assert!(!seen.contains("sleep 987"), "{seen}");
    assert!(seen.contains("runner"), "{seen}");
    outside.kill().unwrap();
    outside.wait().unwrap();

    let left = its.leaves_one_running().await;
    its.runners.shutdown_all().await;
    all_end(&left).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bubblewrap"]
async fn a_thread_that_kills_its_runner_ends_its_room() {
    may_make_one().await;
    let its = Sandboxed::new();
    let left = its.leaves_one_running().await;
    let _ = its.runs("kill -9 -1").await;
    all_end(&left).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bubblewrap"]
async fn the_next_mehd_finds_the_room_and_what_runs_in_it() {
    may_make_one().await;
    let its = Sandboxed::new();
    let spec = StartScript {
        thread: its.thread,
        kind: ScriptKind::Setup,
        script: "until [ -e go ]; do sleep 0.05; done; echo went > said".to_owned(),
        folder: its.work.clone(),
        port: None,
        path: None,
        limit_ms: 60_000,
    };
    let mut script = its.runners.runtime().start_script(spec).await.unwrap();
    script.disarm();
    its.runners.prepare_detach().await;
    its.runners.close_connections();

    let next = runners(&its.room, &its.work);
    let mut attached = next.attach_all(false).await.unwrap();
    let mut found = attached.scripts.remove(&its.thread).unwrap();
    next.begin_all(BTreeMap::new(), BTreeMap::new()).await;
    let mut go = fs::File::create(its.work.join("go")).unwrap();
    go.write_all(b"go").unwrap();
    let done = meh_testing::soon(&mut found.running.done).await;
    assert_eq!(done, Ok(()));
    assert_eq!(fs::read_to_string(its.work.join("said")).unwrap(), "went\n");
    next.shutdown_all().await;
}
