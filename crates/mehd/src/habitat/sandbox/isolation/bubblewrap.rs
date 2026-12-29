use super::{IsolationBackend, LaunchCommand, ProxyBinding, SandboxSpec, SpawnedSandbox};
use crate::{
    adapter::Reply,
    agent_socket::bind_unix,
    habitat::sandbox::{egress_proxy::ProxyListener, layout::SandboxLayout},
    process::Process,
    processes::{Environment, is_served_beside},
    runner::relay,
    timed_command::output_within,
};
use meh_daemon_common::{host_environment, private, temp_dir::TempDir};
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

const BWRAP_BIN: &str = "bwrap";
const SETENV_FLAG: &str = "--setenv";
const SANDBOX_TMP_DIR: &str = "/tmp";
const BWRAP_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
const MAX_INFO_BYTES: usize = 4096;
const SYSTEM_EXTRA_DIRS: [&str; 3] = ["/opt/google", "/home/linuxbrew/.linuxbrew", "/nix/store"];
const ETC_ENTRIES: [&str; 20] = [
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

const APPARMOR_USERNS_SYSCTL: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const APPARMOR_FIX_COMMAND: &str = "printf '%s\\n' 'abi <abi/4.0>,' 'include <tunables/global>' \
'profile bwrap /usr/bin/bwrap flags=(unconfined) { userns, }' \
| sudo tee /etc/apparmor.d/bwrap >/dev/null && sudo apparmor_parser -r /etc/apparmor.d/bwrap";
const INSTALL_COMMANDS: [(&str, &str); 4] = [
    ("/usr/bin/apt-get", "sudo apt-get install -y bubblewrap"),
    ("/usr/bin/dnf", "sudo dnf install -y bubblewrap"),
    ("/usr/bin/pacman", "sudo pacman -S --noconfirm bubblewrap"),
    ("/usr/bin/zypper", "sudo zypper install -y bubblewrap"),
];

#[derive(Clone, Copy)]
enum MissingRequirement {
    Binary,
    UsernsPermission,
}

fn missing_requirement_reason(missing: MissingRequirement) -> WhyNot {
    match missing {
        MissingRequirement::UsernsPermission => WhyNot {
            why: "Run this there once. It needs your password".to_owned(),
            command: Some(APPARMOR_FIX_COMMAND.to_owned()),
        },
        MissingRequirement::Binary => {
            let mut installers = INSTALL_COMMANDS.iter();
            let installer = installers.find(|(bin, _)| Path::new(bin).exists());
            WhyNot {
                why: "It needs bubblewrap, which installs with your password".to_owned(),
                command: installer.map(|(_, command)| (*command).to_owned()),
            }
        }
    }
}

#[derive(Deserialize)]
struct BwrapInfo {
    #[serde(rename = "child-pid")]
    child_pid: u32,
}

#[derive(Default)]
struct BwrapArgs {
    args: Vec<OsString>,
    mounted_paths: Vec<PathBuf>,
}

impl BwrapArgs {
    fn push_args<const N: usize>(&mut self, args: [&OsStr; N]) {
        self.args.extend(args.map(OsStr::to_owned));
    }

    fn push_flag(&mut self, flag: &str) {
        self.args.push(flag.into());
    }

    fn mount_tmpfs(&mut self, path: &Path) {
        self.push_args(["--tmpfs".as_ref(), path.as_ref()]);
    }

    fn bind_ro(&mut self, path: &Path) {
        let Ok(canonical) = path.canonicalize() else {
            return;
        };
        if !self.is_mounted(&canonical) {
            self.push_args(["--ro-bind".as_ref(), canonical.as_ref(), canonical.as_ref()]);
            self.mounted_paths.push(canonical.clone());
        }
        if !self.is_mounted(path) {
            self.push_args(["--symlink".as_ref(), canonical.as_ref(), path.as_ref()]);
            self.mounted_paths.push(path.to_owned());
        }
    }

    fn is_mounted(&self, path: &Path) -> bool {
        self.mounted_paths
            .iter()
            .any(|mounted| path.starts_with(mounted))
    }

    fn bind_rw(&mut self, path: &Path) {
        self.push_args(["--bind".as_ref(), path.as_ref(), path.as_ref()]);
    }

    fn mount_system_dirs(&mut self) {
        self.bind_ro("/usr".as_ref());
        for name in ["bin", "sbin", "lib", "lib32", "lib64", "libx32"] {
            let path = Path::new("/").join(name);
            match fs::read_link(&path) {
                Ok(target) => {
                    self.push_args(["--symlink".as_ref(), target.as_ref(), path.as_ref()]);
                    self.mounted_paths.push(path);
                }
                Err(_) => self.bind_ro(&path),
            }
        }
        for name in ETC_ENTRIES {
            let path = Path::new("/etc").join(name);
            if path.exists() {
                self.push_args(["--ro-bind".as_ref(), path.as_ref(), path.as_ref()]);
            }
        }
        for path in SYSTEM_EXTRA_DIRS {
            self.bind_ro(path.as_ref());
        }
        self.push_args(["--proc".as_ref(), "/proc".as_ref()]);
        self.push_args(["--dev".as_ref(), "/dev".as_ref()]);
        self.mount_tmpfs("/run".as_ref());
        self.mount_tmpfs("/var".as_ref());
        self.push_args(["--dir".as_ref(), "/var/tmp".as_ref()]);
    }
}

fn build_bwrap_args(spec: &SandboxSpec, home: &Path) -> Vec<OsString> {
    let mut bwrap = BwrapArgs::default();
    for flag in ["--unshare-all", "--as-pid-1", "--new-session", "--clearenv"] {
        bwrap.push_flag(flag);
    }
    bwrap.push_args(["--hostname".as_ref(), "sandbox".as_ref()]);
    bwrap.mount_system_dirs();
    let tmp_dir = spec.layout.tmp_dir();
    bwrap.push_args([
        "--bind".as_ref(),
        tmp_dir.as_ref(),
        SANDBOX_TMP_DIR.as_ref(),
    ]);
    bwrap.mount_tmpfs(home);
    for path in &spec.read_paths {
        bwrap.bind_ro(path);
    }
    let layout = &spec.layout;
    bwrap.bind_rw(&spec.work_dir);
    bwrap.bind_rw(&layout.inside_dir());
    for path in &spec.write_paths {
        bwrap.bind_rw(path);
    }
    for path in [layout.proxy_dir(), layout.shared_dir()] {
        bwrap.push_args(["--ro-bind".as_ref(), path.as_ref(), path.as_ref()]);
    }
    for (key, value) in &spec.environment {
        bwrap.push_args([SETENV_FLAG.as_ref(), key.as_ref(), value.as_ref()]);
    }
    bwrap.push_args(["--chdir".as_ref(), spec.work_dir.as_ref()]);
    bwrap.push_args(["--remount-ro".as_ref(), "/".as_ref()]);
    bwrap.push_flag("--");
    bwrap.args
}

fn ignore_missing_process<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) if error.raw_os_error() == Some(Errno::SRCH.raw_os_error()) => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_live_runner_pid(pid_file: &Path) -> io::Result<Option<Pid>> {
    let name = pid_file.file_name().and_then(OsStr::to_str);
    let runner_id = name.and_then(|name| name.strip_prefix("r-")?.strip_suffix(".pid"));
    let Some(runner_id) = runner_id else {
        return Ok(None);
    };
    let contents = ignore_missing_process(fs::read_to_string(pid_file))?;
    let Some(pid) = contents.and_then(|contents| contents.trim().parse().ok()) else {
        return Ok(None);
    };
    let cmdline = match fs::read(format!("/proc/{pid}/cmdline")) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(None),
        cmdline => ignore_missing_process(cmdline)?.unwrap_or_default(),
    };
    let mut args = cmdline.split(|byte| *byte == 0);
    let matches_runner = args.any(|arg| arg == runner_id.as_bytes());
    Ok(Pid::from_raw(pid).filter(|_| matches_runner))
}

