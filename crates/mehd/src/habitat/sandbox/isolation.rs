#[cfg(target_os = "linux")]
mod bubblewrap;
#[cfg(target_os = "macos")]
pub mod macos_sandbox;
mod toolchains;

#[cfg(target_os = "linux")]
pub use bubblewrap::Bubblewrap;
#[cfg(target_os = "macos")]
pub use macos_sandbox::MacosSandbox;
pub use toolchains::{host_toolchain_dirs, rustup_home_env};

use super::{egress_proxy::ProxyListener, layout::SandboxLayout};
use crate::{adapter::Reply, processes::Environment};
use meh_link::habitat::SandboxUnavailable;
use std::{ffi::OsString, io, os::fd::OwnedFd, path::PathBuf, sync::Arc};

pub struct SandboxSpec {
    pub layout: SandboxLayout,
    pub work_dir: PathBuf,
    pub read_paths: Vec<PathBuf>,
    pub write_paths: Vec<PathBuf>,
    pub dev_port: Option<u16>,
    pub environment: Environment,
}

pub struct LaunchCommand {
    pub command: Vec<OsString>,
    pub listener_fd: OwnedFd,
}

pub struct ProxyBinding {
    pub listener: ProxyListener,
    pub port: u16,
    pub relay_socket: Option<PathBuf>,
    pub forward_socket: Option<PathBuf>,
}

pub struct SpawnedSandbox {
    pub launcher_pid: u32,
    pub supervisor_pid: u32,
}

pub fn platform_backend(user_home: PathBuf) -> Arc<dyn IsolationBackend> {
    #[cfg(target_os = "linux")]
    return Arc::new(Bubblewrap { home: user_home });
    #[cfg(target_os = "macos")]
    return Arc::new(MacosSandbox { home: user_home });
}

pub fn restrict_macos_keychain_lookups(command: Vec<String>) -> Vec<String> {
    #[cfg(target_os = "macos")]
    return macos_sandbox::restrict_macos_keychain_lookups(command);
    #[cfg(not(target_os = "macos"))]
    command
}

pub trait IsolationBackend: Send + Sync {
    fn runner_mode_flag(&self) -> &'static str;
    fn check_available(&self) -> Reply<'_, (), SandboxUnavailable>;
    fn bind_proxy(&self, layout: &SandboxLayout) -> io::Result<ProxyBinding>;
    fn rewrite_path(&self, layout: &SandboxLayout, read_paths: &[PathBuf], path: String) -> String;
    fn temp_dir(&self, layout: &SandboxLayout) -> PathBuf;
    fn spawn<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        launch: LaunchCommand,
    ) -> Reply<'a, SpawnedSandbox>;
    fn terminate<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()>;
    fn probe_local_port(&self, layout: &SandboxLayout, port: u16) -> io::Result<bool>;

    fn runner_or_supervisor_pid(&self, supervisor_pid: u32) -> u32 {
        supervisor_pid
    }
}
