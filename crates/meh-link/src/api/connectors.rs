use super::{
    endpoint::endpoint,
    settings::{Change, Grouped},
};
use crate::{
    seen::on_one_line,
    servers::LeadsTo,
    shared::{
        Connector, McpServer, State,
        setting::{CantSet, Setting, has_room, named, there},
    },
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorState {
    pub way_in: WayIn,
    pub can: Vec<Act>,
    pub leads_to: LeadsTo,
    pub site: Option<String>,
    pub known_as: Option<String>,
    pub trouble: Vec<Trouble>,
    pub may_still_be_live: bool,
    pub has_answered: bool,
    pub is_being_tried: bool,
    pub page: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WayIn {
    Nothing,
    NotSignedIn,
    SignedOut,
    SignedIn {
        #[serde(default)]
        who: Option<String>,
        #[serde(default)]
        since_ms: Option<u64>,
    },
    Expired {
        #[serde(default)]
        who: Option<String>,
    },
    TurnedAway,
    Keys {
        each: Vec<Key>,
    },
    WantsKey {
        name: String,
        shown_as: String,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Key {
    pub name: String,
    pub shown_as: String,
    pub since_ms: Option<u64>,
    pub from: Option<String>,
    pub on: Option<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Act {
    SignIn,
    SignOut,
    SetKey {
        name: String,
    },
    AddKey {
        as_a: KeyGoes,
    },
    PasteToken {
        made_at: String,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyGoes {
    Header,
    #[default]
    #[serde(other)]
    Variable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trouble {
    pub what: String,
    pub on: Vec<DeviceId>,
    pub names_a_program: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetConnector {
    pub connector: ConnectorId,
}

endpoint!(GetConnector: GET "/v2/connectors/{connector}" (connector), Admin => ConnectorPage);

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorPage {
    pub page: String,
    pub devices: Vec<OnADevice>,
    pub tools: Vec<String>,
    pub described: String,
    pub scopes: Vec<String>,
    pub calls_this_week: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OnADevice {
    pub worker: DeviceId,
    pub is_online: bool,
    pub how: How,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum How {
    Works {
        at_ms: u64,
    },
    Failed(Failed),
    Checking,
    #[default]
    #[serde(other)]
    NotTried,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Failed {
    pub why: String,
    pub at_ms: Option<u64>,
    pub printed: String,
    pub was_refused: bool,
    pub names_a_program: bool,
}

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
