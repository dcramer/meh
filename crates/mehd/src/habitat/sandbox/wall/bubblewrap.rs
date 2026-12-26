use super::{Behind, Raised, Runs, Wall, WayOut};
use crate::{
    adapter::Reply,
    agent_socket::bind_unix,
    habitat::sandbox::{egress_proxy::ProxyListener, layout::SandboxLayout},
    host_environment,
    patience::output_within,
    private,
    process::Process,
    processes::{Environment, is_served_beside},
    runner::relay,
    temp_dir::TempDir,
};
use meh_link::habitat::WhyNot;
use meh_proto::id::ThreadId;
use rustix::{
    fs::{MemfdFlags, memfd_create},
    io::Errno,
    process::{Pid, Signal, kill_process, test_kill_process},
};
use serde::Deserialize;
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::FileExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};

const PROGRAM: &str = "bwrap";
const SETS: &str = "--setenv";
const TEMPORARY: &str = "/tmp";
const WITHIN: Duration = Duration::from_secs(10);
const BETWEEN_LOOKS: Duration = Duration::from_millis(20);
const LONGEST_INFO: usize = 4096;
const OF_THE_SYSTEM: [&str; 3] = ["/opt/google", "/home/linuxbrew/.linuxbrew", "/nix/store"];
const OF_ETC: [&str; 20] = [
    "alternatives",
    "ca-certificates",
    "crypto-policies",
    "fonts",
    "group",
    "hosts",
    "java",
    "ld.so.cache",
    "ld.so.conf",
    "ld.so.conf.d",
    "locale.conf",
    "localtime",
    "mime.types",
    "nsswitch.conf",
    "os-release",
    "passwd",
    "pki",
    "protocols",
    "services",
    "ssl",
];

const RESTRICTS: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const LETS_IT: &str = "printf '%s\\n' 'abi <abi/4.0>,' 'include <tunables/global>' \
'profile bwrap /usr/bin/bwrap flags=(unconfined) { userns, }' \
| sudo tee /etc/apparmor.d/bwrap >/dev/null && sudo apparmor_parser -r /etc/apparmor.d/bwrap";
const INSTALLS: [(&str, &str); 4] = [
    ("/usr/bin/apt-get", "sudo apt-get install -y bubblewrap"),
    ("/usr/bin/dnf", "sudo dnf install -y bubblewrap"),
    ("/usr/bin/pacman", "sudo pacman -S --noconfirm bubblewrap"),
    ("/usr/bin/zypper", "sudo zypper install -y bubblewrap"),
];

#[derive(Clone, Copy)]
enum Lacks {
    Program,
    Leave,
}

fn lacks(what: Lacks) -> WhyNot {
    match what {
        Lacks::Leave => WhyNot {
            why: "Run this there once. It needs your password".to_owned(),
            command: Some(LETS_IT.to_owned()),
        },
        Lacks::Program => {
            let mut all = INSTALLS.iter();
            let installs = all.find(|(with, _)| Path::new(with).exists());
            WhyNot {
                why: "It needs bubblewrap, which installs with your password".to_owned(),
                command: installs.map(|(_, command)| (*command).to_owned()),
            }
        }
    }
}

#[derive(Deserialize)]
struct Info {
    #[serde(rename = "child-pid")]
    child_pid: u32,
}

#[derive(Default)]
struct Mounts {
    all: Vec<OsString>,
    opened: Vec<PathBuf>,
}

impl Mounts {
    fn add<const N: usize>(&mut self, all: [&OsStr; N]) {
        self.all.extend(all.map(OsStr::to_owned));
    }

    fn flag(&mut self, flag: &str) {
        self.all.push(flag.into());
    }

    fn empty(&mut self, at: &Path) {
        self.add(["--tmpfs".as_ref(), at.as_ref()]);
    }

    fn reads(&mut self, path: &Path) {
        let Ok(really) = path.canonicalize() else {
            return;
        };
        if !self.is_open(&really) {
            self.add(["--ro-bind".as_ref(), really.as_ref(), really.as_ref()]);
            self.opened.push(really.clone());
        }
        if !self.is_open(path) {
            self.add(["--symlink".as_ref(), really.as_ref(), path.as_ref()]);
            self.opened.push(path.to_owned());
        }
    }

    fn is_open(&self, path: &Path) -> bool {
        self.opened.iter().any(|it| path.starts_with(it))
    }

    fn writes(&mut self, path: &Path) {
        self.add(["--bind".as_ref(), path.as_ref(), path.as_ref()]);
    }

