use super::{
    endpoint::endpoint,
    settings::{Change, Grouped},
};
use crate::{
    seen::on_one_line,
    shared::{
        Connector, McpServer, State,
        setting::{CantSet, Setting, has_room, named, there},
    },
};
use meh_proto::id::ConnectorId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddConnector {
    pub connector: ConnectorId,
    pub name: String,
    pub server: McpServer,
    #[serde(default)]
    pub group: Option<String>,
}

endpoint!(AddConnector: POST "/v2/connectors" (), Admin => () {
    const MOST: usize = 64 * 1024;
});

impl Setting for AddConnector {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        if state.connectors.contains_key(&self.connector) {
            return Ok(());
        }
        has_room(state.connectors.len(), "connectors")?;
        let connector = Connector {
            name: named(&self.name)?,
            server: self.server.clone(),
            group: None,
        };
        state.connectors.insert(self.connector, connector);
        let (of, group) = (Grouped::Connector(self.connector), self.group.clone());
        Change::Group { of, group }.apply(state, now_ms)
    }

    fn describe(&self, _: &State) -> String {
        format!("added the connector {}", on_one_line(&self.name))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeConnector {
    pub connector: ConnectorId,
    pub server: McpServer,
}

endpoint!(ChangeConnector: PUT "/v2/connectors/{connector}/server" (connector), Admin => () {
    const MOST: usize = 64 * 1024;
});

impl Setting for ChangeConnector {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        let connector = there(&mut state.connectors, &self.connector, "connector")?;
        connector.server = self.server.clone();
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!(
            "changed the connector {}",
            state.connector_name(self.connector)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveConnector {
    pub connector: ConnectorId,
}

endpoint!(RemoveConnector: DELETE "/v2/connectors/{connector}" (connector), Admin => ());

impl Setting for RemoveConnector {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.remove_connector(self.connector);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!(
            "removed the connector {}",
            state.connector_name(self.connector)
        )
    }
}
