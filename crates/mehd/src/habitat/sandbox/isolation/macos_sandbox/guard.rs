use super::{macos_paths::UserFolders, port_block, processes, state::MacosSandboxState};
use crate::habitat::{sandbox::layout::SandboxLayout, worktree::delete};
use rustix::{
    process::{Pid, Signal, kill_process},
    stdio::dup2_stdin,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    signal::unix::{SignalKind, signal},
    time::{sleep, timeout},
};

pub const SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";
const TERM_GRACE_PERIOD: Duration = Duration::from_millis(1500);
const PORT_CHECK_INTERVAL: Duration = Duration::from_secs(60);
const PORT_RECHECK_DELAY: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
pub struct GuardState {
    #[serde(rename = "name")]
    pub run_tag: String,
    #[serde(rename = "room")]
    pub sandbox_tag: String,
    #[serde(rename = "folder")]
    state_dir: PathBuf,
    #[serde(rename = "leads_in_from")]
    user_folders: Option<UserFolders>,
    #[serde(rename = "block")]
    pub port_block_start: u16,
}

pub fn run_guard(file: &Path, command: &[OsString]) -> io::Result<()> {
    let guard: GuardState = serde_json::from_slice(&fs::read(file)?)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(guard.supervise(command));
    let cleaned = guard.cleanup().map_err(io::Error::other);
    result.and(cleaned)
}

async fn terminate_child(child: &mut Child) {
    let pid = child.id().map(u32::cast_signed).and_then(Pid::from_raw);
    if let Some(pid) = pid {
        let _ = kill_process(pid, Signal::TERM);
    }
    let _ = timeout(TERM_GRACE_PERIOD, child.wait()).await;
}

impl GuardState {
    pub fn new(
        run_tag: String,
        state: &MacosSandboxState,
        layout: &SandboxLayout,
        user_folders: Option<UserFolders>,
        port_block_start: u16,
    ) -> Self {
        Self {
            user_folders,
            state_dir: layout.isolation_dir().join(&run_tag),
            run_tag,
            sandbox_tag: state.sandbox_tag.clone(),
            port_block_start,
        }
    }

    pub fn profile_path(&self) -> PathBuf {
        self.state_dir.join("profile.sb")
    }

    pub fn write_files(&self, profile: &str) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.state_dir)?;
        fs::write(self.profile_path(), profile)?;
        let file = self.state_dir.join("guarded.json");
        fs::write(&file, serde_json::to_vec(self)?)?;
        Ok(file)
    }

    pub fn cleanup(&self) -> Result<(), String> {
        processes::kill_all_with_tag(&self.run_tag)?;
        if let Some(folders) = &self.user_folders {
            folders.remove_files_with_prefix(&self.run_tag);
        }
        delete(&self.state_dir).map_err(|error| error.to_string())
    }

    pub fn load_existing(layout: &SandboxLayout) -> Vec<Self> {
        let entries = fs::read_dir(layout.isolation_dir())
            .into_iter()
            .flatten()
            .flatten();
        let files = entries.filter_map(|entry| fs::read(entry.path().join("guarded.json")).ok());
        files
            .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
            .collect()
    }

    async fn scan_external_listeners(&self) -> io::Result<BTreeSet<u32>> {
        let (start_port, sandbox_tag) = (self.port_block_start, self.sandbox_tag.clone());
        let scan = move || port_block::observed_external_listeners(start_port, &sandbox_tag);
        Ok(meh_telemetry::blocking(scan).await?)
    }

    async fn supervise(&self, command: &[OsString]) -> io::Result<()> {
        let mut sigterm = signal(SignalKind::terminate())?;
        let mut sigint = signal(SignalKind::interrupt())?;
        let mut runner = Command::new(SANDBOX_EXEC_BIN)
            .arg("-f")
            .arg(self.profile_path())
            .args(command)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()?;
        dup2_stdin(fs::File::open("/dev/null")?)?;
        loop {
            tokio::select! {
                _ = runner.wait() => return Ok(()),
                _ = sigterm.recv() => break,
                _ = sigint.recv() => break,
                () = sleep(PORT_CHECK_INTERVAL) => {
                    let others = self.scan_external_listeners().await?;
                    if !others.is_empty() {
                        sleep(PORT_RECHECK_DELAY).await;
                        if !self.scan_external_listeners().await?.is_disjoint(&others) {
                            eprintln!("a program outside listens on a port of this sandbox");
                            break;
                        }
                    }
                }
            }
        }
        terminate_child(&mut runner).await;
        Ok(())
    }
}