fn running_sandbox_pids(layout: &SandboxLayout) -> io::Result<Vec<Pid>> {
    let mut pids = vec![];
    for entry in ignore_missing_process(fs::read_dir(layout.sockets_dir()))?
        .into_iter()
        .flatten()
    {
        pids.extend(read_live_runner_pid(&entry?.path())?);
    }
    Ok(pids)
}

pub struct Bubblewrap {
    pub home: PathBuf,
}

fn create_info_memfd() -> io::Result<fs::File> {
    Ok(memfd_create("info", MemfdFlags::CLOEXEC)?.into())
}

async fn read_bwrap_info(info_fd: &fs::File, child: &mut Child) -> Option<BwrapInfo> {
    let mut buf = [0; MAX_INFO_BYTES];
    loop {
        let exited = !matches!(child.try_wait(), Ok(None));
        let len = info_fd.read_at(&mut buf, 0).ok()?;
        if let Ok(info) = serde_json::from_slice(&buf[..len]) {
            return Some(info);
        }
        if exited {
            return None;
        }
        sleep(POLL_INTERVAL).await;
    }
}

impl Bubblewrap {
    async fn spawn_bwrap(
        &self,
        spec: &SandboxSpec,
        launch: LaunchCommand,
    ) -> Result<SpawnedSandbox, String> {
        let stderr_log = spec.layout.stderr_log();
        let stderr_file = fs::File::create(&stderr_log).map_err(|error| error.to_string())?;
        let info_fd = create_info_memfd().map_err(|error| error.to_string())?;
        let info_stdout = info_fd.try_clone().map_err(|error| error.to_string())?;
        let mut command = Command::new(BWRAP_BIN);
        command
            .args(["--info-fd", "1"])
            .args(build_bwrap_args(spec, &self.home))
            .args(&launch.command)
            .stdin(Stdio::from(launch.listener_fd))
            .stdout(info_stdout)
            .stderr(stderr_file)
            .process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("couldn't start {BWRAP_BIN}: {error}"))?;
        let launcher_pid = child.id().unwrap_or_default();
        if let Ok(Some(info)) = timeout(BWRAP_TIMEOUT, read_bwrap_info(&info_fd, &mut child)).await
        {
            return Ok(SpawnedSandbox {
                launcher_pid,
                supervisor_pid: info.child_pid,
            });
        }
        Process::new(child).end().await;
        let stderr = fs::read_to_string(&stderr_log).unwrap_or_default();
        Err(format!("the sandbox didn't start: {}", stderr.trim()))
    }
}

