use crate::Program;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, kill_process_group, test_kill_process_group, waitid,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    process::{Child, ChildStdin, ChildStdout},
    sync::watch,
    time::{sleep, timeout},
};

pub const GRACE: Duration = Duration::from_secs(5);
const DYING: Duration = Duration::from_secs(2);
const BETWEEN_LOOKS: Duration = Duration::from_millis(20);

pub struct Process(Mutex<Option<Group>>);

struct Group {
    first: Child,
    id: Pid,
    _is_there: Option<IsThere>,
    _in_use: Option<Arc<()>>,
}

#[derive(Clone, Default)]
pub struct Programs(watch::Sender<usize>);

struct IsThere(watch::Sender<usize>);

impl Programs {
    fn one_more(&self) -> IsThere {
        self.0.send_modify(|there| *there += 1);
        IsThere(self.0.clone())
    }

    pub fn are_there(&self) -> bool {
        *self.0.borrow() > 0
    }

    pub async fn have_ended(&self) {
        let _ = self.0.subscribe().wait_for(|there| *there == 0).await;
    }
}

impl Drop for IsThere {
    fn drop(&mut self) {
        self.0.send_modify(|there| *there -= 1);
    }
}

impl Process {
    pub fn new(leads_a_group: Child) -> Self {
        Self::counted(leads_a_group, None, None)
    }

    pub fn of(program: &Program, leads_a_group: Child) -> Self {
        Self::counted(leads_a_group, None, Some(program.in_use.clone()))
    }

    pub fn one_of(programs: &Programs, leads_a_group: Child) -> Self {
        Self::counted(leads_a_group, Some(programs.one_more()), None)
    }

    fn counted(first: Child, is_there: Option<IsThere>, in_use: Option<Arc<()>>) -> Self {
        let id = first.id().and_then(|id| Pid::from_raw(id.cast_signed()));
        Self(Mutex::new(id.map(|id| Group {
            first,
            id,
            _is_there: is_there,
            _in_use: in_use,
        })))
    }

    pub fn id(&self) -> Option<u32> {
        let group = self.0.lock().unwrap();
        Some(group.as_ref()?.id.as_raw_pid().cast_unsigned())
    }

    pub async fn end(&self) {
        let group = self.0.lock().unwrap().take();
        if let Some(group) = group {
            group.signal(Signal::TERM);
            let goes_on_without_us = tokio::spawn(group.insist());
            let _ = goes_on_without_us.await;
        }
    }

    pub async fn kill(&self) {
        let group = self.0.lock().unwrap().take();
        if let Some(mut group) = group {
            group.signal(Signal::KILL);
            let goes_on_without_us =
                tokio::spawn(async move { timeout(DYING, group.is_over()).await });
            let _ = goes_on_without_us.await;
        }
    }

    pub async fn exits(&self) {
        while !self.has_exited() {
            sleep(BETWEEN_LOOKS).await;
        }
    }

    fn has_exited(&self) -> bool {
        let group = self.0.lock().unwrap();
        group.as_ref().is_none_or(|group| {
            let leaves_its_id_in_use = WaitIdOptions::NOWAIT;
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | leaves_its_id_in_use;
            matches!(waitid(WaitId::Pid(group.id), options), Ok(Some(_)))
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let Some(group) = self.0.lock().unwrap().take() else {
            return;
        };
        group.signal(Signal::TERM);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(group.insist());
        }
    }
}

impl Group {
    fn signal(&self, signal: Signal) {
        let _ = kill_process_group(self.id, signal);
    }

    async fn insist(mut self) {
        if timeout(GRACE, self.is_over()).await.is_err() {
            self.signal(Signal::KILL);
            let _ = timeout(DYING, self.is_over()).await;
        }
    }

    async fn is_over(&mut self) {
        let _ = self.first.wait().await;
        while test_kill_process_group(self.id).is_ok() {
            sleep(BETWEEN_LOOKS).await;
        }
    }
}

pub fn pipes(process: &mut Child) -> Result<(ChildStdout, ChildStdin), String> {
    let pipes = process.stdout.take().zip(process.stdin.take());
    pipes.ok_or_else(|| "the agent has no pipes".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use tokio::io::AsyncReadExt;

    async fn ready(script: &str) -> (Child, ChildStdin) {
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let (mut out, stdin) = pipes(&mut child).unwrap();
        out.read_u8().await.unwrap();
        (child, stdin)
    }

    #[tokio::test]
    async fn everything_a_process_started_has_ended_with_it() {
        for its_child in [
            "sleep 60",
            "trap 'sleep 0.3; exit' TERM; while :; do sleep 0.1; done",
        ] {
            for first in ["wait", "exit"] {
                let script = format!("({its_child}) & echo ready; {first}");
                let (child, _stdin) = ready(&script).await;
                let id = child.id().unwrap();
                let process = Process::new(child);
                if first == "exit" {
                    process.exits().await;
                }
                assert_eq!(process.has_exited(), first == "exit");
                process.end().await;
                let group = format!("-{id}");
                let left = Command::new("kill").args(["-0", "--", &group]).output();
                assert!(!left.unwrap().status.success(), "{script}");
            }
        }
    }

    #[tokio::test]
    async fn a_killed_process_and_what_it_started_get_no_time_to_finish() {
        let stays = "trap 'echo asked' TERM; echo ready; while :; do sleep 0.1; done";
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", &format!("({stays}) & {stays}")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let (mut out, _stdin) = pipes(&mut child).unwrap();
        out.read_exact(&mut [0; "ready\nready\n".len()])
            .await
            .unwrap();
        Process::new(child).kill().await;
        let mut said = String::new();
        out.read_to_string(&mut said).await.unwrap();
        assert_eq!(said, "");
    }

    #[tokio::test]
    async fn a_process_has_ended_once_ending_it_is_done() {
        for takes_long in ["trap 'sleep 0.3; exit' TERM", "true"] {
            let script = format!("{takes_long}; echo ready; while :; do sleep 0.1; done");
            let (child, _stdin) = ready(&script).await;
            let id = child.id().unwrap().to_string();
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
