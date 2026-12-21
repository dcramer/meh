mod state;

pub use state::{Meter, ProfileState, Room};

use super::{
    Hidden,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartAgentSignIn {
    pub device: DeviceId,
    pub harness: Harness,
    #[serde(default)]
    pub profile: Option<ProfileId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habitat: Option<HabitatKind>,
}

endpoint!(
    StartAgentSignIn: POST "/v2/devices/{device}/sign-ins" (device), Profiles => AgentSignInStarted
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSignInStarted {
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum AgentSignInState {
    Starting,
    Open {
        url: String,
        #[serde(default)]
        code: Option<String>,
    },
    Checking,
    Done {
        #[serde(default)]
        complaint: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetAgentSignIn {
    pub device: DeviceId,
    pub terminal: String,
}

endpoint!(
    GetAgentSignIn: GET "/v2/devices/{device}/sign-ins/{terminal}" (device, terminal), Profiles => AgentSignInState
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendAgentSignInCode {
    pub device: DeviceId,
    pub terminal: String,
    pub code: Hidden,
}

endpoint!(
    SendAgentSignInCode: POST "/v2/devices/{device}/sign-ins/{terminal}/code" (device, terminal), Profiles => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelAgentSignIn {
    pub device: DeviceId,
    pub terminal: String,
}

endpoint!(
    CancelAgentSignIn: DELETE "/v2/devices/{device}/sign-ins/{terminal}" (device, terminal), Profiles => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishAgentSignIn {
    pub device: DeviceId,
    pub harness: Harness,
    pub profile: ProfileId,
    #[serde(default)]
    pub group: Option<String>,
}

endpoint!(
    FinishAgentSignIn: POST "/v2/devices/{device}/sign-ins/finish" (device), Profiles => ProfileId
);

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
            device,
            terminal: "sign-in-1".into(),
            code: Hidden("4/hush".into()),
        };
        let shown = format!("{add:?} {finish:?} {code:?}");
        assert!(!shown.contains("hush"), "{shown}");
    }
}
