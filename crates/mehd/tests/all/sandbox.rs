mod life;
#[cfg(target_os = "macos")]
mod mac;
mod serving;

use crate::runner_updates::runs;
use axum::{Router, http::HeaderMap};
use meh_daemon_common::{home::Home, internet::Internet};
use meh_link::{
    api::Hidden,
    listen::encrypt,
    release::Version,
    tls::{self, GatewayCertificate},
};
use meh_proto::{
    id::{ProfileId, ThreadId},
    profile::{Account, Harness},
};
use meh_testing::{Requirement, require};
use mehd::{
    adapter::{Reply, Work},
    habitat::SandboxInstance,
    habitat::sandbox::{
        Grounds, Landlord, SandboxLauncher,
        egress_proxy::{BlockedRequest, EgressProxyConfig, ProxyHost},
        isolation::platform_backend,
        layout::SandboxLayout,
    },
    harness::{model_service::GetsToItsModels, on_device},
    runner::{
        CallContext, HostCall, ProgramSpec, ScriptKind, SignInSpec, StartScript, StartSession,
        client::Runners, multi_runtime::SandboxHandle,
    },
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    os::unix::{
        fs::{PermissionsExt as _, symlink},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

struct Nobody;

impl HostCall for Nobody {
    fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> Work<Value> {
        Box::pin(async { Value::Null })
    }
}

struct Sandboxed {
    folder: Arc<meh_testing::TestDir>,
    thread: ThreadId,
    layout: SandboxLayout,
    work: PathBuf,
    its: Arc<SandboxLauncher>,
    runners: Arc<Runners>,
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        self.runners.kill_spawned_now();
    }
}

const REAL: &str = "sk-the-real-one";

pub struct Owner;

impl ProxyHost for Owner {
    fn branch(&self, _: ThreadId) -> Option<String> {
        Some("meh/own".to_owned())
    }

    fn model_key(&self, _: ProfileId) -> Reply<'_, String> {
        Box::pin(async { Ok(REAL.to_owned()) })
    }

    fn on_blocked(&self, _: ThreadId, _: BlockedRequest) {}

    fn on_git_push(&self, _: ThreadId) {}
}

impl Landlord for Owner {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        let account = Account::key(REAL);
        Ok(EgressProxyConfig {
            dev_server_port: None,
            thread,
            profile: ProfileId::made_at(1),
            repository: "acme/api".to_owned(),
            models: on_device(Harness::Codex)
                .gets_to_its_models(&account, None)
                .unwrap(),
        })
    }
}

struct OnAPlan {
    profile: ProfileId,
    was_updated: Arc<AtomicBool>,
}

impl ProxyHost for OnAPlan {
    fn branch(&self, thread: ThreadId) -> Option<String> {
        Owner.branch(thread)
    }

    fn model_key(&self, _: ProfileId) -> Reply<'_, String> {
        Box::pin(async { Err("it signs in itself".to_owned()) })
    }

    fn on_blocked(&self, _: ThreadId, _: BlockedRequest) {}

    fn on_git_push(&self, _: ThreadId) {}
}

impl Landlord for OnAPlan {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        if self.was_updated.load(Relaxed) {
            return Err("it has no plan for sandboxes any more".to_owned());
        }
        let models = GetsToItsModels::Itself {
            file: "auth.json".to_owned(),
            told_in: None,
        };
        Ok(EgressProxyConfig {
            models,
            profile: self.profile,
            ..Owner.proxy_config(thread)?
        })
    }
}

struct WithExtensions(Vec<PathBuf>);

impl ProxyHost for WithExtensions {
    fn branch(&self, thread: ThreadId) -> Option<String> {
        Owner.branch(thread)
    }

    fn model_key(&self, profile: ProfileId) -> Reply<'_, String> {
        Owner.model_key(profile)
    }

    fn on_blocked(&self, _: ThreadId, _: BlockedRequest) {}

    fn on_git_push(&self, _: ThreadId) {}
}

impl Landlord for WithExtensions {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        Owner.proxy_config(thread)
    }

    fn read_by_extensions(&self) -> Vec<PathBuf> {
        self.0.clone()
    }
}

