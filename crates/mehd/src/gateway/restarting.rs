use super::{
    Core, Gateway, GatewayError, Result, StoreError, links::ORDER_LIMIT, save::Step, store,
    together::devices::COMES_BACK_WITHIN,
};
use meh_link::api::{Index, Listed, News, What, WorkerInfo};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::HeldBy,
};
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

const LINKS_AGAIN_WITHIN: Duration = Duration::from_secs(60);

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

pub(super) struct Relayed {
    pub(super) answer: Result<Value>,
    pub(super) may_have_arrived: bool,
}

impl Gateway {
    pub(super) async fn relay_once_its_back(
        &self,
        worker: DeviceId,
        device: Option<DeviceId>,
        what: impl Into<What>,
        hears_once: impl Fn(&Core) -> bool,
    ) -> Relayed {
        let what = what.into();
        let gives_up = Instant::now() + ORDER_LIMIT;
        let mut may_have_arrived = false;
        loop {
            self.comes_back(COMES_BACK_WITHIN, |core| core.is_restarting(worker))
                .await;
            let sent = self.core().send(worker, device, what.clone());
            if let Ok(wait) = sent {
                may_have_arrived = true;
                let answer = self.answer_within(worker, wait, ORDER_LIMIT).await;
                if let Some(answer) = answer {
                    if answer.is_err() && self.core().is_restarting(worker) {
                        continue;
                    }
                    return Relayed {
                        answer,
                        may_have_arrived,
                    };
                }
                self.comes_back(LINKS_AGAIN_WITHIN, |core| {
                    hears_once(core)
                        && !core.is_restarting(worker)
                        && !core.links.contains_key(&worker)
                })
                .await;
            }
            let core = self.core();
            let is_away = !core.is_restarting(worker) && !core.links.contains_key(&worker);
            let may_try_again =
                !may_have_arrived || hears_once(&core) || core.is_restarting(worker);
            if is_away || !may_try_again || Instant::now() >= gives_up {
                let name = core.device_name(worker);
                let why = match may_have_arrived {
                    true => GatewayError::TooSlow(name),
                    false => GatewayError::Offline(name),
                };
                return Relayed {
                    answer: Err(why),
                    may_have_arrived,
                };
            }
        }
    }

    async fn comes_back(&self, within: Duration, is_away: impl Fn(&Core) -> bool) {
        let mut changes = self.core().devices.changes();
        let is_back = async {
            while is_away(&self.core()) {
                let _ = changes.changed().await;
            }
        };
        let _ = tokio::time::timeout(within, is_back).await;
    }
}
