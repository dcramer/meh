use super::{Sandboxed, all_end, grounds, needs_a_sandbox, runners, who_works_in};
use meh_daemon_common::{home::Home, internet::Internet};
use meh_proto::id::ThreadId;
use mehd::{
    habitat::{
        SandboxInstance,
        sandbox::{Grounds, SandboxLauncher, restrict_macos_keychain_lookups},
    },
    runner::{multi_runtime::SandboxHandle, starting::Starts},
};
use rustix::process::{Pid, Resource, Rlimit, Signal, getrlimit, kill_process, setrlimit};
use std::{
    fs,
    net::{Ipv4Addr, TcpListener, UdpSocket},
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

const LISTENS: &str = "import socket
one = socket.create_server(('127.0.0.1', 0))
print(one.getsockname()[1], flush=True)";
const WHICH_PYTHON: &str = "import pathlib, sys
print(pathlib.Path(sys.executable).resolve(strict=True))
print(sys.base_prefix)";
fn links_into(its: &Sandboxed) -> Vec<PathBuf> {
    let folders = ["DARWIN_USER_TEMP_DIR", "DARWIN_USER_CACHE_DIR"].map(|name| {
        let said = Command::new("getconf").arg(name).output().unwrap();
        PathBuf::from(String::from_utf8(said.stdout).unwrap().trim())
    });
    let all = folders
        .iter()
        .flat_map(|folder| fs::read_dir(folder).unwrap());
    let all = all.flatten().map(|entry| entry.path());
    let inside = its.layout.inside_dir().canonicalize().unwrap();
    all.filter(|path| fs::read_link(path).is_ok_and(|to| to.starts_with(&inside)))
        .collect()
}

const WITH_A_MACRO: &str = "import Observation
@Observable class Its { var word = \"went well\" }
print(Its().word)
";
const NOT_THERE: &str = "meh.made.up";
const BLOCKS: std::ops::Range<u16> = 30_000..49_152;

#[tokio::test(flavor = "multi_thread")]
async fn ephemeral_binds_allocate_from_sandbox_port_block_across_shells() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    fs::write(its.work.join("listens.py"), LISTENS).unwrap();
    fs::write(its.work.join("all"), "it:\n\tpython3 listens.py\n").unwrap();
    let ways = [
        "python3 listens.py",
        "bash -c 'python3 listens.py'",
        "zsh -c 'python3 listens.py'",
        "/usr/bin/env python3 listens.py",
        "make -s -f all it",
    ];
    let mut ports = vec![];
    for way in ways {
        let said = its.says(way).await;
        let port = said.trim().parse::<u16>();
        ports.push(port.unwrap_or_else(|_| panic!("{way}: {said}")));
    }
    assert!(ports.iter().all(|port| BLOCKS.contains(port)), "{ports:?}");
    ports.dedup();
    assert_eq!(ports.len(), ways.len(), "it takes them in turn");
}

#[tokio::test(flavor = "multi_thread")]
async fn unused_port_in_sandbox_port_block_stays_free() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let first = its.says("echo ${MEH_PORTS%%+*}").await;
    let first = first.trim().parse::<u16>().unwrap();
    TcpListener::bind((Ipv4Addr::UNSPECIFIED, first)).unwrap();
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, first)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mehd_can_open_more_files_than_launchd_lets_it() {
    const OF_LAUNCHD: u64 = 256;
    needs_a_sandbox().await;
    let limit = getrlimit(Resource::Nofile);
    let current = Some(OF_LAUNCHD);
    setrlimit(Resource::Nofile, Rlimit { current, ..limit }).unwrap();
    let said = Sandboxed::new().says("ulimit -n").await;
    assert!(said.trim().parse::<u64>().unwrap() > OF_LAUNCHD, "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_sandboxes_cannot_reach_each_others_ports_proxy_or_processes() {
    needs_a_sandbox().await;
    let (one, other) = (Sandboxed::new(), Sandboxed::new());
    let serves = "echo served > index.html
        nohup python3 -u -m http.server 0 --bind 127.0.0.1 > log 2>&1 &
        until grep -o 'port [0-9]*' log; do sleep 0.05; done";
    let said = one.says(serves).await;
    let port = said.trim().rsplit(' ').next().unwrap().to_owned();
    let asks = format!("curl -s --noproxy '*' http://127.0.0.1:{port}/");
    assert_eq!(one.says(&asks).await, "served\n");
    assert!(other.runs(&asks).await.is_err());
    let proxy_port = one.says("echo ${http_proxy##*:}").await;
    let knocks = |port: &str| format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{}'", port.trim());
    assert!(one.runs(&knocks(&proxy_port)).await.is_ok());
    assert!(other.runs(&knocks(&proxy_port)).await.is_err());
    let theirs = who_works_in(&one.work);
    for pid in &theirs {
        assert!(other.runs(&format!("kill -0 {pid}")).await.is_err());
    }
    assert_eq!(links_into(&one).len(), 2);
    one.runners.shutdown_all().await;
    all_end(&theirs).await;
    meh_testing::until(|| async { links_into(&one).len() }, |left| *left == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_keeps_same_proxy_port_after_mehd_restart() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let proxy_port = its.says("echo ${http_proxy##*:}").await;
    let port = proxy_port.trim().parse::<u16>().unwrap();
    assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err());
    its.its.closes();
    let again = its.again(Internet::nowhere());
    again.ensure_proxy_open().unwrap();
    assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err());
    let kept = its
        .layout
        .isolation_dir()
        .join("kept.json")
        .display()
        .to_string();
    assert!(its.runs(&format!("cat {kept}")).await.is_err());
    assert!(its.runs(&format!("echo x > {kept}")).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn restarted_mehd_cleans_up_sandbox_processes_after_guard_killed() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let left = its.leaves_one_running().await;
    let guard = fs::read_dir(its.its.socket_dir()).unwrap().flatten();
    let mut guard = guard.filter(|file| file.path().extension().is_some_and(|it| it == "pid"));
    let guard = fs::read_to_string(guard.next().unwrap().path()).unwrap();
    let guard = Pid::from_raw(guard.trim().parse().unwrap()).unwrap();
    kill_process(guard, Signal::KILL).unwrap();
    assert!(left.iter().any(|pid| super::runs(*pid)));

    let next = its.again(Internet::nowhere());
    assert_eq!(links_into(&its).len(), 2);
    next.clears().await.unwrap();
    all_end(&left).await;
    assert!(links_into(&its).is_empty());
    let kept = fs::read_dir(its.layout.isolation_dir()).unwrap().flatten();
    let kept: Vec<_> = kept.map(|entry| entry.file_name()).collect();
    assert_eq!(kept, ["kept.json"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn swift_runs_macros_also_when_xcode_starts_it_without_a_temporary_folder() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    fs::write(its.work.join("main.swift"), WITH_A_MACRO).unwrap();
    for swift in [
        "swiftc",
        "env -i HOME=$HOME $(sed -n 's/^SWIFT_EXEC = //p' $XCODE_XCCONFIG_FILE) -sdk $SDKROOT",
    ] {
        let builds = format!("{swift} -o its main.swift && ./its && rm its");
        assert_eq!(its.says(&builds).await, "went well\n", "{swift}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unreadable_directories_are_stripped_from_sandbox_path() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let hidden = its.folder.join("hidden");
    fs::create_dir(&hidden).unwrap();
    let given = format!("{}:/nowhere/bin:/usr/bin:/bin", hidden.display());
    let path = its.its.rewrite_path(given);
    let (own, others) = path.split_once(':').unwrap();
    assert!(own.ends_with("on-a-mac/bin"), "{path}");
    assert!(others.ends_with("/usr/bin:/bin"), "{path}");
    assert!(!others.contains("hidden") && !others.contains("nowhere"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_uses_same_python_binary_as_host() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let path = its.says("printf %s \"${PATH#*:}\"").await;
    fs::write(its.work.join("which.py"), WHICH_PYTHON).unwrap();
    let mut outside = Command::new("python3");
    let outside = outside.env_clear().env("PATH", path).arg("which.py");
    let outside = outside.current_dir(&its.work).output().unwrap();
    assert!(outside.status.success(), "{outside:?}");
    let outside = String::from_utf8(outside.stdout).unwrap();
    assert_eq!(its.says("python3 which.py").await, outside);
}

#[tokio::test(flavor = "multi_thread")]
async fn system_git_works_inside_sandbox_with_empty_env() {
    needs_a_sandbox().await;
    let git = "/usr/bin/git --version";
    let outside = Command::new("/bin/sh").args(["-c", git]).output().unwrap();
    let version = String::from_utf8(outside.stdout).unwrap();
    let its = Sandboxed::new();
    for way in [git.to_owned(), format!("env -i {git}")] {
        assert_eq!(its.says(&way).await, version, "{way}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_starts_through_chained_mehd_symlinks() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let built = Path::new(env!("CARGO_BIN_EXE_mehd")).parent().unwrap();
    symlink(built, its.folder.join("built")).unwrap();
    let program = its.folder.join("mehd");
    symlink("built/mehd", &program).unwrap();
    let grounds = Grounds {
        program,
        ..grounds(Home(its.folder.join("meh")), Internet::nowhere())
    };
    let instance = SandboxInstance {
        room: its.layout.clone(),
        store: its.folder.join("store"),
        repository: "acme/api".to_owned(),
    };
    let launcher = SandboxLauncher::new(Arc::new(grounds), its.thread, instance, its.work.clone());
    let runners = runners(&Arc::new(launcher));
    let script = runners.runtime().start_script(its.script("true")).await;
    (&mut script.unwrap().done).await.unwrap();
    runners.shutdown_all().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sandbox_reads_trusted_macos_root_certs_read_only() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    for name in ["SSL_CERT_FILE", "GIT_SSL_CAINFO", "CARGO_HTTP_CAINFO"] {
        let lists = format!(
            "openssl crl2pkcs7 -nocrl -certfile ${name} | openssl pkcs7 -print_certs -noout"
        );
        let said = its.says(&lists).await;
        assert!(said.contains("ISRG Root X1"), "{name}: {said}");
        assert!(!said.contains("Code Signing"), "{name}: {said}");
        let adds = its.says(&format!("echo >> ${name}")).await;
        assert!(adds.contains("Operation not permitted"), "{name}: {adds}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_macs_own_services_are_refused() {
    needs_a_sandbox().await;
    let its = Sandboxed::new();
    let label = format!("tools.meh.test.{}", ThreadId::made_at(1)).to_lowercase();
    for asks in [
        "pbpaste".to_owned(),
        "xcrun simctl list devices".to_owned(),
        format!("launchctl submit -l {label} -- /usr/bin/true"),
        "ps ax".to_owned(),
    ] {
        assert!(its.runs(&asks).await.is_err(), "{asks}");
    }
    let gives = "echo out > /dev/stdout; cat <(echo a substitution)";
    let said = its.says(&format!("bash -c '{gives}' | cat")).await;
    assert_eq!(said, "out\na substitution\n");
}

fn away_from_it(command: &[&str]) -> [String; 2] {
    let command = command.iter().map(|word| (*word).to_owned()).collect();
    let command = restrict_macos_keychain_lookups(command);
    let said = Command::new(&command[0]).args(&command[1..]).output();
    let said = said.unwrap();
    [said.stdout, said.stderr].map(|it| String::from_utf8(it).unwrap())
}

#[test]
fn what_runs_away_from_the_keychain_doesnt_get_it_and_cant_make_macos_ask_for_it() {
    let [_, why] = away_from_it(&["security", "find-generic-password", "-s", NOT_THERE]);
    assert!(why.contains("CreateFromAttributes"), "only missing: {why}");
    let [answer, _] = away_from_it(&["security", "authorize", NOT_THERE]);
    assert_eq!(answer, "", "macOS would ask");
    let [answer, _] = away_from_it(&["git", "--version"]);
    assert!(answer.starts_with("git version"), "{answer}");
}
