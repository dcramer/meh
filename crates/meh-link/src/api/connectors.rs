use super::{
    Hidden,
    endpoint::{Means, endpoint},
};
use crate::{
    servers::LeadsTo,
    shared::{
        Connector, LegacyScope, McpServer, ProjectScope, State, ToolOwner, as_older_ones_read_it,
        project_scope::as_older_ones_read_it as goes_to,
        setting::{CantSet, Setting, has_room, named, there},
    },
    text_sanitize::on_one_line,
};
use meh_proto::id::{ConnectorId, DeviceId, ProjectId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorUse {
    pub tools: Vec<String>,
    pub tokens: u64,
    pub looked_ms: u64,
    pub problem: Option<String>,
    pub was_refused: bool,
    pub lacks_its_program: bool,
    pub worked_ms: Option<u64>,
    pub failed_ms: Option<u64>,
    pub printed: String,
    pub described: String,
    pub server: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorsThere {
    #[serde(rename = "connectors")]
    pub used: BTreeMap<ConnectorId, ConnectorUse>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub heard: BTreeMap<ConnectorId, Heard>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    pub mark: String,
    pub is_let_in: bool,
    pub at_ms: u64,
}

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
    pub also: Vec<ConnectorId>,
}

pub const CANT_SIGN_IN: &str = "This build of meh can't sign in";
pub const EXPIRED: &str = "Expired";

pub const LONGEST_MAILBOX: usize = 64;
pub const LONGEST_DOMAIN: usize = 100;

pub fn is_connector_address(who: &str) -> bool {
    let Some((mailbox, domain)) = who.split_once('@') else {
        return false;
    };
    let is_in_a_mailbox = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let is_in_a_label = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let is_a_label = |label: &str| !label.is_empty() && label.chars().all(is_in_a_label);
    (1..=LONGEST_MAILBOX).contains(&mailbox.len())
        && mailbox.chars().all(is_in_a_mailbox)
        && domain.len() <= LONGEST_DOMAIN
        && domain.contains('.')
        && domain.split('.').all(is_a_label)
}

impl ConnectorState {
    pub fn wants_sign_in(&self, cant_sign_in: bool) -> Option<&'static str> {
        match self.way_in {
            WayIn::NotSignedIn | WayIn::SignedOut if cant_sign_in => Some(CANT_SIGN_IN),
            WayIn::NotSignedIn => Some("Not signed in"),
            WayIn::SignedOut => Some("Signed out"),
            WayIn::Expired { .. } => Some(EXPIRED),
            WayIn::SignedIn { .. } if self.can.contains(&Act::SignIn) => Some(EXPIRED),
            WayIn::TurnedAway => Some("Needs sign-in"),
            _ => None,
        }
    }

    pub fn sign_in_needs_attention(&self, cant_sign_in: bool) -> bool {
        let Some(prompt) = self.wants_sign_in(cant_sign_in) else {
            return false;
        };
        match self.way_in {
            WayIn::NotSignedIn => self.has_answered && prompt != CANT_SIGN_IN,
            WayIn::SignedOut => false,
            _ => true,
        }
    }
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
    SwitchAccount,
    SetKey {
        name: String,
    },
    AddKey {
        as_a: KeyGoes,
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
    pub connector: ToolOwner,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetOffers {
    #[serde(default)]
    pub look: bool,
    #[serde(flatten, with = "as_older_ones_read_it")]
    pub used_in: ProjectScope,
}

impl Offer {
    pub fn is_found(&self) -> bool {
        match self.from {
            OfferFrom::Known => false,
            OfferFrom::Repository { .. } => true,
            OfferFrom::Settings { .. } | OfferFrom::Unknown => self.known_as.is_none(),
        }
    }
}

endpoint!(GetOffers: GET "/v2/connectors/offers" (), Admin => Offers);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Offers {
    pub offers: Vec<Offer>,
    pub silent: Vec<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub about: String,
    pub known_as: Option<String>,
    pub site: Option<String>,
    pub from: OfferFrom,
    pub leads_to: LeadsTo,
    pub needs: Needs,
    pub has_a_key: bool,
    pub places: Vec<Place>,
    pub is_for: Option<LegacyScope>,
    pub ask_first: Option<Agree>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfferFrom {
    Known,
    Settings {
        of: String,
        on: DeviceId,
        #[serde(default)]
        project: Option<ProjectId>,
    },
    Repository {
        file: String,
        on: DeviceId,
        #[serde(default)]
        project: Option<ProjectId>,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Needs {
    Nothing,
    SignIn,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub name: String,
    pub leads_to: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agree {
    pub runs: String,
    pub sets: Vec<String>,
    pub runs_as_you: bool,
    pub isnt_the_real: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddConnector {
    pub connector: ConnectorId,
    pub from: AddFrom,
    #[serde(default, rename = "group", with = "goes_to")]
    pub used_in: ProjectScope,
    #[serde(default)]
    pub key: Option<NewKey>,
    #[serde(default)]
    pub agreed: bool,
}

endpoint!(AddConnector: POST "/v2/connectors" (), Admin => Added {
    const MOST: usize = 64 * 1024;
    const MEANS: Means = Means::Made;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AddFrom {
    Offer {
        offer: String,
        #[serde(default)]
        place: Option<String>,
    },
    Typed {
        words: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewKey {
    #[serde(default)]
    pub name: Option<String>,
    pub value: Hidden,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Added {
    pub next: Next,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Next {
    Nothing,
    SignIn,
    SetKey {
        name: String,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetConnectorKey {
    pub connector: ConnectorId,
    pub name: String,
    pub value: Hidden,
}

endpoint!(
    SetConnectorKey: PUT "/v2/connectors/{connector}/secrets/{name}" (connector, name), Admin => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveConnectorKey {
    pub connector: ConnectorId,
    pub name: String,
}

endpoint!(
    RemoveConnectorKey:
        DELETE "/v2/connectors/{connector}/secrets/{name}" (connector, name), Admin => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartSignIn {
    pub connector: ToolOwner,
    pub redirect: String,
}

endpoint!(
    StartSignIn: POST "/v2/connectors/{connector}/sign-in" (connector), Manage => SignInStarted
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInStarted {
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishSignIn {
    pub connector: ToolOwner,
    pub back: Hidden,
}

endpoint!(
    FinishSignIn: POST "/v2/connectors/{connector}/sign-in/finish" (connector), Manage => ()
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignOut {
    pub connector: ToolOwner,
}

endpoint!(SignOut: POST "/v2/connectors/{connector}/sign-out" (connector), Admin => SignedOut);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignedOut {
    pub may_still_be_live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TryConnector {
    pub connector: ToolOwner,
}

endpoint!(
    TryConnector: POST "/v2/connectors/{connector}/try" (connector), Admin => ConnectorState
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewConnector {
    pub connector: ConnectorId,
    pub name: String,
    pub server: McpServer,
    pub used_in: ProjectScope,
}

impl Setting for NewConnector {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if state.connectors.contains_key(&self.connector) {
            return Ok(());
        }
        has_room(state.connectors.len(), "connectors")?;
        let connector = Connector {
            name: named(&self.name)?,
            server: self.server.clone(),
            used_in: self.used_in.clone().found_in(state, None)?,
        };
        state.may_be_called(self.connector, &connector.name, &connector.used_in)?;
        state.connectors.insert(self.connector, connector);
        Ok(())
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
        state.connectors.remove(&self.connector);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!(
            "removed the connector {}",
            state.connector_name(self.connector)
        )
    }
}
