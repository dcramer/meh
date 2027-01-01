use crate::{
    git_proxy::ProxyUse,
    habitat,
    local_device::LocalDevice,
    repository::{self, Toward},
    worker::WorkerError,
};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{
        Commits, Listed, There, Threads, WorkerRequest, gateway_rpc, with_families,
        worker_rpc::{self, KnownThread},
    },
    legacy_chats::Retarget,
    placement,
    rpc::{RpcError, RpcErrorKind, RpcRequest, RpcResult, read},
};
use meh_proto::{
    id::ThreadId,
    thread::{Summary, ThreadTarget},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::Duration,
};
use tokio::{sync::oneshot, time::Instant};

pub(super) const RETRY_TIMEOUT: Duration = Duration::from_secs(2 * 60);
pub(super) const RETRY_POLL_INTERVAL: Duration = Duration::from_millis(250);

struct QueryState {
    last: u64,
    waiting: HashMap<u64, oneshot::Sender<RpcResult>>,
}

#[derive(Default)]
pub(super) struct PendingQueries(Mutex<QueryState>);

impl PendingQueries {
    pub(super) fn is_broken(&self) -> bool {
        self.0.is_poisoned()
    }
}

impl Default for QueryState {
    fn default() -> Self {
        Self {
            last: rand::random::<u64>() >> 12,
            waiting: HashMap::new(),
        }
    }
}

enum QueryError {
    NotSent,
    UncertainDelivery,
}

fn uncertain_delivery_error() -> RpcError {
    let why = "meh lost the other device before it answered. It may have done that, so look before \
               you try again";
    RpcError::new(RpcErrorKind::Unreachable, why)
}

fn with_uncertain_delivery_note(why: &RpcError) -> RpcError {
    let text = format!("{why}. An earlier try may have arrived, so look before you try again");
    RpcError::new(why.kind, text)
}

type KnownThreads = BTreeMap<ThreadId, KnownThread>;

fn threads_query(target: ThreadTarget, with_families: bool) -> worker_rpc::Threads {
    worker_rpc::Threads {
        target,
        only: None,
        in_its_group: false,
        with_families,
    }
}

pub struct ProjectThreads {
    local: Threads,
    remote: Result<KnownThreads, RpcError>,
}

impl ProjectThreads {
    pub fn remote_error(&self) -> Option<&RpcError> {
        self.remote.as_ref().err()
    }

    pub fn into_known(self) -> Threads {
        let remote = self.remote.unwrap_or_default().into_iter();
        let remote = remote.map(|(id, known)| (id, known.listed));
        self.local.into_iter().chain(remote).collect()
    }

    pub fn into_all(self) -> Result<Threads, RpcError> {
        match self.remote_error() {
            Some(why) => Err(why.clone()),
            None => Ok(self.into_known()),
        }
    }
}

impl LocalDevice {
    pub fn gateway_unreachable() -> RpcError {
        let why = "meh can't reach its gateway right now";
        RpcError::new(RpcErrorKind::Unreachable, why)
    }

    pub async fn lookup_thread_in_group(
        &self,
        target: impl Into<ThreadTarget>,
        thread: ThreadId,
    ) -> Result<Option<KnownThread>, RpcError> {
        let asked = worker_rpc::Threads {
            target: target.into(),
            only: Some([thread].into()),
            in_its_group: true,
            with_families: false,
        };
        Ok(self.ask_threads(asked).await?.remove(&thread))
    }

    async fn ask_threads(&self, asked: worker_rpc::Threads) -> Result<KnownThreads, RpcError> {
        let mut known = self.ask(asked).await?;
        let held = self.0.held.lock().unwrap();
        let state = held.settings.state();
        known.retarget(&|target: ThreadTarget| state.resolve_target(target));
        drop(held);
        self.note_remote_threads(&known);
        Ok(known)
    }

    pub async fn ask<R: RpcRequest + Into<WorkerRequest>>(
        &self,
        request: R,
    ) -> Result<R::Reply, RpcError> {
        let answer = self.send_query(request.into()).await;
        read::<R>(answer.map_err(|_| Self::gateway_unreachable())??)
    }

