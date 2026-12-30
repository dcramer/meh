mod certificates;
pub mod guard;
mod macos_paths;
mod port_block;
mod processes;
mod profile;
mod self_test;
mod setup;
mod state;

use super::{IsolationBackend, LaunchCommand, ProxyBinding, SandboxSpec, SpawnedSandbox};
use crate::{
    adapter::Reply,
    habitat::sandbox::{egress_proxy::ProxyListener, layout::SandboxLayout},
    processes::Environment,
};
use guard::GuardState;
use macos_paths::MacosPaths;
use meh_daemon_common::ports::takes_connections;
use meh_link::habitat::SandboxUnavailable;
use port_block::PortBlock;
use state::MacosSandboxState;
use std::{
    fs, io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    process::{Child, Command},
    time::sleep,
};

const START_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(3);
const NO_PROXY_STATE_ERROR: &str = "a sandbox has no door yet";
pub const GUARD_SUBCOMMAND: &str = "guard";
const DENY_KEYCHAIN_LOOKUPS_PROFILE: &str = "(version 1)(allow default)(deny mach-lookup \
(global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\") \
(global-name \"com.apple.security.agent\") (global-name \"com.apple.authd\"))";

pub fn restrict_macos_keychain_lookups(command: Vec<String>) -> Vec<String> {
    let prefix = [guard::SANDBOX_EXEC_BIN, "-p", DENY_KEYCHAIN_LOOKUPS_PROFILE];
    prefix
        .map(str::to_owned)
        .into_iter()
        .chain(command)
        .collect()
}

pub struct MacosSandbox {
    pub home: PathBuf,
}

struct PreparedMacosSandbox {
    guard: GuardState,
    state_file: PathBuf,
    environment: Environment,
    port_block: PortBlock,
}

fn err_string(error: impl ToString) -> String {
    error.to_string()
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    meh_telemetry::blocking(work).await.map_err(err_string)?
}

impl PreparedMacosSandbox {
    async fn cleanup(self) -> Result<(), String> {
        run_blocking(move || self.guard.cleanup()).await
    }

    async fn wait_until_running(&self, guard: &mut Child) -> bool {
        let start = Instant::now();
        while start.elapsed() < START_TIMEOUT {
            if processes::pids_with_tag(&self.guard.run_tag).is_ok_and(|pids| !pids.is_empty()) {
                return true;
            }
            if !matches!(guard.try_wait(), Ok(None)) {
                return false;
            }
            sleep(POLL_INTERVAL).await;
        }
        false
    }
}

impl MacosSandbox {
    async fn prepare(&self, spec: &SandboxSpec) -> Result<PreparedMacosSandbox, String> {
        let layout = &spec.layout;
        let state = MacosSandboxState::load(layout)
            .map_err(err_string)?
            .ok_or(NO_PROXY_STATE_ERROR)?;
        let port_block = run_blocking(PortBlock::allocate).await?;
        let run_tag = format!("{}.{:08x}", state.sandbox_tag, rand::random::<u32>());
        let macos = MacosPaths::detect();
        let root_certs = certificates::system_root_certificates().await;
        let environment =
            setup::prepare_environment(spec, &run_tag, port_block.start_port, &macos, root_certs)
                .map_err(err_string)?;
        let symlinks = match &macos.user_folders {
            Some(folders) => {
                let cache = layout.macos_cache_dir();
                folders.create_symlinks(&run_tag, &layout.tmp_dir(), &cache)
            }
            None => Ok(vec![]),
        };
        let profile_text = profile::render(
            spec,
            &profile::ProfileParams {
                mach_tags: &[
                    state.sandbox_tag.clone(),
                    run_tag.clone(),
                    port_block::mach_tag_for_port(port_block.start_port),
                ],
                proxy_port: state.proxy_port,
                port_block_start: port_block.start_port,
                dev_server_port: spec.dev_port,
                symlinks: &symlinks.map_err(err_string)?,
            },
            &macos,
        );
        let guard = GuardState::new(
            run_tag,
            &state,
            layout,
            macos.user_folders,
            port_block.start_port,
        );
        Ok(PreparedMacosSandbox {
            state_file: guard
                .write_files(layout, &profile_text)
                .map_err(err_string)?,
            guard,
            environment,
            port_block,
        })
    }

    async fn spawn_guarded(
        &self,
        spec: &SandboxSpec,
        launch: LaunchCommand,
    ) -> Result<SpawnedSandbox, String> {
        let prepared = self.prepare(spec).await?;
        let stderr_log = spec.layout.stderr_log();
        let program = launch.command.first().ok_or("a sandbox runs nothing")?;
        let mut command = Command::new(program);
        command
            .arg(GUARD_SUBCOMMAND)
            .arg(&prepared.state_file)
            .args(&launch.command)
            .env_clear()
            .envs(&prepared.environment)
            .current_dir(&spec.work_dir)
            .stdin(Stdio::from(launch.listener_fd))
            .stdout(Stdio::null())
            .stderr(fs::File::create(&stderr_log).map_err(err_string)?)
            .process_group(0);
        let spawned = command.spawn();
        drop(command);
        let mut guard = match spawned {
            Ok(guard) => guard,
            Err(error) => {
                prepared.cleanup().await?;
                return Err(format!("couldn't start a sandbox: {error}"));
            }
        };
        if prepared.wait_until_running(&mut guard).await {
            drop(prepared.port_block);
            let pid = guard.id().unwrap_or_default();
            return Ok(SpawnedSandbox {
                launcher_pid: pid,
                supervisor_pid: pid,
            });
        }
        let _ = guard.kill().await;
        prepared.cleanup().await?;
        let stderr = fs::read_to_string(&stderr_log).unwrap_or_default();
        Err(format!("the sandbox didn't start: {}", stderr.trim()))
    }
}

impl IsolationBackend for MacosSandbox {
    fn runner_mode_flag(&self) -> &'static str {
        "--on-stdin"
    }

    fn check_available(&self) -> Reply<'_, (), SandboxUnavailable> {
        Box::pin(async { Ok(self.run_self_test().await?) })
    }

    fn bind_proxy(&self, layout: &SandboxLayout) -> io::Result<ProxyBinding> {
        let (state, listener) = MacosSandboxState::open_or_create(layout)?;
        listener.set_nonblocking(true)?;
        Ok(ProxyBinding {
            listener: ProxyListener::Tcp(TcpListener::from_std(listener)?),
            port: state.proxy_port,
            relay_socket: None,
            forward_socket: None,
        })
    }

    fn rewrite_path(&self, layout: &SandboxLayout, read_paths: &[PathBuf], path: String) -> String {
        setup::rewrite_path(layout, read_paths, &path, &MacosPaths::detect())
    }

    fn temp_dir(&self, layout: &SandboxLayout) -> PathBuf {
        layout.tmp_dir()
    }

    fn spawn<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        launch: LaunchCommand,
    ) -> Reply<'a, SpawnedSandbox> {
        Box::pin(self.spawn_guarded(spec, launch))
    }

    fn probe_local_port(&self, _: &SandboxLayout, port: u16) -> io::Result<bool> {
        Ok(takes_connections(port))
    }

    fn terminate<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()> {
        Box::pin(async move {
            let guards = GuardState::load_existing(layout);
            run_blocking(move || guards.iter().try_for_each(GuardState::cleanup)).await
        })
    }
}
