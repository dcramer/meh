use std::{
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};
use tokio::process::{Child, ChildStdin, ChildStdout};

pub struct Process(Mutex<Option<Child>>);

const GRACE: Duration = Duration::from_secs(5);

impl Process {
    pub fn new(child: Child) -> Self {
        Self(Mutex::new(Some(child)))
    }

    pub async fn end(&self) {
        let child = self.0.lock().unwrap().take();
        if let Some(child) = child {
            signal(&child, "-TERM");
            insist(child).await;
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let Some(child) = self.0.lock().unwrap().take() else {
            return;
        };
        signal(&child, "-TERM");
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(insist(child));
        }
    }
}

async fn insist(mut child: Child) {
    if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
        signal(&child, "-KILL");
        let _ = child.wait().await;
    }
}

fn signal(child: &Child, name: &str) {
    let Some(pid) = child.id() else { return };
    let _ = Command::new("kill")
        .args([name, "--", &format!("-{pid}")])
        .stderr(Stdio::null())
        .status();
}

pub fn pipes(process: &mut Child) -> Result<(ChildStdout, ChildStdin), String> {
    let pipes = process.stdout.take().zip(process.stdin.take());
    pipes.ok_or_else(|| "the agent has no pipes".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn a_process_has_ended_once_ending_it_is_done() {
        for takes_long in ["trap 'sleep 0.3; exit' TERM", "true"] {
            let mut child = tokio::process::Command::new("sh")
                .args([
                    "-c",
                    &format!("{takes_long}; echo ready; while :; do sleep 0.1; done"),
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .process_group(0)
                .spawn()
                .unwrap();
            let id = child.id().unwrap().to_string();
            let (mut out, _stdin) = pipes(&mut child).unwrap();
            out.read_u8().await.unwrap();
            let is_there = || {
                let found = Command::new("kill").args(["-0", &id]).output();
                found.unwrap().status.success()
            };
            assert!(is_there());
            Process::new(child).end().await;
            assert!(!is_there(), "{takes_long}");
        }
    }
}
