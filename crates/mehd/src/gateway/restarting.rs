use super::{Core, Gateway, Result};
use crate::update::trial::REACHES_WITHIN;
use meh_link::api::{Index, Listed, News, What, WorkerInfo};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::HeldBy,
};
use serde_json::Value;
use std::time::Duration;

const COMES_BACK_WITHIN: Duration = REACHES_WITHIN.saturating_add(Duration::from_secs(60));

impl Core {
    fn is_restarting(&self, worker: DeviceId) -> bool {
        let info = self.index.workers.get(&worker);
        info.is_some_and(|info| info.is_restarting)
    }

    pub(super) fn show_if_held(&self, thread: ThreadId, listed: &mut Listed) {
        show_if_held(&self.index, thread, listed);
    }
}

pub(super) fn show_if_held(index: &Index, thread: ThreadId, listed: &mut Listed) {
    let held = held(index, listed.worker, thread);
    listed.summary.store_held(held);
}

fn held(index: &Index, worker: DeviceId, thread: ThreadId) -> Option<HeldBy> {
    index.workers.get(&worker)?.holds(thread)
}

impl Gateway {
    pub(super) fn show_whats_held(&self, core: &mut Core, worker: DeviceId) -> Result<()> {
        let there = core.index.threads.iter();
        let there = there.filter(|(_, listed)| listed.worker == worker);
        let changed = there.filter(|(id, listed)| {
            listed.summary.as_stored().held != held(&core.index, worker, **id)
        });
        let changed: Vec<_> = changed.map(|(id, listed)| (*id, listed.clone())).collect();
        for (thread, listed) in changed {
            self.list(core, thread, listed)?;
        }
        Ok(())
    }

    pub(super) async fn relay_once_its_back(
        &self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: impl Into<What>,
    ) -> Result<Value> {
        let what = what.into();
        loop {
            self.comes_back(worker).await;
            let answer = self.relay(worker, device, what.clone()).await;
            if answer.is_ok() || !self.core().is_restarting(worker) {
                return answer;
            }
        }
    }

    async fn comes_back(&self, worker: DeviceId) {
        let mut restarted = self.0.restarted.subscribe();
        let is_back = async {
            while self.core().is_restarting(worker) {
                let _ = restarted.changed().await;
            }
        };
        let _ = tokio::time::timeout(COMES_BACK_WITHIN, is_back).await;
    }

    pub fn give_up_on_restarts(&self, now_ms: u64) {
        let mut core = self.core();
        let longest = COMES_BACK_WITHIN.as_millis() as u64;
        let workers = core.index.workers.iter();
        let stayed_away = workers.filter(|(_, info)| {
            let gone = info.gone_ms.filter(|_| info.is_restarting && !info.online);
            gone.is_some_and(|gone| now_ms.saturating_sub(gone) > longest)
        });
        for worker in stayed_away.map(|(id, _)| *id).collect::<Vec<_>>() {
            let Some(info) = core.index.workers.get(&worker) else {
                continue;
            };
            let info = Box::new(WorkerInfo {
                is_restarting: false,
                ..info.clone()
            });
            tracing::warn!(%worker, "a device didn't come back from its update");
            if let Err(error) = core.store.put_worker(worker, &info) {
                meh_telemetry::report!(error, "couldn't save that a device didn't come back");
            }
            core.index.show(News::Worker { worker, info });
        }
        self.0.restarted.send_replace(());
    }
}