pub fn grounds(home: Home, internet: Internet) -> Grounds {
    let person = PathBuf::from(std::env::var("HOME").unwrap());
    Grounds {
        home,
        program: PathBuf::from(env!("CARGO_BIN_EXE_mehd")),
        agents: vec![],
        isolation: platform_backend(person.clone()),
        person,
        landlord: Arc::new(Owner),
        internet,
    }
}

fn sandbox_launcher(
    folder: &Path,
    thread: ThreadId,
    layout: &SandboxLayout,
    work: &Path,
    internet: Internet,
) -> Arc<SandboxLauncher> {
    let grounds = Arc::new(grounds(Home(folder.join("meh")), internet));
    let instance = SandboxInstance {
        room: layout.clone(),
        store: folder.join("stores/acme/api.git"),
        repository: "acme/api".to_owned(),
    };
    Arc::new(SandboxLauncher::new(
        grounds,
        thread,
        instance,
        work.to_owned(),
    ))
}

fn runners(its: &Arc<SandboxLauncher>) -> Arc<Runners> {
    Runners::started_by(
        its.clone(),
        its.socket_dir(),
        Arc::new(Nobody),
        Version::own(),
    )
}

impl Sandboxed {
    fn new() -> Self {
        Self::with(Internet::nowhere())
    }

    fn with(internet: Internet) -> Self {
        let folder = Arc::new(meh_testing::TestDir::new());
        let thread = ThreadId::made_at(1);
        let layout = SandboxLayout::for_thread(&folder.join("rooms"), thread);
        layout.create_dirs().unwrap();
        let work = folder.join("work");
        fs::create_dir_all(&work).unwrap();
        let its = sandbox_launcher(&folder, thread, &layout, &work, internet);
        let runners = runners(&its);
        Self {
            folder,
            thread,
            layout,
            work,
            its,
            runners,
        }
    }

    fn again(&self, internet: Internet) -> Arc<SandboxLauncher> {
        sandbox_launcher(
            &self.folder,
            self.thread,
            &self.layout,
            &self.work,
            internet,
        )
    }

    fn script(&self, script: &str) -> StartScript {
        StartScript {
            thread: self.thread,
            kind: ScriptKind::Setup,
            script: script.to_owned(),
            folder: self.work.clone(),
            port: None,
            path: None,
            limit_ms: 60_000,
        }
    }

    async fn runs(&self, script: &str) -> Result<(), String> {
        let spec = self.script(script);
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

    fn runners_there(&self) -> Vec<String> {
        let all = fs::read_dir(self.layout.sockets_dir())
            .into_iter()
            .flatten();
        let names = all.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names
            .filter(|name| name.starts_with("r-") && name.ends_with(".sock"))
            .collect()
    }

    async fn leaves_one_running(&self) -> Vec<u32> {
        self.leaves_running(ALONE).await
    }

    async fn leaves_running(&self, with: &str) -> Vec<u32> {
        self.runs("true").await.unwrap();
        let before = who_works_in(&self.work);
        let leaves = format!("{with} sh -c 'echo > left; exec sleep 986' > /dev/null 2>&1 &");
        self.runs(&leaves).await.unwrap();
        let left = self.work.join("left");
        meh_testing::until(|| async { left.exists() }, |there| *there).await;
        let mut its = who_works_in(&self.work);
        its.retain(|pid| !before.contains(pid));
        assert!(!its.is_empty());
        its
    }
}

#[cfg(target_os = "linux")]
const ALONE: &str = "setsid";
#[cfg(target_os = "macos")]
const ALONE: &str = "perl -e 'use POSIX; setsid; exec @ARGV'";

const ALONE_AND_KNOWN_OUTSIDE: &str = "python3 -c \
    'import os, subprocess, sys; os.setsid(); sys.exit(subprocess.call(sys.argv[1:]))'";

#[cfg(target_os = "linux")]
const HIDDEN: &str = "No such file";
#[cfg(target_os = "macos")]
const HIDDEN: &str = "Operation not permitted";

#[cfg(target_os = "linux")]
const OF_THE_SYSTEM: [&str; 3] = ["/run/user", "/var/run/docker.sock", "/run/dbus"];
#[cfg(target_os = "macos")]
const OF_THE_SYSTEM: [&str; 3] = [
    "/var/run/mDNSResponder",
    "/var/run/docker.sock",
    "/Library/Keychains/System.keychain",
];

#[cfg(target_os = "linux")]
fn who_works_in(folder: &Path) -> Vec<u32> {
    let all = fs::read_dir("/proc").unwrap().flatten();
    let pids = all.filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok());
    let works_here = |pid: &u32| {
        let cwd = fs::read_link(format!("/proc/{pid}/cwd"));
        cwd.is_ok_and(|cwd| cwd == folder)
    };
    pids.filter(works_here).collect()
}