    pub async fn ask_once_tracking_uncertainty<R: RpcRequest + Into<WorkerRequest>>(
        &self,
        request: R,
    ) -> Result<R::Reply, (RpcError, bool)> {
        match self.send_query(request.into()).await {
            Ok(answer) => {
                let raw = answer.map_err(|err| (err, false))?;
                read::<R>(raw).map_err(|err| (err, false))
            }
            Err(QueryError::UncertainDelivery) => Err((uncertain_delivery_error(), true)),
            Err(QueryError::NotSent) => Err((Self::gateway_unreachable(), false)),
        }
    }

    pub async fn ask_with_retry<R: RpcRequest + Into<WorkerRequest>>(
        &self,
        request: R,
    ) -> Result<R::Reply, RpcError> {
        let what = request.into();
        let mut gives_up = Instant::now() + RETRY_TIMEOUT;
        let mut may_have_it = false;
        loop {
            let asked = Instant::now();
            match self.send_query(what.clone()).await {
                Ok(Err(slow)) if slow.kind == RpcErrorKind::TimedOut => {
                    return Err(uncertain_delivery_error());
                }
                Ok(Err(lost)) if may_have_it && lost.kind == RpcErrorKind::Unreachable => {}
                Ok(Err(why)) if may_have_it => return Err(with_uncertain_delivery_note(&why)),
                Ok(answer) => return read::<R>(answer?),
                Err(QueryError::UncertainDelivery) => {
                    may_have_it = true;
                    gives_up += asked.elapsed();
                }
                Err(QueryError::NotSent) => {}
            }
            if Instant::now() >= gives_up {
                return Err(match may_have_it {
                    true => uncertain_delivery_error(),
                    false => Self::gateway_unreachable(),
                });
            }
            tokio::time::sleep(RETRY_POLL_INTERVAL).await;
        }
    }

    fn register_query(&self, reply: oneshot::Sender<RpcResult>) -> u64 {
        let mut pending = self.0.pending_queries.0.lock().unwrap();
        pending.waiting.retain(|_, reply| !reply.is_closed());
        pending.last += 1;
        let ask = pending.last;
        pending.waiting.insert(ask, reply);
        ask
    }

    pub fn resolve_query(&self, ask: u64, result: Option<RpcResult>) {
        let reply = self
            .0
            .pending_queries
            .0
            .lock()
            .unwrap()
            .waiting
            .remove(&ask);
        if let (Some(reply), Some(result)) = (reply, result) {
            let _ = reply.send(result);
        }
    }

    async fn send_query(&self, what: WorkerRequest) -> Result<RpcResult, QueryError> {
        let line = self.line().ok_or(QueryError::NotSent)?;
        let (reply, answer) = oneshot::channel();
        let ask = self.register_query(reply);
        let answer = match line.asks(ask, what).await {
            false => Err(QueryError::NotSent),
            true => tokio::select! {
                answer = answer => answer.map_err(|_| QueryError::UncertainDelivery),
                () = line.closed() => Err(QueryError::UncertainDelivery),
            },
        };
        self.resolve_query(ask, None);
        answer
    }

    pub async fn project_threads(
        &self,
        target: impl Into<ThreadTarget>,
    ) -> Result<ProjectThreads, WorkerError> {
        let target = target.into();
        let known = self.ask_threads(threads_query(target, false)).await;
        let local = self.local_project_threads(target)?;
        Ok(self.merge_project_threads(local, known))
    }

    pub async fn project_threads_with_families(
        &self,
        target: impl Into<ThreadTarget>,
    ) -> Result<ProjectThreads, WorkerError> {
        let target = target.into();
        let known = self.ask_threads(threads_query(target, true)).await;
        let mut local = self.worker().all()?;
        for (id, its) in known.iter().flatten() {
            if let Some((_, summary)) = local.get_mut(id) {
                summary.parent = its.listed.summary.parent;
            }
        }
        let own = local.iter();
        let own = own.map(|(id, (its, summary))| (*id, (*its, summary.parent)));
        let mut all: BTreeMap<_, _> = own.collect();
        for (id, its) in known.iter().flatten() {
            let its = &its.listed;
            all.entry(*id).or_insert((its.target, its.summary.parent));
        }
        let related = with_families(&all, target);
        local.retain(|id, _| related.contains(id));
        Ok(self.merge_project_threads(self.list_threads(local), known))
    }

