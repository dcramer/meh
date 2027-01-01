use crate::Program;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, kill_process_group, test_kill_process_group, waitid,
};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    process::{Child, ChildStdin, ChildStdout},
    sync::{oneshot, watch},
    time::{sleep, timeout},
};

pub const GRACE: Duration = Duration::from_secs(5);
const DYING: Duration = Duration::from_secs(2);
const BETWEEN_LOOKS: Duration = Duration::from_millis(20);

pub struct Process {
    group: Arc<Mutex<Option<Group>>>,
    ending: Arc<tokio::sync::Mutex<()>>,
}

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
        Self {
            group: Arc::new(Mutex::new(id.map(|id| Group {
                first,
                id,
                _is_there: is_there,
                _in_use: in_use,
            }))),
            ending: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn id(&self) -> Option<u32> {
        let group = self.group.lock().unwrap();
        Some(group.as_ref()?.id.as_raw_pid().cast_unsigned())
    }

    pub async fn end(&self) -> bool {
        self.end_within(GRACE).await
    }

    pub async fn end_within(&self, grace: Duration) -> bool {
        self.end_using(grace, DYING, |group, signal| group.signal(signal))
            .await
    }

    async fn end_using(
        &self,
        grace: Duration,
        dying: Duration,
        signal: impl Fn(&Group, Signal) + Send + 'static,
    ) -> bool {
        self.end_in_background(move |group| {
            Box::pin(async move {
                signal(group, Signal::TERM);
                if timeout(grace, group.is_over()).await.is_ok() {
                    return true;
                }
                signal(group, Signal::KILL);
                timeout(dying, group.is_over()).await.is_ok()
            })
        })
        .await
    }

    pub async fn kill(&self) -> bool {
        self.kill_using(DYING, |group, signal| group.signal(signal))
            .await
    }

    async fn kill_using(
        &self,
        dying: Duration,
        signal: impl Fn(&Group, Signal) + Send + 'static,
    ) -> bool {
        self.end_in_background(move |group| {
            Box::pin(async move {
                signal(group, Signal::KILL);
                timeout(dying, group.is_over()).await.is_ok()
            })
        })
        .await
    }

    async fn end_in_background<F>(&self, end: F) -> bool
    where
        F: for<'a> FnOnce(&'a mut Group) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>
            + Send
            + 'static,
    {
        let ending = self.ending.clone().lock_owned().await;
        let slot = self.group.clone();
        let Some(mut group) = slot.lock().unwrap().take() else {
            return true;
        };
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let _ending = ending;
            let gone = end(&mut group).await;
            if !gone {
                *slot.lock().unwrap() = Some(group);
            }
            let _ = tx.send(gone);
        });
        rx.await.unwrap_or(false)
    }

    pub async fn exits(&self) {
        while !self.has_exited() {
            sleep(BETWEEN_LOOKS).await;
        }
    }

    fn has_exited(&self) -> bool {
        let group = self.group.lock().unwrap();
        group.as_ref().is_none_or(|group| {
            let leaves_its_id_in_use = WaitIdOptions::NOWAIT;
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | leaves_its_id_in_use;
            matches!(waitid(WaitId::Pid(group.id), options), Ok(Some(_)))
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let Some(group) = self.group.lock().unwrap().take() else {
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

    async fn insist(self) {
        self.insist_within(GRACE).await;
    }

    async fn insist_within(mut self, grace: Duration) {
        if timeout(grace, self.is_over()).await.is_err() {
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
    async fn a_group_that_survives_the_final_kill_is_reported_and_kept_for_another_try() {
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "trap '' TERM; echo ready; while :; do sleep 0.1; done",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let (mut out, _stdin) = pipes(&mut child).unwrap();
        out.read_exact(&mut [0; "ready\n".len()]).await.unwrap();
        let process = Process::new(child);
        let survives = process
            .end_using(
                Duration::from_millis(20),
                Duration::from_millis(20),
                |group, signal| {
                    if signal != Signal::KILL {
                        group.signal(signal);
                    }
                },
            )
            .await;
        assert!(
            !survives,
            "a kill that doesn't finish is not proof it's gone"
        );
        assert!(process.id().is_some(), "the group is kept for another try");
        assert!(process.end_within(Duration::from_millis(20)).await);
        assert!(process.id().is_none());
    }

    #[tokio::test]
    async fn a_kill_that_doesnt_make_the_group_gone_is_reported_and_retried() {
        let mut child = tokio::process::Command::new("sleep")
            .arg("60")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let (_out, _stdin) = pipes(&mut child).unwrap();
        let process = Process::new(child);
        assert!(
            !process
                .kill_using(Duration::from_millis(20), |_, _| {})
                .await
        );
        assert!(process.id().is_some());
        assert!(process.kill().await);
        assert!(process.id().is_none());
    }

    #[tokio::test]
    async fn giving_up_waiting_still_sends_the_final_kill() {
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "trap '' TERM; echo ready; while :; do sleep 0.1; done",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let id = child.id().unwrap();
        let (mut out, _stdin) = pipes(&mut child).unwrap();
        out.read_exact(&mut [0; "ready\n".len()]).await.unwrap();
        let process = Process::new(child);
        let (ready, waiting) = oneshot::channel();
        ready.send(()).unwrap();
        {
            let ending = process.end_within(Duration::from_millis(100));
            tokio::pin!(ending);
            tokio::select! {
                biased;
                result = &mut ending => panic!("ended without waiting: {result:?}"),
                _ = waiting => {}
            }
        }
        let group = format!("-{id}");
        let is_left = || {
            let group = group.clone();
            async move {
                Command::new("kill")
                    .args(["-0", "--", &group])
                    .output()
                    .is_ok_and(|output| output.status.success())
            }
        };
        meh_testing::until(is_left, |alive| !*alive).await;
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
}
