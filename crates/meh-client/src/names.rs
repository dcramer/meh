use meh_link::api::Index;
use meh_proto::id::{DeviceId, ProfileId};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProfileName {
    pub agent: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Names {
    pub devices: BTreeMap<DeviceId, String>,
    pub profiles: BTreeMap<ProfileId, ProfileName>,
    pub models: BTreeMap<String, String>,
}

impl Names {
    pub fn of(
        index: &Index,
        own: Option<(DeviceId, &str)>,
        models: BTreeMap<String, String>,
    ) -> Self {
        let devices = index.state.devices.iter().map(|(id, device)| {
            let own = own.filter(|(own, _)| own == id).map(|(_, called)| called);
            (*id, own.unwrap_or(&device.name).to_owned())
        });
        let profiles = index.state.profiles.iter().map(|(id, profile)| {
            let name = ProfileName {
                agent: profile.harness.short_name().to_owned(),
                name: profile.name.clone(),
            };
            (*id, name)
        });
        Self {
            devices: devices.collect(),
            profiles: profiles.collect(),
            models,
        }
    }
}
