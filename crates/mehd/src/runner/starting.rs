use super::server::runner_pid_file;
use crate::{adapter::Reply, log, search_path};
use meh_daemon_common::{home::Home, ports};
use std::{
    fs::{self, OpenOptions},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const WITHIN: Duration = Duration::from_secs(10);

pub struct New<'a> {
    pub id: &'a str,
    pub socket: PathBuf,
}

pub trait Starts: Send + Sync {
    fn start<'a>(&'a self, new: New<'a>) -> Reply<'a, u32>;
    fn pid_of(&self, id: &str, said: u32, peer: Option<u32>) -> Option<u32>;

    fn runner_behind(&self, first: u32) -> u32 {
        first
    }

    fn is_for_one(&self) -> bool {
        false
    }

    fn clears(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

pub struct OnHost {
    pub home: Home,
    pub program: PathBuf,
}

impl OnHost {
    async fn starts(&self, id: &str) -> Result<u32, String> {
        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log::file(&self.home))
            .map_err(|error| error.to_string())?;
        let mut command = Command::new(&self.program);
        command
            .args(["runner", "--detach", "--home"])
            .arg(&self.home.0)
            .arg("--id")
            .arg(id)
            .arg("--program")
            .arg(&self.program)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(log_file);
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        if let Some((key, value)) = search_path::latest() {
            command.env(key, value);
        }
        ports::not_handed_on(&mut command);

        let mut command = tokio::process::Command::from(command);
        command.kill_on_drop(true);
        let child = command
            .spawn()
            .map_err(|error| format!("couldn't start mehd runner: {error}"))?;
        let output = tokio::time::timeout(WITHIN, child.wait_with_output())
            .await
            .map_err(|_| "mehd runner didn't start in time".to_owned())?
            .map_err(|error| format!("couldn't start mehd runner: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "mehd runner exited before starting ({})",
                output.status
            ));
        }
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .map_err(|_| "mehd runner didn't report its pid".to_owned())
    }
}

impl Starts for OnHost {
    fn start<'a>(&'a self, new: New<'a>) -> Reply<'a, u32> {
        Box::pin(self.starts(new.id))
    }

    fn pid_of(&self, id: &str, said: u32, peer: Option<u32>) -> Option<u32> {
        let from_its_file = || {
            let file = runner_pid_file(&self.home.0.join("run"), id);
            fs::read_to_string(file).ok()?.trim().parse().ok()
        };
        (said != 0).then_some(said).or(peer).or_else(from_its_file)
    }
}
