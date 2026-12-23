mod state;

pub use state::{Meter, ProfileState, Room};

use super::{
    FoundAccount, Hidden,
    endpoint::endpoint,
    settings::{Change, Grouped, Named},
};
use crate::{
    habitat::HabitatKind,
    shared::{
        State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetAccounts {
    pub device: DeviceId,
}

endpoint!(
    GetAccounts: GET "/v2/devices/{device}/accounts" (device), Profiles => Vec<SignedInAccount>
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedInAccount {
    pub harness: Harness,
    pub account: Account,
    #[serde(default)]
    pub profiles: BTreeSet<ProfileId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddProfile {
    pub id: ProfileId,
    #[serde(default)]
    pub group: Option<String>,
    pub from: ProfileSource,
}

endpoint!(AddProfile: POST "/v2/profiles" (), Profiles => ProfileId);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProfileSource {
    Found {
        harness: Harness,
        account: Account,
    },
    Key {
        device: DeviceId,
        harness: Harness,
        key: Hidden,
    },
    Cloud {
        device: DeviceId,
        project: String,
        location: String,
    },
    Provider {
        provider: String,
        key: Hidden,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        agents: BTreeSet<Harness>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInToAgent {
    pub profile: ProfileId,
    pub device: DeviceId,
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habitat: Option<HabitatKind>,
}

endpoint!(SignInToAgent: POST "/v2/agent-sign-ins" (), Profiles => u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendAgentSignInCode {
    pub profile: ProfileId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    pub code: Hidden,
}

endpoint!(
    SendAgentSignInCode: POST "/v2/agent-sign-ins/{profile}/code" (profile), Profiles => ()
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndAgentSignIn {
    pub profile: ProfileId,
    pub run: u64,
}

endpoint!(
    EndAgentSignIn: DELETE "/v2/agent-sign-ins/{profile}/{run}" (profile, run), Profiles => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSignIn {
    pub run: u64,
    pub device: DeviceId,
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    pub is: AgentSignInIs,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum AgentSignInIs {
    Installing,
    Starting,
    Open {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default)]
        codes_refused: usize,
    },
    Checking,
    Done {
        profile: ProfileId,
    },
    Failed {
        why: String,
    },
    #[serde(other)]
    Unknown,
}

impl AgentSignInIs {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Began {
    Opened,
    SignedIn { found: FoundAccount },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartChatGptSignIn {
    pub redirect: String,
    #[serde(default)]
    pub profile: Option<ProfileId>,
}

endpoint!(StartChatGptSignIn: POST "/v2/chatgpt/sign-in" (), Profiles => ChatGptSignInStarted);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatGptSignInStarted {
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FinishChatGptSignIn {
    pub back: Hidden,
    pub device: DeviceId,
    pub profile: ProfileId,
    #[serde(default)]
    pub group: Option<String>,
}

endpoint!(FinishChatGptSignIn: POST "/v2/chatgpt/sign-in/finish" (), Profiles => ProfileId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameProfile {
    pub profile: ProfileId,
    pub name: String,
}

endpoint!(RenameProfile: PUT "/v2/profiles/{profile}/name" (profile), Profiles => ());

impl Setting for RenameProfile {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        Change::Name {
            of: Named::Profile(self.profile),
            name: self.name.clone(),
        }
        .apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        Change::Name {
            of: Named::Profile(self.profile),
            name: self.name.clone(),
        }
        .describe(state)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupProfile {
    pub profile: ProfileId,
    #[serde(default)]
    pub group: Option<String>,
}

endpoint!(GroupProfile: PUT "/v2/profiles/{profile}/group" (profile), Profiles => ());

impl Setting for GroupProfile {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        Change::Group {
            of: Grouped::Profile(self.profile),
            group: self.group.clone(),
        }
        .apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        Change::Group {
            of: Grouped::Profile(self.profile),
            group: self.group.clone(),
        }
        .describe(state)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProfile {
    pub profile: ProfileId,
}

endpoint!(RemoveProfile: DELETE "/v2/profiles/{profile}" (profile), Profiles => ());

impl Setting for RemoveProfile {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        state.remove_profile(self.profile);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        format!("removed profile {}", state.profile_name(self.profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_and_where_chatgpt_sent_you_back_to_are_never_shown() {
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(2));
        let add = AddProfile {
            id: profile,
            group: None,
            from: ProfileSource::Key {
                device,
                harness: Harness::ClaudeCode,
                key: Hidden("sk-hush".into()),
            },
        };
        let finish = FinishChatGptSignIn {
            back: Hidden("http://127.0.0.1/?code=hush".into()),
            device,
            profile,
            group: None,
        };
        let code = SendAgentSignInCode {
            profile,
            run: Some(1),
            code: Hidden("4/hush".into()),
        };
        let shown = format!("{add:?} {finish:?} {code:?}");
        assert!(!shown.contains("hush"), "{shown}");
    }
}
