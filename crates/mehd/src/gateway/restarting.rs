use super::{
    Core, Gateway, Result, StoreError,
    save::Step,
    store,
    together::devices::{self, COMES_BACK_WITHIN},
};
use meh_link::api::{Index, Listed, News, What, WorkerInfo};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::HeldBy,
};
use serde_json::Value;

impl Core {
    fn is_restarting(&self, worker: DeviceId) -> bool {
        let info = self.index.workers.get(&worker);
        info.is_some_and(|info| info.update.is_restarting)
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

pub(super) fn hold_whats_held(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    let its = step
        .index()
        .threads
        .iter()
        .filter(|(_, listed)| listed.worker == worker);
    for (thread, listed) in its {
        let held = info.holds(*thread);
        if listed.summary.as_stored().held == held {
            continue;
        }
        let (thread, mut listed) = (*thread, Box::new(listed.clone()));
        listed.summary.store_held(held);
        store::put_thread(step.tx(), thread, &listed).map_err(StoreError::from)?;
        step.show(News::Thread { thread, listed });
    }
    Ok(())
}

impl Gateway {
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
        let mut changes = self.core().devices.changes();
        let is_back = async {
            while self.core().is_restarting(worker) {
                let _ = changes.changed().await;
            }
        };
        let _ = tokio::time::timeout(COMES_BACK_WITHIN, is_back).await;
    }

    pub fn give_up_on_restarts(&self, now_ms: u64) {
        devices::give_up_on_restarts(&mut self.core(), now_ms);
    }
}