    fn system(&mut self) {
        self.reads("/usr".as_ref());
        for name in ["bin", "sbin", "lib", "lib32", "lib64", "libx32"] {
            let at = Path::new("/").join(name);
            match fs::read_link(&at) {
                Ok(to) => {
                    self.add(["--symlink".as_ref(), to.as_ref(), at.as_ref()]);
                    self.opened.push(at);
                }
                Err(_) => self.reads(&at),
            }
        }
        for name in OF_ETC {
            let at = Path::new("/etc").join(name);
            if at.exists() {
                self.add(["--ro-bind".as_ref(), at.as_ref(), at.as_ref()]);
            }
        }
        for path in OF_THE_SYSTEM {
            self.reads(path.as_ref());
        }
        self.add(["--proc".as_ref(), "/proc".as_ref()]);
        self.add(["--dev".as_ref(), "/dev".as_ref()]);
        self.empty("/run".as_ref());
        self.empty("/var".as_ref());
        self.add(["--dir".as_ref(), "/var/tmp".as_ref()]);
    }
}

fn arguments(behind: &Behind, home: &Path) -> Vec<OsString> {
    let mut its = Mounts::default();
    for flag in ["--unshare-all", "--as-pid-1", "--new-session", "--clearenv"] {
        its.flag(flag);
    }
    its.add(["--hostname".as_ref(), "sandbox".as_ref()]);
    its.system();
    let temporary = behind.room.tmp_dir();
    its.add(["--bind".as_ref(), temporary.as_ref(), TEMPORARY.as_ref()]);
    its.empty(home);
    for path in &behind.reads {
        its.reads(path);
    }
    let layout = &behind.room;
    its.writes(&behind.work);
    its.writes(&layout.inside_dir());
    for path in &behind.writes {
        its.writes(path);
    }
    for path in [layout.proxy_dir(), layout.shared_dir()] {
        its.add(["--ro-bind".as_ref(), path.as_ref(), path.as_ref()]);
    }
    for (key, value) in &behind.environment {
        its.add([SETS.as_ref(), key.as_ref(), value.as_ref()]);
    }
    its.add(["--chdir".as_ref(), behind.work.as_ref()]);
    its.add(["--remount-ro".as_ref(), "/".as_ref()]);
    its.flag("--");
    its.all
}

fn unless_gone<T>(read: io::Result<T>) -> io::Result<Option<T>> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) if error.raw_os_error() == Some(Errno::SRCH.raw_os_error()) => Ok(None),
        Err(error) => Err(error),
    }
}

fn first_behind(file: &Path) -> io::Result<Option<Pid>> {
    let name = file.file_name().and_then(OsStr::to_str);
    let id = name.and_then(|name| name.strip_prefix("r-")?.strip_suffix(".pid"));
    let Some(id) = id else {
        return Ok(None);
    };
    let said = unless_gone(fs::read_to_string(file))?;
    let Some(pid) = said.and_then(|said| said.trim().parse().ok()) else {
        return Ok(None);
    };
    let command = match fs::read(format!("/proc/{pid}/cmdline")) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(None),
        command => unless_gone(command)?.unwrap_or_default(),
    };
    let mut words = command.split(|byte| *byte == 0);
    let is_it = words.any(|word| word == id.as_bytes());
    Ok(Pid::from_raw(pid).filter(|_| is_it))
}

fn left_in(layout: &SandboxLayout) -> io::Result<Vec<Pid>> {
    let mut left = vec![];
    for entry in unless_gone(fs::read_dir(layout.sockets_dir()))?
        .into_iter()
        .flatten()
    {
        left.extend(first_behind(&entry?.path())?);
    }
    Ok(left)
}

pub struct Bubblewrap {
    pub home: PathBuf,
}

fn takes_info_also_once_nobody_reads_it() -> io::Result<fs::File> {
    Ok(memfd_create("info", MemfdFlags::CLOEXEC)?.into())
}

async fn info_from(said: &fs::File, starter: &mut Child) -> Option<Info> {
    let mut whole = [0; LONGEST_INFO];
    loop {
        let has_ended = !matches!(starter.try_wait(), Ok(None));
        let length = said.read_at(&mut whole, 0).ok()?;
        if let Ok(info) = serde_json::from_slice(&whole[..length]) {
            return Some(info);
        }
        if has_ended {
            return None;
        }
        sleep(BETWEEN_LOOKS).await;
    }
}

impl Bubblewrap {
    async fn raises(&self, behind: &Behind, runs: Runs) -> Result<Raised, String> {
        let complaints = behind.room.stderr_log();
        let complains = fs::File::create(&complaints).map_err(|error| error.to_string())?;
        let info = takes_info_also_once_nobody_reads_it().map_err(|error| error.to_string())?;
        let says = info.try_clone().map_err(|error| error.to_string())?;
        let mut command = Command::new(PROGRAM);
        command
            .args(["--info-fd", "1"])
            .args(arguments(behind, &self.home))
            .args(&runs.command)
            .stdin(Stdio::from(runs.listens_on))
            .stdout(says)
            .stderr(complains)
            .process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("couldn't start {PROGRAM}: {error}"))?;
        let starter = child.id().unwrap_or_default();
        if let Ok(Some(info)) = timeout(WITHIN, info_from(&info, &mut child)).await {
            return Ok(Raised {
                starter,
                first: info.child_pid,
            });
        }
        Process::new(child).end().await;
        let why = fs::read_to_string(&complaints).unwrap_or_default();
        Err(format!("the sandbox didn't start: {}", why.trim()))
    }
}

