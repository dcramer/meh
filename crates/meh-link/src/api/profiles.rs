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
    GetAccounts: GET "/v2/devices/{device}/accounts" (device), Manage => Vec<SignedInAccount>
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

endpoint!(AddProfile: POST "/v2/profiles" (), Manage => ProfileId);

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

endpoint!(SignInToAgent: POST "/v2/agent-sign-ins" (), Manage => u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendAgentSignInCode {
    pub profile: ProfileId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    pub code: Hidden,
}

endpoint!(
    SendAgentSignInCode: POST "/v2/agent-sign-ins/{profile}/code" (profile), Manage => ()
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndAgentSignIn {
    pub profile: ProfileId,
    pub run: u64,
}

endpoint!(
    EndAgentSignIn: DELETE "/v2/agent-sign-ins/{profile}/{run}" (profile, run), Manage => ()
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

endpoint!(StartChatGptSignIn: POST "/v2/chatgpt/sign-in" (), Manage => ChatGptSignInStarted);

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

endpoint!(FinishChatGptSignIn: POST "/v2/chatgpt/sign-in/finish" (), Manage => ProfileId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameProfile {
    pub profile: ProfileId,
    pub name: String,
}

endpoint!(RenameProfile: PUT "/v2/profiles/{profile}/name" (profile), Manage => ());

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

endpoint!(GroupProfile: PUT "/v2/profiles/{profile}/group" (profile), Manage => ());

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetProfileEnv {
    pub profile: ProfileId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

endpoint!(SetProfileEnv: PUT "/v2/profiles/{profile}/env" (profile), Manage => ());

impl Setting for SetProfileEnv {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if !state.profiles.contains_key(&self.profile) {
            return Err(CantSet::Gone("profile"));
        }
        if let Some(value) = &self.value {
            meh_proto::profile::validate_profile_env_entry(&self.name, value)
                .map_err(CantSet::because)?;
        }
        let ids = state.with_the_same_key(self.profile);
        if let Some(value) = &self.value {
            let max = meh_proto::profile::MAX_PROFILE_ENV_ENTRIES;
            for id in &ids {
                let current = state.profile_env.get(id);
                let has_key = current.is_some_and(|env| env.contains_key(&self.name));
                let count = current.map_or(0, std::collections::BTreeMap::len);
                if !has_key && count >= max {
                    return Err(CantSet::because(format!(
                        "A profile can have at most {max} environment variables."
                    )));
                }
            }
            for id in ids {
                state
                    .profile_env
                    .entry(id)
                    .or_default()
                    .insert(self.name.clone(), value.clone());
            }
        } else {
            for id in ids {
                if let Some(env) = state.profile_env.get_mut(&id) {
                    env.remove(&self.name);
                    if env.is_empty() {
                        state.profile_env.remove(&id);
                    }
                }
            }
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let profile = state.profile_name(self.profile);
        match self.value {
            Some(_) => format!(
                "set environment variable {} for profile {profile}",
                self.name
            ),
            None => format!(
                "removed environment variable {} for profile {profile}",
                self.name
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveProfile {
    pub profile: ProfileId,
}

endpoint!(RemoveProfile: DELETE "/v2/profiles/{profile}" (profile), Manage => ());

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

    #[test]
    fn set_profile_env_validates_shares_across_key_and_cleans_up_on_remove() {
        let mut state = State::default();
        let (first, second, key) = (
            ProfileId::made_at(1),
            ProfileId::made_at(2),
            meh_proto::id::KeyId::made_at(1),
        );
        let place = |at: &str| serde_json::json!({"url": format!("https://api.acme.dev/{at}")});
        let kept = meh_proto::extension::InstalledExtension::without_files(
            &meh_proto::extension::Package::new(
                serde_json::json!({
                    "name": "acme-provider",
                    "extensions": {
                        "tools.meh": {
                            "api": 21,
                            "name": "Acme",
                            "icon": "box",
                            "provider": {
                                "apis": {
                                    "messages": place("v1"),
                                    "responses": place("v1")
                                },
                                "models": place("models"),
                                "check": place("key")
                            }
                        }
                    }
                })
                .to_string(),
                "",
            ),
        );
        state.extensions.insert("acme-provider".to_owned(), kept);
        for (slug, api) in [("claude", "messages"), ("codex", "responses")] {
            let ext = meh_proto::extension::InstalledExtension::without_files(
                &meh_proto::extension::Package::new(
                    serde_json::json!({
                        "name": slug,
                        "extensions": {
                            "tools.meh": {
                                "api": 21,
                                "name": slug,
                                "icon": "box",
                                "agent": {"in_meh": slug, "speaks": [api]}
                            }
                        }
                    })
                    .to_string(),
                    "",
                ),
            );
            state.extensions.insert(slug.to_owned(), ext);
        }
        let profile = crate::shared::Profile {
            name: "Acme".into(),
            harness: Harness::ClaudeCode,
            account: Account::at_provider("acme-provider", key, "sk-acme-1234"),
            group: None,
        };
        state.add_key(key, vec![(first, profile)]).unwrap();

        assert!(
            serde_json::from_value::<SetProfileEnv>(serde_json::json!({"profile": first})).is_err()
        );

        let bad = SetProfileEnv {
            profile: first,
            name: "PATH".to_owned(),
            value: Some("/tmp".to_owned()),
        };
        assert!(bad.apply(&mut state, 1).is_err());

        let first_var = SetProfileEnv {
            profile: first,
            name: "ACME_WINDOW".to_owned(),
            value: Some("400000".to_owned()),
        };
        let second_var = SetProfileEnv {
            profile: first,
            name: "ACME_TIMEOUT".to_owned(),
            value: Some("90000".to_owned()),
        };
        first_var.apply(&mut state, 1).unwrap();
        second_var.apply(&mut state, 1).unwrap();
        assert_eq!(
            state.profile_env(first),
            [
                ("ACME_TIMEOUT".to_owned(), "90000".to_owned()),
                ("ACME_WINDOW".to_owned(), "400000".to_owned()),
            ]
            .into()
        );

        state.turn_agent(key, Harness::Codex, second, true).unwrap();
        assert_eq!(state.profile_env(second), state.profile_env(first));

        let remove_one = SetProfileEnv {
            profile: first,
            name: "ACME_TIMEOUT".to_owned(),
            value: None,
        };
        remove_one.apply(&mut state, 2).unwrap();
        assert_eq!(
            state.profile_env(first),
            [("ACME_WINDOW".to_owned(), "400000".to_owned())].into()
        );
        assert_eq!(state.profile_env(second), state.profile_env(first));

        let remove_last = SetProfileEnv {
            profile: first,
            name: "ACME_WINDOW".to_owned(),
            value: None,
        };
        remove_last.apply(&mut state, 3).unwrap();
        assert!(state.profile_env.is_empty());

        first_var.apply(&mut state, 4).unwrap();
        assert_eq!(state.profile_env.len(), 2);
        RemoveProfile { profile: first }
            .apply(&mut state, 5)
            .unwrap();
        assert!(state.profile_env.is_empty());
    }
}
