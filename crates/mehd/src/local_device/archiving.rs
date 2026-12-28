use super::LocalDevice;
use crate::worker::WorkerError;
use meh_daemon_common::update::rollback;
use meh_link::{
    api::PutAway,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{event::Archived, id::ThreadId};
use std::{collections::BTreeSet, future::Future, sync::Arc};
use tokio::{sync::Semaphore, task::JoinSet};
use tracing::Instrument;

const THREADS_AT_ONCE: usize = 8;

impl LocalDevice {
    pub async fn archive(&self, thread: ThreadId, why: Archived) -> Result<(), WorkerError> {
        self.0.worker.archive(thread, why).await?;
        self.0.mcp_proxy.forget_thread(self, thread);
        if self.0.worker.is_space(thread) {
            return Ok(());
        }
        let (mut above, mut seen) = (vec![thread], BTreeSet::from([thread]));
        while !above.is_empty() {
            let below = self.0.worker.look_up(|reads| reads.just_below(&above))?;
            let open = below.iter().filter(|its| its.is_open);
            let archived = self.each_of(open.map(|its| its.id), |local_device, child| async move {
                local_device
                    .0
                    .worker
                    .archive(child, Archived::WithParent)
                    .await?;
                local_device.0.mcp_proxy.forget_thread(&local_device, child);
                Ok::<_, WorkerError>(())
            });
            archived.await.into_iter().collect::<Result<(), _>>()?;
            let below = below.into_iter().map(|its| its.id);
            above = below.filter(|id| seen.insert(*id)).collect();
        }
        Ok(())
    }

    async fn each_of<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        threads: impl IntoIterator<Item = ThreadId>,
        work: impl Fn(Self, ThreadId) -> F,
    ) -> Vec<T> {
        let room = Arc::new(Semaphore::new(THREADS_AT_ONCE));
        let mut working = JoinSet::new();
        for (at, thread) in threads.into_iter().enumerate() {
            let (room, work) = (room.clone(), work(self.clone(), thread));
            let work = async move {
                let _room = room.acquire().await;
                (at, work.await)
            };
            working.spawn(work.in_current_span());
        }
        let mut done = working.join_all().await;
        done.sort_unstable_by_key(|(at, _)| *at);
        done.into_iter().map(|(_, done)| done).collect()
    }

    pub fn family(&self, thread: ThreadId) -> Result<Vec<ThreadId>, WorkerError> {
        let (mut family, mut above) = (vec![], vec![thread]);
        let mut seen = BTreeSet::from([thread]);
        while !above.is_empty() {
            let below = self.0.worker.look_up(|reads| reads.just_below(&above))?;
            let below = below.into_iter().map(|its| its.id);
            above = below.filter(|id| seen.insert(*id)).collect();
            family.extend_from_slice(&above);
        }
        Ok(family)
    }

    pub(super) async fn expire(
        &self,
        thread: ThreadId,
        archived_at_ms: u64,
    ) -> Result<PutAway, RpcError> {
        self.isnt_on_trial()?;
        self.0.worker.expire(thread, archived_at_ms).await?;
        self.0.mcp_proxy.forget_thread(self, thread);
        self.measures_soon();
        Ok(PutAway {
            expired_at_ms: self.0.worker.summary(thread)?.expired_at_ms,
            ..PutAway::default()
        })
    }

    fn isnt_on_trial(&self) -> Result<(), RpcError> {
        let why = "this device is being updated. Try again in a few minutes";
        match rollback::is_on_trial(self.home()) {
            true => Err(RpcError::new(RpcErrorKind::NotYet, why)),
            false => Ok(()),
        }
    }
}
