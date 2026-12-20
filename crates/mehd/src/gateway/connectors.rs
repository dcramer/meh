pub(super) mod tools;

use super::{
    Core, Gateway,
    components::{agents, connectors},
};
use crate::{mcp::Answer, secrets::connector_secrets};
use meh_link::{api::mcp::AskConnector, place};
use meh_proto::id::DeviceId;
use serde_json::Value;

impl Core {
    pub fn connectors_for(&self, worker: DeviceId) -> impl Iterator<Item = String> {
        let connectors = self.index.state.connectors.iter();
        connectors
            .filter(|(_, connector)| connector.server.is_on_the_device())
            .filter(move |(id, _)| place::gets_connector(&self.index, worker, **id))
            .flat_map(|(id, connector)| connector_secrets(*id, connector))
    }

    pub fn secret_to_lend(&self, name: &str) -> Option<String> {
        connectors::to_lend(&self.index, &self.secrets, name)
    }
}

impl Gateway {
    pub async fn ask_connector(
        &self,
        worker: DeviceId,
        asked: AskConnector,
        method: &str,
        params: Value,
    ) -> Answer {
        connectors::ask(self, worker, asked, method, params).await
    }

    pub async fn renew_sign_ins(&self) {
        agents::renew_now(self).await;
        connectors::renew_now(self).await;
    }
}
