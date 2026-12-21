use super::endpoint::endpoint;
use crate::shared::Whose;
use meh_proto::id::{DeviceId, ProfileId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "to", rename_all = "snake_case")]
pub enum SignInTo {
    Profile {
        profile: ProfileId,
        #[serde(default)]
        on: Option<DeviceId>,
    },
    Connector {
        connector: Whose,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedSignIn {
    #[serde(flatten)]
    pub to: SignInTo,
    #[serde(default)]
    pub since_ms: u64,
    #[serde(default)]
    pub is_put_off: bool,
    #[serde(default)]
    pub runs_nothing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutOffSignIn {
    #[serde(flatten)]
    pub to: SignInTo,
}

endpoint!(PutOffSignIn: POST "/v2/sign-ins/put-off" (), Operate => ());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Index, News};
    use serde_json::json;

    #[test]
    fn an_older_app_skips_an_account_it_doesnt_know_and_keeps_the_others() {
        let profile = ProfileId::made_at(1);
        let known = json!({"to": "profile", "profile": profile, "since_ms": 5});
        let newer = json!({"to": "passkey", "key": "a"});
        let said = json!({"news": "wanted_sign_ins", "wanted": [known, newer]});
        let mut index = Index::default();
        index.apply(serde_json::from_value::<News>(said).unwrap());
        let to = SignInTo::Profile { profile, on: None };
        let all: Vec<_> = index.wanted_sign_ins.iter().map(|its| its.to).collect();
        assert_eq!(all, [to]);
    }
}