fn nothing_behind(folder: &Path) -> io::Result<Behind> {
    let room = SandboxLayout::for_thread(folder, ThreadId::made_at(1));
    let work = folder.join("work");
    room.create_dirs()?;
    fs::create_dir(&work)?;
    Ok(Behind {
        room,
        work,
        reads: vec![],
        writes: vec![],
        port: None,
        environment: Environment::default(),
    })
}

impl Wall for Bubblewrap {
    fn first_part(&self) -> &'static str {
        "--room"
    }

    fn check(&self) -> Reply<'_, (), WhyNot> {
        Box::pin(async {
            if host_environment::is_wsl() {
                return Err("Sandboxes don't work in WSL yet".into());
            }
            let said = |error: io::Error| WhyNot::from(error.to_string());
            let temp_dir = TempDir::new().map_err(said)?;
            let behind = nothing_behind(&temp_dir).map_err(said)?;
            let mut command = std::process::Command::new(PROGRAM);
            command
                .args(arguments(&behind, &self.home))
                .arg("/usr/bin/true")
                .stdin(Stdio::null());
            let tries = move || output_within(WITHIN, &mut command);
            let done = meh_telemetry::blocking(tries).await;
            let done = done.map_err(|error| WhyNot::from(error.to_string()))?;
            let done = done.ok_or("bubblewrap doesn't answer")?;
            let done = done.map_err(|_| lacks(Lacks::Program))?;
            if done.status.code().is_none() {
                return Err("bubblewrap doesn't answer".into());
            }
            if done.status.success() {
                return Ok(());
            }
            let is_kept_from_it = fs::read_to_string(RESTRICTS).is_ok_and(|its| its.trim() == "1");
            Err(match is_kept_from_it {
                true => lacks(Lacks::Leave),
                false => {
                    let why = String::from_utf8_lossy(&done.stderr);
                    format!("Bubblewrap can't make one: {}", why.trim()).into()
                }
            })
        })
    }

    fn opens(&self, layout: &SandboxLayout) -> io::Result<WayOut> {
        let at = layout.proxy_dir().join("out.sock");
        let dialled_at = layout.proxy_dir().join(relay::DIALLED);
        for socket in [&at, &dialled_at] {
            private::remove(socket)?;
        }
        Ok(WayOut {
            listens: ProxyListener::Unix(bind_unix(&at)?),
            port: relay::PORT,
            relays_to: Some(at),
            dialled_at: Some(dialled_at),
        })
    }

    fn path(&self, _: &SandboxLayout, _: &[PathBuf], given: String) -> String {
        given
    }

    fn temporary(&self, _: &SandboxLayout) -> PathBuf {
        TEMPORARY.into()
    }

    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised> {
        Box::pin(self.raises(behind, runs))
    }

    fn ends<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()> {
        Box::pin(async {
            let left = left_in(layout).map_err(|error| error.to_string())?;
            for pid in &left {
                let _ = kill_process(*pid, Signal::KILL);
            }
            let ends = async {
                while left.iter().any(|pid| test_kill_process(*pid).is_ok()) {
                    sleep(BETWEEN_LOOKS).await;
                }
            };
            let ended = timeout(WITHIN, ends).await;
            ended.map_err(|_| "a sandbox doesn't end".to_owned())
        })
    }

    fn serves(&self, layout: &SandboxLayout, port: u16) -> io::Result<bool> {
        for first in left_in(layout)? {
            let is_served = is_served_beside(first.as_raw_pid(), port);
            if left_in(layout)?.contains(&first) && is_served? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn runner_behind(&self, first: u32) -> u32 {
        let oldest = fs::read_to_string(format!("/proc/{first}/task/{first}/children"));
        let oldest = oldest
            .ok()
            .and_then(|all| all.split(' ').next()?.parse().ok());
        oldest.unwrap_or(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::is_there_under;
    use meh_testing::{Need, needs};
    use std::task::{Context, Waker};

    #[tokio::test]
    async fn one_nobody_waits_for_anymore_still_ends() {
        needs(Need::Sandboxes);
        let folder = meh_testing::Folder::new();
        let wall = Bubblewrap {
            home: folder.join("home"),
        };
        wall.check().await.unwrap();
        let behind = nothing_behind(&folder).unwrap();
        let runs = Runs {
            command: vec!["/usr/bin/true".into()],
            listens_on: fs::File::open("/dev/null").unwrap().into(),
        };
        let mut raises = wall.raise(&behind, runs);
        let _begun = raises
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        drop(raises);
        meh_testing::until(
            async || is_there_under(std::process::id()),
            |is_there| !is_there,
        )
        .await;
    }
}
