use super::{Gateway, GatewayError, Result};
use crate::now_ms;
use meh_link::{
    api::ask,
    load::{LoadReport, ThreadLoad},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeSet;

impl Gateway {
    pub(super) fn take_measured(&self, worker: DeviceId, its: &ask::Measured) -> Result<()> {
        let core = self.core();
        if !core.is_worker(worker) {
            return Err(GatewayError::NotPaired);
        }
        Ok(core.store.put_measured(worker, its, now_ms())?)
    }

    pub fn load_of(&self, worker: DeviceId) -> Result<LoadReport> {
        let core = self.core();
        let Some(measured) = core.store.measured(worker)? else {
            return Ok(LoadReport::default());
        };
        let moments = core.store.moments(worker, now_ms())?;
        let (memory, disk) = (&measured.memory, &measured.disk);
        let threads: BTreeSet<ThreadId> = memory.keys().chain(disk.keys()).copied().collect();
        let threads = threads
            .into_iter()
            .filter(|thread| core.runs_on(worker, *thread));
        let threads = threads.map(|thread| ThreadLoad {
            thread,
            memory_bytes: memory.get(&thread).copied().unwrap_or(0),
            disk_bytes: disk.get(&thread).copied().unwrap_or(0),
        });
        Ok(LoadReport {
            threads: threads.collect(),
            load: measured.load,
            moments,
        })
    }
}