    pub async fn group_threads(
        &self,
        target: impl Into<ThreadTarget>,
    ) -> Result<ProjectThreads, WorkerError> {
        let target = target.into();
        let asked = worker_rpc::Threads {
            target,
            only: None,
            in_its_group: true,
            with_families: true,
        };
        let known = self.ask_threads(asked).await;
        let state = self.state();
        let mut local = self.worker().all()?;
        for (id, its) in known.iter().flatten() {
            if let Some((_, summary)) = local.get_mut(id) {
                summary.parent = its.listed.summary.parent;
            }
        }
        local.retain(|_, (its, _)| {
            *its == target || placement::shares_a_group(&state, target, *its)
        });
        Ok(self.merge_project_threads(self.list_threads(local), known))
    }

    fn merge_project_threads(
        &self,
        local: Threads,
        known: Result<KnownThreads, RpcError>,
    ) -> ProjectThreads {
        let remote = known.map(|mut known| {
            known.retain(|id, its| its.listed.worker != self.own() && !local.contains_key(id));
            known
        });
        ProjectThreads { local, remote }
    }

    pub fn local_project_threads(
        &self,
        target: impl Into<ThreadTarget>,
    ) -> Result<Threads, WorkerError> {
        let target = target.into();
        let mut local = self.worker().all()?;
        local.retain(|_, (its, _)| *its == target);
        Ok(self.list_threads(local))
    }

    fn list_threads(&self, all: BTreeMap<ThreadId, (ThreadTarget, Summary)>) -> Threads {
        let all = all.into_iter();
        all.map(|(id, (target, summary))| (id, self.list_thread(id, target, summary)))
            .collect()
    }

    pub fn list_thread(&self, thread: ThreadId, target: ThreadTarget, summary: Summary) -> Listed {
        let line = self.worker().room().borrow().waits_for_room();
        let there = There {
            held: line.and_then(|line| line.holds(thread)),
            ..self.folder_of(thread)
        };
        Listed::new(self.own(), target, summary).with(there, false)
    }

    pub fn device_name(&self, listed: &Listed) -> String {
        let state = self.state();
        state
            .devices
            .get(&listed.worker)
            .map_or_else(|| "another device".to_owned(), |d| d.name.clone())
    }

    pub async fn pack_thread_commits(&self, thread: ThreadId) -> Result<Commits, String> {
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        habitat.pack().await.map_err(error_string)
    }

    pub async fn fetch_remote_commits(
        &self,
        here: ThreadId,
        thread: ThreadId,
        listed: &Listed,
    ) -> Result<String, RpcError> {
        let commits = self.ask(gateway_rpc::Commits { thread }).await?;
        let repo = self.worker().local(here).map_err(error_string)?.repo;
        let computer = habitat::slug(&self.device_name(listed));
        let name = format!(
            "{}/{computer}/{}",
            repository::DEVICES,
            commits.branch.trim_start_matches("meh/")
        );
        let to = name.clone();
        let is_sandboxed = self.worker().is_sandboxed(here).map_err(error_string)?;
        let used = ProxyUse::to_read(is_sandboxed);
        let git_proxy = self.git_proxy(&repo, Toward::Fetching, used).await;
        let receive = move || repository::receive(&repo, &commits, Some(&to), git_proxy.as_ref());
        meh_telemetry::blocking(receive)
            .await
            .map_err(error_string)?
            .map_err(error_string)?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use serde_json::Value;

    #[test]
    fn stale_query_id_does_not_resolve_new_query() {
        let folder = meh_testing::TestDir::new();
        let asks = || {
            let local_device = test_worker::local_device(&folder);
            let (reply, answer) = oneshot::channel();
            (local_device.register_query(reply), answer, local_device)
        };
        let (old, ..) = asks();
        let (new, mut answer, local_device) = asks();
        assert_ne!(old, new);
        local_device.resolve_query(old, Some(Ok(Value::from("for the old one"))));
        assert!(answer.try_recv().is_err());
        local_device.resolve_query(new, Some(Ok(Value::from("for the new one"))));
        assert_eq!(answer.try_recv().unwrap(), Ok("for the new one".into()));
    }

    #[test]
    fn a_query_nobody_waits_for_is_forgotten() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let (reply, answer) = oneshot::channel();
        let given_up = local_device.register_query(reply);
        drop(answer);
        let (reply, _answer) = oneshot::channel();
        let next = local_device.register_query(reply);
        let pending = local_device.0.pending_queries.0.lock().unwrap();
        assert!(!pending.waiting.contains_key(&given_up));
        assert!(pending.waiting.contains_key(&next));
    }
}
