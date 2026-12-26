use super::{block, kept::Kept, names, of_apple::UserFolders};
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

pub const PUTS_IT_BEHIND: &str = "/usr/bin/sandbox-exec";
const TO_END_BY_ITSELF: Duration = Duration::from_millis(1500);
const BETWEEN_LOOKS: Duration = Duration::from_secs(60);
const TO_BE_SURE: Duration = Duration::from_secs(1);

#[derive(Serialize, Deserialize)]
pub struct Guarded {
    pub name: String,
    pub room: String,
    folder: PathBuf,
    leads_in_from: Option<UserFolders>,
    pub block: u16,
}

pub fn holds(file: &Path, command: &[OsString]) -> io::Result<()> {
    let guarded: Guarded = serde_json::from_slice(&fs::read(file)?)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let held = runtime.block_on(guarded.holds(command));
    let ended = guarded.ends().map_err(io::Error::other);
    held.and(ended)
}

async fn end(runner: &mut Child) {
    let pid = runner.id().map(u32::cast_signed).and_then(Pid::from_raw);
    if let Some(pid) = pid {
        let _ = kill_process(pid, Signal::TERM);
    }
    let _ = timeout(TO_END_BY_ITSELF, runner.wait()).await;
}

impl Guarded {
    pub fn new(
        name: String,
        kept: &Kept,
        layout: &SandboxLayout,
        leads_in_from: Option<UserFolders>,
        block: u16,
    ) -> Self {
        Self {
            leads_in_from,
            folder: layout.isolation_dir().join(&name),
            name,
            room: kept.name.clone(),
            block,
        }
    }

    pub fn profile(&self) -> PathBuf {
        self.folder.join("profile.sb")
    }

    pub fn keep(&self, profile: &str) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.folder)?;
        fs::write(self.profile(), profile)?;
        let file = self.folder.join("guarded.json");
        fs::write(&file, serde_json::to_vec(self)?)?;
        Ok(file)
    }

    pub fn ends(&self) -> Result<(), String> {
        names::end_all(&self.name)?;
        if let Some(folders) = &self.leads_in_from {
            folders.forget(&self.name);
        }
        delete(&self.folder).map_err(|error| error.to_string())
    }

    pub fn left_in(layout: &SandboxLayout) -> Vec<Self> {
        let all = fs::read_dir(layout.isolation_dir())
            .into_iter()
            .flatten()
            .flatten();
        let all = all.filter_map(|entry| fs::read(entry.path().join("guarded.json")).ok());
        all.filter_map(|its| serde_json::from_slice(&its).ok())
            .collect()
    }

    async fn who_else_listens(&self) -> io::Result<BTreeSet<u32>> {
        let (first, room) = (self.block, self.room.clone());
        let looks = move || block::who_else_listens(first, &room);
        Ok(meh_telemetry::blocking(looks).await?)
    }

    async fn holds(&self, command: &[OsString]) -> io::Result<()> {
        let mut told_to_end = signal(SignalKind::terminate())?;
        let mut interrupted = signal(SignalKind::interrupt())?;
        let mut runner = Command::new(PUTS_IT_BEHIND)
            .arg("-f")
            .arg(self.profile())
            .args(command)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .process_group(0)
            .spawn()?;
        dup2_stdin(fs::File::open("/dev/null")?)?;
        loop {
            tokio::select! {
                _ = runner.wait() => return Ok(()),
                _ = told_to_end.recv() => break,
                _ = interrupted.recv() => break,
                () = sleep(BETWEEN_LOOKS) => {
                    let others = self.who_else_listens().await?;
                    if !others.is_empty() {
                        sleep(TO_BE_SURE).await;
                        if !self.who_else_listens().await?.is_disjoint(&others) {
                            eprintln!("a program outside listens on a port of this sandbox");
                            break;
                        }
                    }
                }
            }
        }
        end(&mut runner).await;
        Ok(())
    }
}
