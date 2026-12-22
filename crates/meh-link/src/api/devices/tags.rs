use crate::{api::Index, place, shared::Where};
use meh_proto::{extension::ours_in, id::DeviceId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const ICON: &str = "tag";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TagState {
    pub name: String,
    pub icon: String,
    pub on: BTreeSet<DeviceId>,
    pub by_itself: BTreeSet<DeviceId>,
    pub is_offered: bool,
}

impl TagState {
    pub(in crate::api) fn named(index: &Index, tag: &str) -> Self {
        let state = &index.state;
        let extension = place::wanted_by(tag, state);
        let kept = extension.and_then(|id| state.extensions.get(&id));
        let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
        let shown_as = ours.map(|ours| ours.shown_as().clone());
        let shown_as = shown_as.unwrap_or_default();
        let or = |said: String, usual: &str| match said.is_empty() {
            true => usual.to_owned(),
            false => said,
        };
        Self {
            name: or(shown_as.name, tag),
            icon: or(shown_as.icon, ICON),
            ..Self::default()
        }
    }

    pub(in crate::api) fn all(index: &Index) -> BTreeMap<String, Self> {
        let mut all: BTreeMap<String, Self> = BTreeMap::new();
        for id in index.workers.keys() {
            for tag in place::own_tags(index, *id) {
                all.entry(tag).or_default().by_itself.insert(*id);
            }
            for tag in place::tags(index, *id) {
                all.entry(tag).or_default().on.insert(*id);
            }
        }
        let takes_threads = place::matching(index, &Where::Anywhere);
        let takes_threads: BTreeSet<_> = takes_threads.into_iter().collect();
        for (tag, its) in &mut all {
            let mut devices = its.on.iter().filter_map(|id| index.state.devices.get(id));
            let is_yours = devices.any(|device| device.tags.contains(tag));
            let narrows =
                !its.on.is_disjoint(&takes_threads) && !its.on.is_superset(&takes_threads);
            its.is_offered = is_yours || narrows;
            let named = Self::named(index, tag);
            (its.name, its.icon) = (named.name, named.icon);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{News, States, WorkerInfo},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };

    const NOW: u64 = 1;

    fn add(index: &mut Index, at: u64, tags: &[&str]) -> DeviceId {
        let id = DeviceId::made_at(at);
        let key = DeviceKey::generate().public();
        let device = Device::new(format!("device-{at}"), DeviceKind::Computer, key);
        index.state.devices.insert(id, device);
        let info = WorkerInfo {
            online: true,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..WorkerInfo::default()
        };
        index.workers.insert(id, info);
        id
    }

    fn offered(index: &Index) -> Vec<String> {
        let offered = index.tags_where(|its| its.is_offered);
        offered.into_iter().collect()
    }

    #[test]
    fn the_gateway_says_which_tags_can_be_picked_and_an_older_one_leaves_it_to_the_app() {
        let mut gateway = Index::default();
        add(&mut gateway, 1, &["linux", "arm64"]);
        let mac = add(&mut gateway, 2, &["mac", "arm64"]);
        gateway.states = Some(States::of(&gateway, NOW));
        assert_eq!(offered(&gateway), ["linux", "mac"], "both are arm64");

        let mut app = gateway.clone();
        app.workers.clear();
        let info = gateway.workers.get_mut(&mac).unwrap();
        info.tags.insert("gpu".to_owned());
        let news = gateway.states_that_changed(NOW);
        let is_a_tag = |its: &News| matches!(its, News::TagIs { .. });
        assert_eq!(news.iter().filter(|its| is_a_tag(its)).count(), 1);
        for its in news {
            app.apply(its);
        }
        assert_eq!(offered(&app), ["gpu", "linux", "mac"], "as it was told");

        gateway.states = Some(States::default());
        let state = gateway.state.clone();
        gateway.expect(state, NOW);
        assert_eq!(offered(&gateway), ["gpu", "linux", "mac"]);
    }
}
