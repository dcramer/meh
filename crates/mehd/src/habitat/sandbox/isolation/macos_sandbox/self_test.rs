use super::{
    MacosSandbox, PreparedMacosSandbox, guard::SANDBOX_EXEC_BIN, port_block::BLOCK_SIZE, processes,
};
use crate::{
    habitat::sandbox::{
        isolation::{IsolationBackend as _, ProxyListener, SandboxSpec},
        layout::SandboxLayout,
    },
    processes::Environment,
    timed_command::answer_within,
};
use meh_daemon_common::{private::write_atomically, temp_dir::TempDir};
use meh_proto::id::ThreadId;
use std::{
    fs,
    net::{Ipv4Addr, TcpListener},
    time::Duration,
};
use tokio::process::Command;

const SELF_TEST_TIMEOUT: Duration = Duration::from_secs(20);
const LAUNCHCTL_BIN: &str = "/bin/launchctl";
const BASH_BIN: &str = "/bin/bash";
const EXEC_HELPER: &str = r#"exec "$0" "$@""#;

fn err_string(error: impl ToString) -> String {
    error.to_string()
}

impl MacosSandbox {
    pub(super) async fn run_self_test(&self) -> Result<(), String> {
        let temp_dir = TempDir::new().map_err(err_string)?;
        let folder = temp_dir.canonicalize().map_err(err_string)?;
        let layout = SandboxLayout::for_thread(&folder, ThreadId::made_at(0));
        layout.create_dirs().map_err(err_string)?;
        let (work_dir, hidden) = (folder.join("work"), folder.join("hidden"));
        fs::create_dir_all(&work_dir).map_err(err_string)?;
        fs::write(&hidden, "hidden").map_err(err_string)?;
        let binding = self.bind_proxy(&layout).map_err(err_string)?;
        let ProxyListener::Tcp(_proxy) = binding.listener else {
            return Err("a sandbox on a Mac needs a port as its door".to_owned());
        };
        let outside = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(err_string)?;
        let outside = (outside.local_addr().map_err(err_string)?.port(), outside);

        let spec = SandboxSpec {
            layout,
            work_dir,
            read_paths: vec![],
            write_paths: vec![],
            dev_port: None,
            environment: Environment::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
        };
        let prepared = self.prepare(&spec).await?;
        let PreparedMacosSandbox {
            guard, environment, ..
        } = &prepared;
        let probe_bin = spec.layout.shared_dir().join("tries");
        write_atomically(&probe_bin, meh_macos_sandbox::SANDBOX_PROBE, 0o755)
            .map_err(err_string)?;
        let job = format!("{}.job", guard.run_tag);
        let mut command = Command::new(SANDBOX_EXEC_BIN);
        command
            .arg("-f")
            .arg(guard.profile_path())
            .args([BASH_BIN, "-c", EXEC_HELPER])
            .args([&probe_bin, &hidden, &folder.join("planted")])
            .arg(spec.work_dir.join("own"))
            .arg(&job)
            .args(
                [outside.0, binding.port, guard.port_block_start, BLOCK_SIZE]
                    .map(|n| n.to_string()),
            )
            .arg(std::process::id().to_string())
            .arg(&self.home)
            .env_clear()
            .envs(environment)
            .current_dir(&spec.work_dir);
        let output = answer_within(SELF_TEST_TIMEOUT, command).await;
        let running = processes::pids_with_tag(&guard.run_tag)?;
        let cleaned = prepared.cleanup().await;
        cleaned?;
        let output = output
            .ok_or("a sandbox doesn't answer")?
            .map_err(err_string)?;
        if !output.status.success() {
            remove_launchd_job(&job).await;
            let [stdout, stderr] =
                [&output.stdout, &output.stderr].map(|bytes| String::from_utf8_lossy(bytes));
            let combined = [stdout.trim(), stderr.trim()].join(" ");
            return Err(format!(
                "macOS doesn't keep a sandbox shut: it {}",
                combined.trim()
            ));
        }
        match running.is_empty() {
            true => Err("meh can't find what runs in a sandbox".to_owned()),
            false => Ok(()),
        }
    }
}

async fn remove_launchd_job(job: &str) {
    let mut command = Command::new(LAUNCHCTL_BIN);
    command.args(["remove", job]);
    let _ = answer_within(SELF_TEST_TIMEOUT, command).await;
}
