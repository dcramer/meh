use super::{Hidden, endpoint::endpoint, settings::Change};
use crate::shared::{
    State,
    setting::{CantSet, Setting},
};
use meh_proto::{
    extension::Api,
    id::{KeyId, ProfileId},
    profile::Harness,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub always_thinks: bool,
    #[serde(default)]
    pub apis: BTreeSet<Api>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<Price>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest_answer: Option<u64>,
    #[serde(default)]
    pub sees_images: bool,
    #[serde(default)]
    pub trains: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Price {
    pub micros_in: u64,
    pub micros_out: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysModel {
    #[serde(flatten)]
    pub is: ListedModel,
    pub agents: BTreeSet<Harness>,
    #[serde(default)]
    pub is_older: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Family {
    pub name: String,
    pub models: Vec<KeysModel>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysModels {
    pub families: Vec<Family>,
    pub as_of_ms: u64,
    pub trouble: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetKeysModels {
    pub key: KeyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Harness>,
}

endpoint!(GetKeysModels: GET "/v2/keys/{key}/models" (key), Read => KeysModels);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetKeysCredit {
    pub key: KeyId,
}

endpoint!(GetKeysCredit: GET "/v2/keys/{key}/credit" (key), Read => Option<CreditLeft>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditLeft {
    pub usd_cents: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnKeysAgent {
    pub key: KeyId,
    pub agent: Harness,
    pub profile: ProfileId,
    pub on: bool,
}

endpoint!(TurnKeysAgent: PUT "/v2/keys/{key}/agents/{agent}" (key, agent), Manage => ());

impl TurnKeysAgent {
    fn change(&self) -> Change {
        let Self {
            key,
            agent,
            profile,
            on,
        } = *self;
        Change::KeyAgent {
            key,
            agent,
            profile,
            on,
        }
    }
}

impl Setting for TurnKeysAgent {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        self.change().apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        self.change().describe(state)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnKeysModels {
    pub key: KeyId,
    pub models: BTreeSet<String>,
    pub on: bool,
}

endpoint!(TurnKeysModels: PUT "/v2/keys/{key}/models" (key), Manage => () {
    const MOST: usize = 64 * 1024;
});

impl TurnKeysModels {
    fn change(&self) -> Change {
        Change::KeyModels {
            key: self.key,
            models: self.models.clone(),
            on: self.on,
        }
    }
}

impl Setting for TurnKeysModels {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        self.change().apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        self.change().describe(state)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartProviderSignIn {
    pub provider: String,
    pub profile: ProfileId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub agents: BTreeSet<Harness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect: Option<String>,
}

endpoint!(
    StartProviderSignIn: POST "/v2/providers/{provider}/sign-in" (provider), Manage => ProviderSignInStarted
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSignInStarted {
    pub run: u64,
    pub url: String,
    pub code: String,
    pub expires_at_ms: u64,
}

impl ProviderSignInStarted {
    pub fn comes_back_to_redirect(&self) -> bool {
        self.code.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishProviderSignIn {
    pub provider: String,
    pub run: u64,
    pub back: Hidden,
}

endpoint!(
    FinishProviderSignIn: POST "/v2/providers/{provider}/sign-in/{run}/finish" (provider, run), Manage => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndProviderSignIn {
    pub provider: String,
    pub run: u64,
}

endpoint!(
    EndProviderSignIn: DELETE "/v2/providers/{provider}/sign-in/{run}" (provider, run), Manage => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSignIn {
    pub run: u64,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyId>,
    pub url: String,
    pub code: String,
    pub expires_at_ms: u64,
    pub is: ProviderSignInIs,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum ProviderSignInIs {
    Waiting,
    Checking,
    Done {
        profile: ProfileId,
        key: KeyId,
    },
    Failed {
        why: String,
    },
    #[serde(other)]
    Unknown,
}

impl ProviderSignInIs {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed { .. })
    }
}