fn minimal_sandbox_spec(folder: &Path) -> io::Result<SandboxSpec> {
    let layout = SandboxLayout::for_thread(folder, ThreadId::made_at(1));
    let work_dir = folder.join("work");
    layout.create_dirs()?;
    fs::create_dir(&work_dir)?;
    Ok(SandboxSpec {
        layout,
        work_dir,
        read_paths: vec![],
        write_paths: vec![],
        dev_port: None,
        environment: Environment::default(),
    })
}

impl IsolationBackend for Bubblewrap {
    fn runner_mode_flag(&self) -> &'static str {
        "--room"
    }

    fn check_available(&self) -> Reply<'_, (), WhyNot> {
        Box::pin(async {
            if host_environment::is_wsl() {
                return Err("Sandboxes don't work in WSL yet".into());
            }
            let to_why_not = |error: io::Error| WhyNot::from(error.to_string());
            let temp_dir = TempDir::new().map_err(to_why_not)?;
            let spec = minimal_sandbox_spec(&temp_dir).map_err(to_why_not)?;
            let mut command = std::process::Command::new(BWRAP_BIN);
            command
                .args(build_bwrap_args(&spec, &self.home))
                .arg("/usr/bin/true")
                .stdin(Stdio::null());
            let probe = move || output_within(BWRAP_TIMEOUT, &mut command);
            let output = meh_telemetry::blocking(probe).await;
            let output = output.map_err(|error| WhyNot::from(error.to_string()))?;
            let output = output.ok_or("bubblewrap doesn't answer")?;
            let output =
                output.map_err(|_| missing_requirement_reason(MissingRequirement::Binary))?;
            if output.status.code().is_none() {
                return Err("bubblewrap doesn't answer".into());
            }
            if output.status.success() {
                return Ok(());
            }
            let restricted =
                fs::read_to_string(APPARMOR_USERNS_SYSCTL).is_ok_and(|val| val.trim() == "1");
            Err(match restricted {
                true => missing_requirement_reason(MissingRequirement::UsernsPermission),
                false => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    format!("Bubblewrap can't make one: {}", stderr.trim()).into()
                }
            })
        })
    }

    fn bind_proxy(&self, layout: &SandboxLayout) -> io::Result<ProxyBinding> {
        let proxy_socket = layout.proxy_dir().join("out.sock");
        let forward_socket = layout.proxy_dir().join(relay::DIALLED);
        for socket in [&proxy_socket, &forward_socket] {
            private::remove(socket)?;
        }
        Ok(ProxyBinding {
            listener: ProxyListener::Unix(bind_unix(&proxy_socket)?),
            port: relay::PORT,
            relay_socket: Some(proxy_socket),
            forward_socket: Some(forward_socket),
        })
    }

    fn rewrite_path(&self, _: &SandboxLayout, _: &[PathBuf], path: String) -> String {
        path
    }

    fn temp_dir(&self, _: &SandboxLayout) -> PathBuf {
        SANDBOX_TMP_DIR.into()
    }

    fn spawn<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        launch: LaunchCommand,
    ) -> Reply<'a, SpawnedSandbox> {
        Box::pin(self.spawn_bwrap(spec, launch))
    }

    fn terminate<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()> {
        Box::pin(async {
            let pids = running_sandbox_pids(layout).map_err(|error| error.to_string())?;
            for pid in &pids {
                let _ = kill_process(*pid, Signal::KILL);
            }
            let wait_gone = async {
                while pids.iter().any(|pid| test_kill_process(*pid).is_ok()) {
                    sleep(POLL_INTERVAL).await;
                }
            };
            let done = timeout(BWRAP_TIMEOUT, wait_gone).await;
            done.map_err(|_| "a sandbox doesn't end".to_owned())
        })
    }

    fn probe_local_port(&self, layout: &SandboxLayout, port: u16) -> io::Result<bool> {
        for pid in running_sandbox_pids(layout)? {
            let listening = is_served_beside(pid.as_raw_pid(), port);
            if running_sandbox_pids(layout)?.contains(&pid) && listening? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn runner_or_supervisor_pid(&self, supervisor_pid: u32) -> u32 {
        let children = fs::read_to_string(format!(
            "/proc/{supervisor_pid}/task/{supervisor_pid}/children"
        ));
        let oldest = children
            .ok()
            .and_then(|all| all.split(' ').next()?.parse().ok());
        oldest.unwrap_or(supervisor_pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::is_there_under;
    use meh_testing::{Requirement, require};
    use std::task::{Context, Waker};

    #[tokio::test]
    async fn one_nobody_waits_for_anymore_still_ends() {
        require(Requirement::Sandboxes);
        let folder = meh_testing::TestDir::new();
        let backend = Bubblewrap {
            home: folder.join("home"),
        };
        backend.check_available().await.unwrap();
        let spec = minimal_sandbox_spec(&folder).unwrap();
        let launch = LaunchCommand {
            command: vec!["/usr/bin/true".into()],
            listener_fd: fs::File::open("/dev/null").unwrap().into(),
        };
        let mut spawning = backend.spawn(&spec, launch);
        let _polled = spawning
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()));
        drop(spawning);
        meh_testing::until(
            async || is_there_under(std::process::id()),
            |is_there| !is_there,
        )
        .await;
    }
}
