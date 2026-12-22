use super::{endpoint::endpoint, sign_ins::SignInTo};
use crate::{
    concern::Concern,
    shared::{SourceMark, Whose},
};
use meh_proto::{extension::ExtensionId, id::DeviceId, profile::Harness};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum What {
    SignIn(SignInTo),
    Device { device: DeviceId, about: Concern },
    FailedUpdate { failed_update: DeviceId },
    FailedAgent { failed_on: DeviceId, agent: Harness },
    Extension { extension: ExtensionId },
    Skills { skills_of: Whose },
    WantedSkills { wanted_from: SourceMark },
    RepositorySkills { skills_in: Repositories },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repositories {
    GitHub,
}

impl What {
    pub fn can_wait(self) -> bool {
        !matches!(
            self,
            Self::Device {
                about: Concern::CopiedKey,
                ..
            }
        )
    }

    pub fn sign_in(self) -> Option<SignInTo> {
        match self {
            Self::SignIn(to) => Some(to),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    #[serde(flatten)]
    pub what: What,
    #[serde(default)]
    pub since_ms: u64,
    #[serde(default)]
    pub is_put_off: bool,
    #[serde(default)]
    pub runs_nothing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutOff {
    #[serde(flatten)]
    pub what: What,
}

endpoint!(PutOff: POST "/v2/sign-ins/put-off" (), Operate => ());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{Index, News},
        shared::SkillsFrom,
    };
    use meh_proto::id::ProfileId;
    use serde_json::json;

    #[test]
    fn an_app_skips_what_a_newer_gateway_wants_and_keeps_the_others() {
        let (profile, device) = (ProfileId::made_at(1), DeviceId::made_at(2));
        let said = json!({"news": "wanted_sign_ins", "wanted": [
            {"to": "profile", "profile": profile, "since_ms": 5},
            {"to": "passkey", "key": "a"},
            {"moon": "full", "since_ms": 5},
            {"device": device, "about": "joined", "since_ms": 5},
        ]});
        let mut index = Index::default();
        index.apply(serde_json::from_value::<News>(said).unwrap());
        let all: Vec<_> = index.todos.iter().map(|its| its.what).collect();
        let joined = What::Device {
            device,
            about: Concern::Joined,
        };
        let to = SignInTo::Profile { profile, on: None };
        assert_eq!(all, [What::SignIn(to), joined]);
    }

    #[test]
    fn each_kind_is_told_apart_and_an_older_app_can_put_off_a_sign_in() {
        let device = DeviceId::made_at(2);
        let extension: ExtensionId = "android".parse().unwrap();
        let all = [
            What::SignIn(SignInTo::Connector {
                connector: Whose::Extension(extension),
            }),
            What::Device {
                device,
                about: Concern::Outdated,
            },
            What::FailedUpdate {
                failed_update: device,
            },
            What::FailedAgent {
                failed_on: device,
                agent: Harness::ClaudeCode,
            },
            What::Extension { extension },
            What::Skills {
                skills_of: Whose::Extension(extension),
            },
            What::WantedSkills {
                wanted_from: SkillsFrom::Repository("dana/skills".into()).as_mark(),
            },
        ];
        for what in all {
            let said = serde_json::to_value(PutOff { what }).unwrap();
            let heard: PutOff = serde_json::from_value(said).unwrap();
            assert_eq!(heard.what, what);
        }
        let older = json!({"to": "connector", "connector": "android"});
        let older: PutOff = serde_json::from_value(older).unwrap();
        assert_eq!(older.what, all[0]);
    }
}
