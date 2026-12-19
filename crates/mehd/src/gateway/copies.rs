use meh_link::api::Listed;
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Copies(BTreeMap<DeviceId, BTreeMap<ThreadId, Listed>>);

impl Copies {
    pub fn are_only(&mut self, on: DeviceId, copies: BTreeMap<ThreadId, Listed>) {
        self.0.insert(on, copies);
    }

    pub fn is_there(&mut self, thread: ThreadId, listed: Listed) {
        let its = self.0.entry(listed.worker).or_default();
        its.insert(thread, listed);
    }

    pub fn isnt_there(&mut self, thread: ThreadId, on: DeviceId) {
        if let Some(its) = self.0.get_mut(&on) {
            its.remove(&thread);
        }
    }

    pub fn of(&self, thread: ThreadId) -> impl Iterator<Item = &Listed> {
        self.0.values().filter_map(move |its| its.get(&thread))
    }

    pub fn went(&mut self, device: DeviceId) {
        self.0.remove(&device);
    }
}
