use crate::Program;
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, kill_process_group, test_kill_process_group, waitid,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
const STILL_LOOKS: Duration = Duration::from_secs(1);

pub struct Process {
    inner: Arc<ProcessInner>,
}

#[derive(Clone)]
pub struct ProcessHandle {
    inner: Arc<ProcessInner>,
}

#[derive(Clone, Default)]
pub struct ProcessTracker(Arc<Mutex<Vec<ProcessHandle>>>);

impl ProcessTracker {
    pub fn track(&self, process: &Process) {
        process.inner.tracked.store(true, Ordering::SeqCst);
        self.0.lock().unwrap().push(ProcessHandle {
            inner: process.inner.clone(),
        });
    }

    pub fn handles(&self) -> Vec<ProcessHandle> {
        self.0.lock().unwrap().clone()
    }

    #[cfg(feature = "test")]
    pub fn stuck(&self) -> ProcessHandle {
        let handle = ProcessHandle {
            inner: Arc::new(ProcessInner {
                group: Mutex::new(None),
                phase: watch::channel(Phase::Waiting).0,
                tracked: AtomicBool::new(false),
            }),
        };
        self.0.lock().unwrap().push(handle.clone());
        handle
    }
}

struct ProcessInner {
    group: Mutex<Option<Group>>,
    phase: watch::Sender<Phase>,
    tracked: AtomicBool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Alive,
    Ending,
    Waiting,
    Gone,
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
        let group = id.map(|id| Group {
            first,
            id,
            _is_there: is_there,
            _in_use: in_use,
        });
        let (phase, _) = watch::channel(if id.is_some() {
            Phase::Alive
        } else {
            Phase::Gone
        });
        Self {
            inner: Arc::new(ProcessInner {
                group: Mutex::new(group),
                phase,
                tracked: AtomicBool::new(false),
            }),
        }
    }

    pub fn id(&self) -> Option<u32> {
        let group = self.inner.group.lock().unwrap();
        Some(group.as_ref()?.id.as_raw_pid().cast_unsigned())
    }

    pub fn pipes(&self) -> Result<(ChildStdout, ChildStdin), String> {
        let mut group = self.inner.group.lock().unwrap();
        pipes(&mut group.as_mut().ok_or("the agent has no pipes")?.first)
    }

    pub async fn end(&self) {
        self.end_within(GRACE).await;
    }

    pub async fn end_within(&self, grace: Duration) {
        self.inner.end_using(grace, DYING, true).await;
    }

    pub async fn kill(&self) {
        self.inner.end_using(DYING, DYING, false).await;
    }

    pub async fn exits(&self) {
        while !self.has_exited() {
            sleep(BETWEEN_LOOKS).await;
        }
    }

    fn has_exited(&self) -> bool {
        let group = self.inner.group.lock().unwrap();
        group.as_ref().is_none_or(|group| {
            let leaves_its_id_in_use = WaitIdOptions::NOWAIT;
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | leaves_its_id_in_use;
            matches!(waitid(WaitId::Pid(group.id), options), Ok(Some(_)))
        })
    }
}

impl ProcessHandle {
    pub fn ensure_ending(&self) {
        if tokio::runtime::Handle::try_current().is_ok() {
            self.inner.start_ending(GRACE, DYING, true);
        }
    }

    pub async fn wait_gone(&self) {
        let mut phase = self.inner.phase.subscribe();
        let _ = phase.wait_for(|phase| *phase == Phase::Gone).await;
    }

    #[cfg(feature = "test")]
    pub fn finish(&self) {
        self.inner.phase.send_replace(Phase::Gone);
    }
}

impl ProcessInner {
    async fn end_using(self: &Arc<Self>, grace: Duration, dying: Duration, first_term: bool) {
        self.start_ending(grace, dying, first_term);
        let mut phase = self.phase.subscribe();
        let _ = phase.wait_for(|phase| *phase != Phase::Ending).await;
    }

