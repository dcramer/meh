use crate::sign_ins;
use meh_link::api::Index;
use meh_proto::id::{DeviceId, ProfileId};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProfileName {
    pub agent: String,
    pub name: String,
    pub has_key: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Names {
    pub devices: BTreeMap<DeviceId, String>,
    pub profiles: BTreeMap<ProfileId, ProfileName>,
    pub models: BTreeMap<ProfileId, BTreeMap<String, String>>,
}

impl Names {
    pub fn of(index: &Index, own: Option<(DeviceId, &str)>) -> Self {
        let devices = index.state.devices.iter().map(|(id, device)| {
            let own = own.filter(|(own, _)| own == id).map(|(_, called)| called);
            (*id, own.unwrap_or(&device.name).to_owned())
        });
        let profiles = index.state.profiles.iter().map(|(id, profile)| {
            let name = ProfileName {
                agent: profile.harness.short_name().to_owned(),
                name: profile.name.clone(),
                has_key: sign_ins::has_key(&profile.account),
            };
            (*id, name)
        });
        let models = index.models.iter().map(|(id, its)| {
            let its = its.all.iter().map(|its| &its.model);
            let named = its.map(|model| (model.id.clone(), model.name.clone()));
            (*id, named.collect())
        });
        Self {
            devices: devices.collect(),
            profiles: profiles.collect(),
            models: models.collect(),
        }
    }
}
