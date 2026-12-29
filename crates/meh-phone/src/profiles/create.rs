use super::{agent, or_a_new_one};
use meh_link::api::{
    Hidden,
    profiles::{AddProfile, ProfileSource},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
};
use serde::Deserialize;

const ANYWHERE: &str = "global";

#[derive(Debug, Deserialize)]
pub struct Found {
    harness: String,
    account: Account,
    #[serde(default)]
    group: Option<String>,
}

impl Found {
    pub fn adds(self) -> Result<AddProfile, String> {
        let from = ProfileSource::Found {
            harness: agent(&self.harness)?,
            account: self.account,
        };
        Ok(adds(None, self.group, from))
    }
}

#[derive(Debug, Deserialize)]
pub struct WithAKey {
    device: DeviceId,
    harness: String,
    key: String,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    group: Option<String>,
}

impl WithAKey {
    pub fn adds(self) -> Result<AddProfile, String> {
        let from = ProfileSource::Key {
            device: self.device,
            harness: agent(&self.harness)?,
            key: Hidden(self.key),
        };
        Ok(adds(self.profile, self.group, from))
    }
}

#[derive(Debug, Deserialize)]
pub struct AtAProvider {
    provider: String,
    key: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    agents: Vec<String>,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    group: Option<String>,
}

impl AtAProvider {
    pub fn adds(self) -> Result<AddProfile, String> {
        let agents = self.agents.iter().map(|slug| agent(slug));
        let from = ProfileSource::Provider {
            provider: self.provider,
            key: Hidden(self.key),
            name: self.name,
            agents: agents.collect::<Result<_, _>>()?,
        };
        Ok(adds(self.profile, self.group, from))
    }
}

#[derive(Debug, Deserialize)]
pub struct InACloud {
    device: DeviceId,
    project: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    group: Option<String>,
}

impl InACloud {
    pub fn adds(self) -> AddProfile {
        let location = match self.location.trim() {
            "" => ANYWHERE,
            location => location,
        };
        let from = ProfileSource::Cloud {
            device: self.device,
            project: self.project.trim().to_owned(),
            location: location.to_owned(),
        };
        adds(self.profile, self.group, from)
    }
}

fn adds(profile: Option<ProfileId>, group: Option<String>, from: ProfileSource) -> AddProfile {
    AddProfile {
        id: or_a_new_one(profile),
        group,
        from,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, from_value, json};

    #[test]
    fn what_the_app_leaves_out_is_filled_in() {
        let device = DeviceId::made_at(1);
        let mut asked = json!({"device": device, "project": " mine ", "location": " "});
        let from = |asked: &Value| from_value::<InACloud>(asked.clone()).unwrap().adds().from;
        let at = |location: &str| ProfileSource::Cloud {
            device,
            project: "mine".to_owned(),
            location: location.to_owned(),
        };
        assert_eq!(from(&asked), at("global"));
        asked["location"] = json!("europe-west1 ");
        assert_eq!(from(&asked), at("europe-west1"));
    }

    #[test]
    fn a_key_goes_to_the_profile_it_replaces_and_only_to_what_can_be_an_agent() {
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(2));
        let asked = |harness: &str| {
            let asked =
                json!({"device": device, "harness": harness, "key": "k", "profile": profile});
            from_value::<WithAKey>(asked).unwrap().adds()
        };
        assert_eq!(asked("claude").unwrap().id, profile);
        assert_eq!(asked("No agent").unwrap_err(), "not an agent meh knows");
    }
}