    fn start_ending(self: &Arc<Self>, grace: Duration, dying: Duration, first_term: bool) {
        if !self.phase.send_if_modified(|phase| {
            if *phase != Phase::Alive {
                return false;
            }
            *phase = Phase::Ending;
            true
        }) {
            return;
        }
        let Some(mut group) = self.group.lock().unwrap().take() else {
            self.phase.send_replace(Phase::Gone);
            return;
        };
        let signal = if first_term {
            Signal::TERM
        } else {
            Signal::KILL
        };
        group.signal(signal);
        let inner = self.clone();
        tokio::spawn(async move {
            let gone = if first_term {
                timeout(grace, group.is_over()).await.is_ok() || {
                    group.signal(Signal::KILL);
                    timeout(dying, group.is_over()).await.is_ok()
                }
            } else {
                timeout(dying, group.is_over()).await.is_ok()
            };
            if !gone && inner.tracked.load(Ordering::SeqCst) {
                inner.phase.send_replace(Phase::Waiting);
                group.is_over_every(STILL_LOOKS).await;
            }
            inner.phase.send_replace(Phase::Gone);
        });
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if tokio::runtime::Handle::try_current().is_ok() {
            self.inner.start_ending(GRACE, DYING, true);
        } else if let Some(group) = self.inner.group.lock().unwrap().take() {
            group.signal(Signal::TERM);
        }
    }
}

impl Group {
    fn signal(&self, signal: Signal) {
        let _ = kill_process_group(self.id, signal);
    }

    async fn is_over(&mut self) {
        self.is_over_every(BETWEEN_LOOKS).await;
    }

    async fn is_over_every(&mut self, every: Duration) {
        let _ = self.first.wait().await;
        loop {
            match test_kill_process_group(self.id) {
                Err(rustix::io::Errno::SRCH) => return,
                _ => sleep(every).await,
            }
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
        process.end_within(Duration::from_millis(100)).await;
        assert_eq!(*process.inner.phase.borrow(), Phase::Gone);
        let group = format!("-{id}");
        let left = Command::new("kill").args(["-0", "--", &group]).output();
        assert!(!left.unwrap().status.success());
    }

    #[tokio::test]
    async fn dropping_the_ending_future_does_not_stop_the_final_kill() {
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
        let handle = ProcessHandle {
            inner: process.inner.clone(),
        };
        {
            let ending = process.end_within(Duration::from_millis(100));
            tokio::pin!(ending);
            tokio::select! {
                biased;
                result = &mut ending => panic!("ended without waiting: {result:?}"),
                () = std::future::ready(()) => {}
            }
        }
        assert_ne!(*handle.inner.phase.borrow(), Phase::Gone);
        meh_testing::until(
            || async { *handle.inner.phase.borrow() == Phase::Gone },
            |gone| *gone,
        )
        .await;
        let group = format!("-{id}");
        let left = Command::new("kill").args(["-0", "--", &group]).output();
        assert!(!left.unwrap().status.success());
    }

    #[tokio::test]
    async fn a_tracked_group_that_survives_kill_keeps_looking_until_gone() {
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "trap '' TERM; echo ready; while :; do sleep 0.1; done",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let id = child.id().unwrap();
        let (mut out, _stdin) = pipes(&mut child).unwrap();
        out.read_exact(&mut [0; "ready\n".len()]).await.unwrap();
        let process = Process::new(child);
        let tracker = ProcessTracker::default();
        tracker.track(&process);
        let handle = ProcessHandle {
            inner: process.inner.clone(),
        };
        process
            .inner
            .start_ending(Duration::ZERO, Duration::ZERO, true);
        meh_testing::until(
            || async { *process.inner.phase.borrow() == Phase::Waiting },
            |waiting| *waiting,
        )
        .await;
        assert_ne!(*handle.inner.phase.borrow(), Phase::Gone);
        let killed = Command::new("kill")
            .args(["-KILL", "--", &id.to_string()])
            .output()
            .unwrap();
        assert!(killed.status.success());
        meh_testing::until(
            || async { *handle.inner.phase.borrow() == Phase::Gone },
            |gone| *gone,
        )
        .await;
    }

    #[tokio::test]
    async fn an_untracked_group_that_survives_kill_gets_bounded_cleanup() {
        let mut child = tokio::process::Command::new("sh")
            .args([
                "-c",
                "trap '' TERM; echo ready; while :; do sleep 0.1; done",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let id = child.id().unwrap();
        let (mut out, _stdin) = pipes(&mut child).unwrap();
        out.read_exact(&mut [0; "ready\n".len()]).await.unwrap();
        let process = Process::new(child);
        let handle = ProcessHandle {
            inner: process.inner.clone(),
        };
        process
            .inner
            .start_ending(Duration::ZERO, Duration::ZERO, true);
        meh_testing::until(
            || async { *process.inner.phase.borrow() == Phase::Gone },
            |gone| *gone,
        )
        .await;
        assert!(process.id().is_none());
        assert_eq!(*handle.inner.phase.borrow(), Phase::Gone);
        let _ = Command::new("kill")
            .args(["-KILL", "--", &id.to_string()])
            .output();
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
