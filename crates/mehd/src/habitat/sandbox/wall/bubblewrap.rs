use super::{Behind, Raised, Runs, Wall, WayOut};
use crate::{
    adapter::Reply,
    door::bind_unix,
    habitat::sandbox::{door::Listens, room::Room},
    pc, private,
    processes::Environment,
    runner::relay,
    scratch::Scratch,
};
use meh_link::habitat::WhyNot;
use meh_proto::id::ThreadId;
use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use serde::Deserialize;
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    time::{sleep, timeout},
};

const PROGRAM: &str = "bwrap";
const SETS: &str = "--setenv";
const TEMPORARY: &str = "/tmp";
const WITHIN: Duration = Duration::from_secs(10);
const BETWEEN_LOOKS: Duration = Duration::from_millis(20);
const LONGEST_INFO: u64 = 4096;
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
    its.add(["--info-fd".as_ref(), "1".as_ref()]);
    its.system();
    let temporary = behind.room.temporary();
    its.add(["--bind".as_ref(), temporary.as_ref(), TEMPORARY.as_ref()]);
    its.empty(home);
    for path in &behind.reads {
        its.reads(path);
    }
    let room = &behind.room;
    its.writes(&behind.work);
    its.writes(&room.inside());
    for path in &behind.writes {
        its.writes(path);
    }
    for path in [room.doors(), room.given()] {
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

fn left_in(room: &Room) -> Vec<Pid> {
    let all = fs::read_dir(room.sockets()).into_iter().flatten().flatten();
    let its_first = |file: PathBuf| {
        let id = file.file_name()?.to_str()?.strip_prefix("r-")?;
        let id = id.strip_suffix(".pid")?;
        let pid: i32 = fs::read_to_string(&file).ok()?.trim().parse().ok()?;
        let command = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let mut words = command.split(|byte| *byte == 0);
        let is_it = words.any(|word| word == id.as_bytes());
        is_it.then(|| Pid::from_raw(pid)).flatten()
    };
    all.filter_map(|entry| its_first(entry.path())).collect()
}

pub struct Bubblewrap {
    pub home: PathBuf,
}

async fn info_from(said: impl tokio::io::AsyncRead + Unpin) -> Option<Info> {
    let (mut said, mut whole) = (said.take(LONGEST_INFO), vec![]);
    loop {
        if said.read_buf(&mut whole).await.ok()? == 0 {
            return None;
        }
        if let Ok(info) = serde_json::from_slice(&whole) {
            return Some(info);
        }
    }
}

impl Bubblewrap {
    async fn raises(&self, behind: &Behind, runs: Runs) -> Result<Raised, String> {
        let complaints = behind.room.complaints();
        let complains = fs::File::create(&complaints).map_err(|error| error.to_string())?;
        let mut command = Command::new(PROGRAM);
        command
            .args(arguments(behind, &self.home))
            .args(&runs.command)
            .stdin(Stdio::from(runs.listens_on))
            .stdout(Stdio::piped())
            .stderr(complains)
            .process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("couldn't start {PROGRAM}: {error}"))?;
        let starter = child.id().unwrap_or_default();
        let said = child.stdout.take().ok_or("bwrap says nothing")?;
        if let Ok(Some(info)) = timeout(WITHIN, info_from(said)).await {
            return Ok(Raised {
                starter,
                first: info.child_pid,
            });
        }
        let _ = child.start_kill();
        let why = fs::read_to_string(&complaints).unwrap_or_default();
        Err(format!("the sandbox didn't start: {}", why.trim()))
    }
}

impl Wall for Bubblewrap {
    fn first_part(&self) -> &'static str {
        "--room"
    }

    fn check(&self) -> Reply<'_, (), WhyNot> {
        Box::pin(async {
            if pc::is_wsl() {
                return Err("Sandboxes don't work in WSL yet".into());
            }
            let said = |error: io::Error| WhyNot::from(error.to_string());
            let scratch = Scratch::new().map_err(said)?;
            let room = Room::of(&scratch, ThreadId::made_at(1));
            let work = scratch.join("work");
            room.make()
                .and_then(|()| fs::create_dir(&work))
                .map_err(said)?;
            let behind = Behind {
                room,
                work,
                reads: vec![],
                writes: vec![],
                port: None,
                environment: Environment::default(),
            };
            let mut command = Command::new(PROGRAM);
            command
                .args(arguments(&behind, &self.home))
                .arg("/usr/bin/true")
                .stdin(Stdio::null())
                .kill_on_drop(true);
            let done = timeout(WITHIN, command.output()).await;
            let done = done.map_err(|_| "bubblewrap doesn't answer")?;
            let done = done.map_err(|_| lacks(Lacks::Program))?;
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

    fn opens(&self, room: &Room) -> io::Result<WayOut> {
        let at = room.doors().join("out.sock");
        let dialled_at = room.doors().join(relay::DIALLED);
        for socket in [&at, &dialled_at] {
            private::remove(socket)?;
        }
        Ok(WayOut {
            listens: Listens::OnASocket(bind_unix(&at)?),
            port: relay::PORT,
            relays_to: Some(at),
            dialled_at: Some(dialled_at),
        })
    }

    fn path(&self, _: &Room, _: &[PathBuf], given: String) -> String {
        given
    }

    fn temporary(&self, _: &Room) -> PathBuf {
        TEMPORARY.into()
    }

    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised> {
        Box::pin(self.raises(behind, runs))
    }

    fn ends<'a>(&'a self, room: &'a Room) -> Reply<'a, ()> {
        Box::pin(async {
            let left = left_in(room);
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

    fn runner_behind(&self, first: u32) -> u32 {
        let oldest = fs::read_to_string(format!("/proc/{first}/task/{first}/children"));
        let oldest = oldest
            .ok()
            .and_then(|all| all.split(' ').next()?.parse().ok());
        oldest.unwrap_or(first)
    }
}
