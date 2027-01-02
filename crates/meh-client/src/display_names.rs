use crate::sign_ins;
use meh_link::api::Index;
use meh_proto::id::{ArtifactId, DeviceId, ProfileId, ThreadId};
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<BTreeMap<ArtifactId, String>>"))]
    pub artifacts: BTreeMap<ArtifactId, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[cfg_attr(test, ts(optional, as = "Option<BTreeMap<ThreadId, String>>"))]
    pub threads: BTreeMap<ThreadId, String>,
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
        let artifacts = index
            .artifacts
            .iter()
            .map(|(id, summary)| (*id, summary.name.clone()));
        let threads = index
            .threads
            .iter()
            .map(|(id, listed)| (*id, listed.summary.title.clone()));
        Self {
            devices: devices.collect(),
            profiles: profiles.collect(),
            models: models.collect(),
            artifacts: artifacts.collect(),
            threads: threads.collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::artifact::{ArtifactKind, ArtifactSummary};

    #[test]
    fn names_of_includes_thread_titles() {
        let mut bench = Bench::new();
        let thread = bench.thread("Islands UI", |_| {});
        let names = Names::of(&bench.index, None);
        assert_eq!(names.threads.get(&thread).unwrap(), "Islands UI");
    }

    #[test]
    fn names_of_includes_artifact_names() {
        let mut index = Index::default();
        let id = ArtifactId::made_at(42);
        index.artifacts.insert(
            id,
            ArtifactSummary {
                id,
                kind: ArtifactKind::Widget,
                owner: ThreadId::made_at(1),
                owner_device: None,
                ownership_generation: 0,
                name: "Initial Board".into(),
                icon: None,
                latest_version: 1,
                state_schema_version: 1,
                state_rev: 0,
                has_errors: false,
                is_sandboxed: false,
                created_at_ms: 1,
                updated_at_ms: 1,
                archived_at_ms: None,
            },
        );
        let names = Names::of(&index, None);
        assert_eq!(
            names.artifacts.get(&id).map(String::as_str),
            Some("Initial Board")
        );

        index.artifacts.get_mut(&id).unwrap().name = "Renamed Board".into();
        let updated = Names::of(&index, None);
        assert_eq!(
            updated.artifacts.get(&id).map(String::as_str),
            Some("Renamed Board")
        );
    }
}
