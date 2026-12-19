use crate::desk::Desk;
use meh_link::{
    api::Report,
    load::{Load, LoadReport, Moment, ThreadLoad},
};
use meh_proto::id::ThreadId;
use std::collections::{BTreeMap, BTreeSet};

impl Desk {
    pub fn set_load(&self, load: Load) {
        let mut held = self.0.held.lock().unwrap();
        if held.load.as_ref() != Some(&load) {
            held.load = Some(load.clone());
            self.report(Report::Load { load });
        }
    }

    pub async fn follow_room(self) {
        let mut room = self.0.worker.room();
        loop {
            let line = room.borrow_and_update().waits_for_room();
            self.set_info(|info| info.line = line);
            let most_turns = self.0.worker.most_turns();
            let load = self.0.held.lock().unwrap().load.clone();
            if let Some(load) = load {
                self.set_load(Load { most_turns, ..load });
            }
            if room.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn set_day(&self, moments: Vec<Moment>, memory: BTreeMap<ThreadId, u64>) {
        let mut held = self.0.held.lock().unwrap();
        (held.moments, held.memory) = (moments, memory);
    }

    pub fn memory_of(&self, thread: ThreadId) -> u64 {
        let held = self.0.held.lock().unwrap();
        held.memory.get(&thread).copied().unwrap_or(0)
    }

    pub fn has_stopped_all_of(&self, thread: ThreadId) {
        self.0.held.lock().unwrap().memory.remove(&thread);
    }

    pub(super) fn set_folders(&self, sizes: BTreeMap<ThreadId, u64>) {
        self.0.held.lock().unwrap().folders = sizes;
    }

    pub(super) fn load_report(&self) -> LoadReport {
        let (moments, memory, mut folders) = {
            let held = self.0.held.lock().unwrap();
            let threads = (held.memory.clone(), held.folders.clone());
            (held.moments.clone(), threads.0, threads.1)
        };
        folders.retain(|thread, _| self.worker().local(*thread).is_ok_and(|it| !it.removed));
        let all: BTreeSet<_> = memory.keys().chain(folders.keys()).copied().collect();
        let of = |sizes: &BTreeMap<_, u64>, thread| sizes.get(&thread).copied().unwrap_or(0);
        let threads = all.into_iter().map(|thread| ThreadLoad {
            thread,
            memory_bytes: of(&memory, thread),
            disk_bytes: of(&folders, thread),
        });
        LoadReport {
            moments,
            threads: threads.collect(),
        }
    }
}
