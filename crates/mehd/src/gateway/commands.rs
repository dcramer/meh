use super::{Gateway, Result};
use meh_link::{
    answer::{Request, read},
    api::{WorkerCommand, order},
};
use meh_proto::id::DeviceId;
use serde_json::Value;

impl Gateway {
    pub async fn ask_worker<R: Request + Into<WorkerCommand>>(
        &self,
        device: impl Into<Option<DeviceId>>,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        let command = request.into();
        let answer = self
            .relay(worker, device, order::Worker { command })
            .await?;
        Ok(read::<R>(answer)?)
    }

    pub async fn command_worker(
        &self,
        device: DeviceId,
        worker: DeviceId,
        command: WorkerCommand,
    ) -> Result<Value> {
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let what = format!("{did} on {}", core.device_name(worker));
            self.audit(core, device, &what, command.is_ongoing());
        }
        self.relay(worker, device, order::Worker { command }).await
    }
}
