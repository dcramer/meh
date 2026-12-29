use meh_link::api::{Listed, There};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copies(BTreeMap<DeviceId, BTreeMap<ThreadId, Listed>>);

impl Copies {
    pub fn are_only(&mut self, on: DeviceId, copies: BTreeMap<ThreadId, Listed>) {
        self.0.insert(on, copies);
    }

    pub fn is_there(&mut self, thread: ThreadId, listed: Listed) {
        let its = self.0.entry(listed.worker).or_default();
        let before = its.remove(&thread);
        let there = before.map_or(listed.there, |before| before.there);
        its.insert(thread, Listed { there, ..listed });
    }

    pub fn folder_is(&mut self, thread: ThreadId, on: DeviceId, there: There) {
        let its = self.0.get_mut(&on).and_then(|its| its.get_mut(&thread));
        if let Some(copy) = its {
            copy.there = there;
        }
    }

    pub fn on(&self, device: DeviceId) -> impl Iterator<Item = ThreadId> {
        self.0
            .get(&device)
            .into_iter()
            .flat_map(BTreeMap::keys)
            .copied()
    }

    pub fn isnt_there(&mut self, thread: ThreadId, on: DeviceId) -> Option<Listed> {
        self.0.get_mut(&on)?.remove(&thread)
    }

    pub fn of(&self, thread: ThreadId) -> impl Iterator<Item = &Listed> {
        self.0.values().filter_map(move |its| its.get(&thread))
    }

    pub fn went(&mut self, device: DeviceId) {
        self.0.remove(&device);
    }
}