#[cfg(target_os = "macos")]
fn who_works_in(folder: &Path) -> Vec<u32> {
    let mut lsof = std::process::Command::new("/usr/sbin/lsof");
    let said = lsof
        .args(["-w", "-a", "-d", "cwd", "-Fpn"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&said.stdout).into_owned();
    let (mut pid, mut found) = (0, vec![]);
    for line in said.lines() {
        match line.split_at(1) {
            ("p", its) => pid = its.parse().unwrap(),
            ("n", at) if Path::new(at) == folder => found.push(pid),
            _ => {}
        }
    }
    found
}

async fn all_end(pids: &[u32]) {
    let any_runs = || async { pids.iter().any(|pid| runs(*pid)) };
    meh_testing::until(any_runs, |any| !any).await;
}

pub async fn needs_a_sandbox() {
    require(Requirement::Sandboxes);
    let person = PathBuf::from(std::env::var("HOME").unwrap());
    platform_backend(person).check_available().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn it_reads_what_an_extension_needs_but_never_a_folder_with_everything() {
    needs_a_sandbox().await;
    let mut its = Sandboxed::new();
    let folder = its.folder.canonicalize().unwrap();
    let [home, app, bin, other] = ["meh", "app", "bin", "other"].map(|name| {
        let made = folder.join(name);
        fs::create_dir_all(&made).unwrap();
        made
    });
    for (file, holds) in [
        (
            app.join("tool"),
            "#!/bin/sh\ncat \"$(dirname \"$(readlink -f \"$0\")\")/data\"\n",
        ),
        (app.join("data"), "It works\n"),
        (other.join("secret"), "A key\n"),
    ] {
        fs::write(&file, holds).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let tool = bin.join("tool");
    symlink("../app/tool", &tool).unwrap();
    let not_there = folder.join("gone");
    let more = ["/", "/usr/bin/env", "/bin/sh"].map(PathBuf::from);
    let reads = [
        app.clone(),
        tool.clone(),
        tool.clone(),
        folder.clone(),
        not_there,
    ];
    let grounds = Grounds {
        landlord: Arc::new(WithExtensions(reads.into_iter().chain(more).collect())),
        ..grounds(Home(home), Internet::nowhere())
    };
    let instance = SandboxInstance {
        room: its.layout.clone(),
        store: its.folder.join("store"),
        repository: "acme/api".to_owned(),
    };
    let launcher = SandboxLauncher::new(Arc::new(grounds), its.thread, instance, its.work.clone());
    its.runners = runners(&Arc::new(launcher));
    assert_eq!(its.says(&tool.display().to_string()).await, "It works\n");
    let writes = format!("echo changed > '{}'", app.join("data").display());
    assert!(its.runs(&writes).await.is_err());
    let looks = format!("cat '{}'", other.join("secret").display());
    assert!(its.runs(&looks).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_isolation_allows_work_dir_and_home_writes() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    assert_eq!(its.says("echo made > here; cat here").await, "made\n");
    assert_eq!(fs::read_to_string(its.work.join("here")).unwrap(), "made\n");
    let kept = "echo kept > \"$HOME/kept\"; cat \"$HOME/kept\"";
    assert_eq!(its.says(kept).await, "kept\n");
    assert!(its.layout.home_dir().join("kept").exists());
    assert_eq!(its.runs("exit 3").await, Err("exit status: 3".to_owned()));
}

#[tokio::test(flavor = "multi_thread")]
async fn whats_outside_cant_be_read_written_or_reached() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let secret = its.folder.join("secret");
    fs::write(&secret, "a secret").unwrap();
    let real_home = std::env::var("HOME").unwrap();
    let (secret, proxy_dir) = (secret.display(), its.layout.proxy_dir());
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();

    let reads = its
        .says(&format!(
            "cat {secret}; ls -A {real_home}/.ssh {real_home}/.meh/accounts"
        ))
        .await;
    assert!(!reads.contains("a secret"), "{reads}");
    assert_eq!(reads.matches(HIDDEN).count(), 3, "{reads}");
    for one in OF_THE_SYSTEM {
        assert!(its.runs(&format!("test -e {one}")).await.is_err(), "{one}");
    }
    for place in ["/usr/planted", "/etc/planted", "/planted"] {
        assert!(its.runs(&format!("echo x > {place}")).await.is_err());
    }
    let write_proxy_dir = format!("echo x > {}/planted", proxy_dir.display());
    assert!(its.runs(&write_proxy_dir).await.is_err());
    let reach = |to: &str| format!("exec 3<>/dev/tcp/{to}");
    let localhost = format!("bash -c '{}'", reach(&format!("127.0.0.1/{port}")));
    assert!(its.runs(&localhost).await.is_err());
    let internet = format!("bash -c '{}'", reach("1.1.1.1/443"));
    assert!(its.runs(&internet).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn it_cant_reach_mehds_own_socket() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let run = its.folder.join("meh/run");
    fs::create_dir_all(&run).unwrap();
    let socket = run.join("mehd.sock");
    let mehd = UnixListener::bind(&socket).unwrap();
    mehd.set_nonblocking(true).unwrap();
    let reaches = format!(
        "curl --silent --max-time 1 --unix-socket '{}' http://meh/",
        socket.display()
    );
    let mut outside = std::process::Command::new("sh");
    outside.args(["-c", &reaches]).output().unwrap();
    mehd.accept().expect("it can be reached from outside");
    its.runs("curl --version").await.unwrap();
    assert!(its.runs(&reaches).await.is_err());
    let nobody = mehd.accept().unwrap_err();
    assert_eq!(nobody.kind(), std::io::ErrorKind::WouldBlock);
}

#[tokio::test(flavor = "multi_thread")]
async fn it_sees_no_other_process_and_ends_with_all_it_started() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let mut outside = std::process::Command::new("sleep")
        .arg("987")
        .spawn()
        .unwrap();
    let signals = format!("kill -0 {}", outside.id());
    assert!(its.runs(&signals).await.is_err());
    #[cfg(target_os = "linux")]
    {
        let seen = its.says("cat /proc/[0-9]*/cmdline | tr '\\0' ' '").await;
        assert!(!seen.contains("sleep 987"), "{seen}");
        assert!(seen.contains("runner"), "{seen}");
    }
    outside.kill().unwrap();
    outside.wait().unwrap();

    let left = its.leaves_one_running().await;
    its.runners.shutdown_all().await;
    all_end(&left).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_thread_processes_keeps_sandbox_alive() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let left = its.leaves_running("nohup").await;
    let runtime = its.runners.runtime();
    runtime.stop_processes(&[its.thread], None).await.unwrap();
    all_end(&left).await;
    assert_eq!(its.says("echo still here").await, "still here\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_it_left_is_stopped_from_outside() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let runtime = its.runners.runtime();
    let stops = || runtime.stop_leftover_processes(its.thread, None);
    let waits = "sh -c 'echo > began; until [ -e go ]; do sleep 0.05; done'";
    let spec = its.script(&format!(
        "{ALONE_AND_KNOWN_OUTSIDE} {waits} && echo went > said"
    ));
    let mut script = runtime.start_script(spec).await.unwrap();
    let began = its.work.join("began");
    meh_testing::until(|| async { began.exists() }, |there| *there).await;
    assert_eq!(stops().await.unwrap(), <[String; 0]>::default());
    fs::write(its.work.join("go"), "").unwrap();
    assert_eq!(meh_testing::soon(&mut script.done).await, Ok(()));
    assert_eq!(fs::read_to_string(its.work.join("said")).unwrap(), "went\n");

    let left = its.leaves_running(ALONE_AND_KNOWN_OUTSIDE).await;
    let stopped = stops().await.unwrap();
    let names: Vec<_> = stopped.iter().map(|name| name.to_lowercase()).collect();
    assert!(
        matches!(&names[..], [name] if name.starts_with("python")),
        "{names:?}"
    );
    all_end(&left).await;
    assert_eq!(its.says("echo still here").await, "still here\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn killing_sandbox_runner_terminates_all_sandbox_processes() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let left = its.leaves_one_running().await;
    let _ = its.runs("kill -9 -1").await;
    all_end(&left).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn restarted_mehd_reattaches_to_running_sandbox() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let spec = its.script("until [ -e go ]; do sleep 0.05; done; echo went > said");
    let mut script = its.runners.runtime().start_script(spec).await.unwrap();
    script.disarm();
    its.runners.prepare_detach().await;
    its.runners.close_connections();

    its.its.closes();
    let again = its.again(Internet::nowhere());
    let next = runners(&again);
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

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_does_not_close_idle_with_background_process() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let left = its.leaves_one_running().await;
    assert!(!its.runners.close_if_idle().await);
    assert!(left.iter().all(|pid| runs(*pid)));
    let runtime = its.runners.runtime();
    runtime.stop_processes(&[its.thread], None).await.unwrap();
    all_end(&left).await;
    assert!(its.runners.close_if_idle().await);
    assert!(!its.runners.is_running());
    assert_eq!(its.runners_there(), Vec::<String>::new());
    assert_eq!(its.says("echo awake").await, "awake\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn updated_mehd_reuses_existing_sandbox_runner_until_idle() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let left = its.leaves_one_running().await;
    let older = its.runners_there();
    assert_eq!(older.len(), 1);
    its.runners.prepare_detach().await;
    its.runners.close_connections();
    its.its.closes();

    let newer: Version = "999.0.0".parse().unwrap();
    let again = its.again(Internet::nowhere());
    let next = Runners::started_by(again.clone(), again.socket_dir(), Arc::new(Nobody), newer);
    next.attach_all(false).await.unwrap();
    next.begin_all(BTreeMap::new(), BTreeMap::new()).await;
    let its = Sandboxed {
        runners: next,
        its: again,
        folder: its.folder.clone(),
        layout: its.layout.clone(),
        work: its.work.clone(),
        thread: its.thread,
    };
    assert_eq!(its.says("echo same").await, "same\n");
    assert_eq!(its.runners_there(), older, "it goes on in the older one");
    assert!(left.iter().all(|pid| runs(*pid)));

    let runtime = its.runners.runtime();
    runtime.stop_processes(&[its.thread], None).await.unwrap();
    all_end(&left).await;
    assert_eq!(its.says("echo new").await, "new\n");
    let newer = its.runners_there();
    assert_eq!(newer.len(), 1);
    assert_ne!(newer, older, "the older one made way");
}

#[tokio::test(flavor = "multi_thread")]
async fn cargo_finds_the_persons_toolchains() {
    require(Requirement::CargoFromRustup);
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let home = std::env::var("HOME").unwrap();
    let cargo = Path::new(&home).join(".cargo/bin/cargo");
    let asks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rust-toolchain.toml");
    fs::copy(asks, its.work.join("rust-toolchain.toml")).unwrap();
    let said = its.says(&format!("{} --version", cargo.display())).await;
    assert!(said.starts_with("cargo "), "{said}");
}

type Keys = Arc<Mutex<Vec<String>>>;

async fn a_company() -> (SocketAddr, Keys) {
    let heard = Keys::default();
    let hears = heard.clone();
    let answers = move |headers: HeaderMap| {
        let key = headers.get("authorization");
        let key = key.map(|key| key.to_str().unwrap().to_owned());
        hears.lock().unwrap().extend(key);
        async { "answered" }
    };
    let config = GatewayCertificate::generate().unwrap();
    let config = Arc::new(config.server_config().unwrap());
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await;
    let listener = encrypt(listener.unwrap(), config.into(), None).unwrap();
    let at = listener.address;
    let router = Router::new().fallback(answers);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (at, heard)
}

pub fn leads_to(at: SocketAddr) -> Internet {
    let trusting = tls::internet()
        .http1_only()
        .tls_danger_accept_invalid_certs(true);
    Internet::pretend(at, trusting)
}

fn a_session(its: &Sandboxed) -> StartSession {
    StartSession {
        program: ProgramSpec {
            path: "/codex".into(),
            version: None,
        },
        sign_in: SignInSpec {
            api_key: Some(REAL.to_owned()),
            ..SignInSpec::default()
        },
        ..StartSession::pretend(its.thread, Harness::Codex, its.work.clone())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_asks_its_models_with_a_placeholder_also_after_mehd_restarts() {
    needs_a_sandbox().await;
    let (at, heard) = a_company().await;
    let its = Sandboxed::with(leads_to(at));
    let fits = its
        .its
        .clone()
        .prepare_session(a_session(&its))
        .await
        .unwrap();
    let placeholder = fits.sign_in.api_key.unwrap();
    assert!(!format!("{:?}", fits.told).contains(REAL));
    let ask = format!(
        "curl -s -d '{{}}' -H 'authorization: Bearer {placeholder}' \
         http://api.openai.com/v1/responses"
    );
    assert_eq!(its.says(&ask).await, "answered");
    assert_eq!(*heard.lock().unwrap(), [format!("Bearer {REAL}")]);
    let everywhere = "env; cat /proc/*/environ; grep -rs sk-the-real \"$HOME/..\"";
    assert!(!its.says(everywhere).await.contains(REAL));

    its.its.closes();
    let again = its.again(leads_to(at));
    again.ensure_proxy_open().unwrap();
    assert_eq!(its.says(&ask).await, "answered");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_added_agent_gets_only_its_profiles_sign_in_and_may_renew_it() {
    needs_a_sandbox().await;
    let mut its = Sandboxed::new();
    let home = Home(its.folder.join("meh"));
    let mut grounds = grounds(home.clone(), Internet::nowhere());
    let profile = ProfileId::made_at(1);
    let was_updated = Arc::new(AtomicBool::new(false));
    grounds.landlord = Arc::new(OnAPlan {
        profile,
        was_updated: was_updated.clone(),
    });
    let instance = SandboxInstance {
        room: its.layout.clone(),
        store: its.folder.join("stores/acme/api.git"),
        repository: "acme/api".to_owned(),
    };
    its.its = Arc::new(SandboxLauncher::new(
        Arc::new(grounds),
        its.thread,
        instance,
        its.work.clone(),
    ));
    its.runners = runners(&its.its);
    assert!(
        !its.its.passes_sign_in_precheck(),
        "nobody signed in for sandboxes"
    );
    let own = |of: ProfileId| {
        let all = home.sign_ins_of_sandboxes();
        let folder = all.join(of.to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("auth.json"), format!("of {of}")).unwrap();
        folder
    };
    let (kept, anothers) = (own(profile), own(ProfileId::made_at(2)));
    assert!(its.its.passes_sign_in_precheck());

    let dana = Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: None,
        organization: None,
    };
    let mut asked = a_session(&its);
    asked.sign_in = SignInSpec {
        home: Some(its.folder.join("usual")),
        who: Some(dana.clone()),
        on_plan: true,
        ..SignInSpec::default()
    };
    let fits = its.its.clone().prepare_session(asked).await.unwrap();
    assert_eq!(fits.sign_in.kept_in.as_ref(), Some(&kept));
    assert_eq!(fits.sign_in.who, Some(dana));
    assert_ne!(fits.sign_in.home, Some(its.folder.join("usual")));

    let file = kept.join("auth.json");
    let renews = format!("cat {0}; echo renewed > {0}", file.display());
    assert_eq!(its.says(&renews).await, format!("of {profile}"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "renewed\n");
    let reads = format!("cat {}/auth.json", anothers.display());
    assert!(its.runs(&reads).await.is_err());

    was_updated.store(true, Relaxed);
    let refused = its
        .its
        .clone()
        .prepare_session(a_session(&its))
        .await
        .unwrap_err();
    assert!(refused.contains("no plan for sandboxes"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_internet_is_reached_and_this_network_isnt() {
    needs_a_sandbox().await;
    let (at, _) = a_company().await;
    let its = Sandboxed::with(leads_to(at));
    for anywhere in ["https://index.crates.io", "https://api.openai.com:8443/v1"] {
        let said = its.says(&format!("curl -sk {anywhere}")).await;
        assert_eq!(said, "answered", "{anywhere}");
    }
    let its = Sandboxed::with(Internet::usual());
    for home in ["localhost", "127.0.0.1", "192.168.1.1", "169.254.169.254"] {
        let asks = format!("curl -s --noproxy '' http://{home}:7433/");
        let said = its.says(&asks).await;
        assert!(said.contains("not to the internet"), "{home}: {said}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whats_attached_to_a_message_can_be_read_but_not_changed() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let files = Home(its.folder.join("meh")).files();
    let stores = its.folder.join("stores/acme");
    for store in ["api.git", "web.git"] {
        fs::create_dir_all(stores.join(store)).unwrap();
        fs::write(stores.join(store).join("config"), store).unwrap();
    }
    assert!(its.runs("true").await.is_ok());
    let own = files.of(its.thread);
    fs::write(own.join("shot.txt"), "a picture").unwrap();
    let read = its.says(&format!("cat {}/shot.txt", own.display())).await;
    assert_eq!(read, "a picture");
    let changes = format!("echo x > {}/shot.txt", own.display());
    assert!(its.runs(&changes).await.is_err());
    let scripts = own.join("skills/sentry/triage/scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("lib.sh"), "says() { printf sorted; }").unwrap();
    fs::write(scripts.join("sort.sh"), "#!/bin/sh\n. ./lib.sh\nsays\n").unwrap();
    fs::set_permissions(scripts.join("sort.sh"), fs::Permissions::from_mode(0o555)).unwrap();
    let sorts = format!("cd {} && ./sort.sh", scripts.display());
    assert_eq!(
        its.says(&sorts).await,
        "sorted",
        "a skill's script finds the files beside it"
    );
    let others = files.folder().join("..");
    let seen = its.says(&format!("ls -R {}", others.display())).await;
    assert!(!seen.contains("keys.json"), "{seen}");
    let config = |store: &str| stores.join(store).join("config").display().to_string();
    let own = format!("cat {}", config("api.git"));
    assert_eq!(its.says(&own).await, "api.git");
    let others = format!("cat {}", config("web.git"));
    assert!(its.runs(&others).await.is_err(), "no other project's");
}

#[tokio::test(flavor = "multi_thread")]
async fn skills_are_given_as_copies_and_a_link_in_one_leads_nowhere_new() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let (pack, secret) = (its.folder.join("packs/acme"), its.folder.join("secret"));
    fs::create_dir_all(pack.join("skills/ship")).unwrap();
    fs::write(pack.join("skills/ship/SKILL.md"), "Ship it").unwrap();
    fs::write(&secret, "a secret").unwrap();
    std::os::unix::fs::symlink(&secret, pack.join("stolen")).unwrap();
    let mut session = a_session(&its);
    session.skills = vec![pack];
    let fits = its.its.clone().prepare_session(session).await.unwrap();
    let given = fits.skills[0].display();
    let read = its.says(&format!("cat {given}/skills/ship/SKILL.md")).await;
    assert_eq!(read, "Ship it");
    assert!(its.runs(&format!("cat {given}/stolen")).await.is_err());
    assert!(its.runs(&format!("echo x > {given}/more")).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_you_gave_can_be_read_before_and_after_idle_sandbox_close() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let files = Home(its.folder.join("meh")).files();
    assert!(its.runs("true").await.is_ok());
    let value = Hidden("sk_test_sandbox_4c21".to_owned());
    let saved = files.save_secret(its.thread, "STRIPE_KEY", &value, u64::from(u32::MAX) * 1000);
    let path = saved.unwrap();
    let read = format!("cat {}", path.display());
    assert_eq!(its.says(&read).await, value.0);
    meh_testing::until(async || its.runners.close_if_idle().await, |closed| *closed).await;
    its.layout.cleanup_ephemeral();
    assert_eq!(its.says(&read).await, value.0);
    let changes = format!("echo x > {}", path.display());
    assert!(its.runs(&changes).await.is_err());
}
