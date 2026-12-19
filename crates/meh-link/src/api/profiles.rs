use super::{Hidden, endpoint::endpoint};
use crate::shared::{
    State,
    setting::{CantSet, Setting},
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
    GetAccounts: GET "/v2/devices/{device}/accounts" (device), Admin => Vec<SignedInAccount>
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

endpoint!(AddProfile: POST "/v2/profiles" (), Admin => ProfileId);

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
}

endpoint!(
    StartAgentSignIn: POST "/v2/devices/{device}/sign-ins" (device), Admin => AgentSignInStarted
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSignInStarted {
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishAgentSignIn {
    pub device: DeviceId,
    pub harness: Harness,
    pub profile: ProfileId,
    #[serde(default)]
    pub group: Option<String>,
}

endpoint!(
    FinishAgentSignIn: POST "/v2/devices/{device}/sign-ins/finish" (device), Admin => ProfileId
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartChatGptSignIn {
    pub redirect: String,
    #[serde(default)]
    pub profile: Option<ProfileId>,
}

endpoint!(StartChatGptSignIn: POST "/v2/chatgpt/sign-in" (), Admin => ChatGptSignInStarted);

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

endpoint!(FinishChatGptSignIn: POST "/v2/chatgpt/sign-in/finish" (), Admin => ProfileId);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProfile {
    pub profile: ProfileId,
}

endpoint!(RemoveProfile: DELETE "/v2/profiles/{profile}" (profile), Admin => ());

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
        let shown = format!("{add:?} {finish:?}");
        assert!(!shown.contains("hush"), "{shown}");
    }
}
