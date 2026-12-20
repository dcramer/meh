use super::{
    Gateway, Keep, Result,
    components::agents::{is_set_up_again, key_works, sets_up},
    save::While,
};
use meh_link::{
    answer::{Request, read},
    api::{WorkerCommand, for_worker, order},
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
        if matches!(&command, WorkerCommand::UseAgent(its) if !its.on) {
            return Ok(Value::Null);
        }
        if let Some(of) = sets_up(&command) {
            let mut core = self.core();
            core.save(While::ItMoves, Keep::ForSure, |step| {
                is_set_up_again(step, worker, of)
            })?;
        }
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let what = format!("{did} on {}", core.device_name(worker));
            self.audit(core, device, &what, command.is_ongoing());
        }
        let key = match &command {
            WorkerCommand::SetKey(for_worker::SetKey { harness, key }) => {
                Some((*harness, key.0.trim().to_owned()))
            }
            _ => None,
        };
        let reply = self
            .relay(worker, device, order::Worker { command })
            .await?;
        if let Some((harness, key)) = key {
            let mut core = self.changing()?;
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                key_works(step, device, worker, harness, key)
            })?;
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, Laptop, Worker};
    use meh_link::api::What;
    use meh_proto::profile::Harness;

    #[tokio::test]
    async fn only_the_gateway_decides_that_a_device_lets_an_agent_go() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let laptop = Laptop::joins(gateway);
        let mut atlas = Worker::joins(gateway, 2);
        let harness = Harness::Codex;
        let off = for_worker::UseAgent { harness, on: false };
        let told = gateway.command_worker(laptop.id, atlas.id, off.into());
        assert_eq!(told.await.unwrap(), Value::Null);
        assert!(atlas.wasnt_asked(|what| matches!(what, What::Worker(_))));
        assert!(bench.audited().iter().all(|did| !did.contains("Codex")));
    }
}
