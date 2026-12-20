use super::{Desk, TRY_AGAIN};
use crate::{load::Day, words::say};
use meh_link::{
    api::{Report, ask},
    load::Load,
};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;
use tokio::sync::mpsc;

type Sizes = BTreeMap<ThreadId, u64>;

#[derive(Default)]
pub(super) struct Measured {
    day: Day,
    memory: Option<Sizes>,
    folders: Option<Sizes>,
}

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
            self.set_info(|info| info.threads.line = line);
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

    pub fn has_measured(&self, now_ms: u64, load: &Load, memory: BTreeMap<ThreadId, u64>) {
        self.0.measured.send_modify(|measured| {
            measured.day.add(now_ms, load, memory.values().sum());
            measured.memory = Some(memory);
        });
    }

    pub fn memory_of(&self, thread: ThreadId) -> u64 {
        self.known_memory_of(thread).unwrap_or(0)
    }

    pub(super) fn known_memory_of(&self, thread: ThreadId) -> Option<u64> {
        let measured = self.0.measured.borrow();
        let memory = measured.memory.as_ref()?;
        Some(memory.get(&thread).copied().unwrap_or(0))
    }

    pub fn has_stopped_all_of(&self, thread: ThreadId) {
        self.0.measured.send_if_modified(|measured| {
            let memory = measured.memory.as_mut();
            memory.is_some_and(|memory| memory.remove(&thread).is_some())
        });
    }

    pub fn has_measured_folders(&self, sizes: BTreeMap<ThreadId, u64>) {
        self.0
            .measured
            .send_modify(|measured| measured.folders = Some(sizes));
    }

    pub(super) fn folder_sizes(&self) -> Option<Sizes> {
        self.0.measured.borrow().folders.clone()
    }

    pub(super) fn has_removed_the_folder_of(&self, thread: ThreadId) {
        self.0.measured.send_if_modified(|measured| {
            let folders = measured.folders.as_mut();
            folders.is_some_and(|folders| folders.remove(&thread).is_some())
        });
    }

    pub(super) async fn hand_over_load(&self, gateway: mpsc::Sender<Report>) {
        let mut measured = self.0.measured.subscribe();
        let handing_over = async {
            let mut had = None;
            loop {
                match self.hand_over_measured(&mut had).await {
                    Ok(()) if measured.changed().await.is_err() => return,
                    Ok(()) => {}
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't hand over how busy it was");
                        tokio::time::sleep(TRY_AGAIN).await;
                    }
                }
            }
        };
        tokio::select! {
            () = handing_over => {}
            () = gateway.closed() => {}
        }
    }

    async fn hand_over_measured(&self, had: &mut Option<Sizes>) -> Result<(), String> {
        let Some(load) = self.0.held.lock().unwrap().load.clone() else {
            return Ok(());
        };
        let measured = {
            let measured = self.0.measured.borrow();
            let folders = measured.folders.as_ref();
            ask::Measured {
                load,
                moments: measured.day.moments().to_vec(),
                memory: measured.memory.clone().unwrap_or_default(),
                disk: folders.filter(|now| had.as_ref() != Some(now)).cloned(),
            }
        };
        let Some(last) = measured.moments.last().map(|it| it.at_ms) else {
            return Ok(());
        };
        let disk = measured.disk.clone();
        self.ask(measured).await.map_err(say)?;
        *had = disk.or(had.take());
        self.0.measured.send_if_modified(|measured| {
            measured.day.is_handed_over_until(last);
            false
        });
        Ok(())
    }
}
