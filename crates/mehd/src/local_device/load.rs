use super::{LocalDevice, TRY_AGAIN};
use crate::{runner::Uses, system_load::LoadHistory};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{Report, worker_rpc},
    storage_usage::{CleanUp, HostStorage, ThreadStorage},
    system_load::SystemLoad,
};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;

type Sizes = BTreeMap<ThreadId, ThreadStorage>;

#[derive(Default)]
pub(super) struct Measured {
    history: LoadHistory,
    uses: Option<Uses>,
    folders: Option<Sizes>,
    own: Option<HostStorage>,
    cleanup_log: Option<Vec<CleanUp>>,
}

#[derive(Default)]
struct Had {
    folders: Option<Sizes>,
    own: Option<HostStorage>,
    cleanup_log: Option<Vec<CleanUp>>,
}

impl LocalDevice {
    pub fn set_load(&self, load: SystemLoad) {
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
                self.set_load(SystemLoad { most_turns, ..load });
            }
            if room.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn has_measured(&self, now_ms: u64, load: &SystemLoad, uses: Uses) {
        self.0.measured.send_modify(|measured| {
            measured.history.add(now_ms, load, &uses);
            measured.uses = Some(uses);
        });
    }

    pub fn memory_of(&self, thread: ThreadId) -> u64 {
        self.known_memory_of(thread).unwrap_or(0)
    }

    pub(super) fn known_memory_of(&self, thread: ThreadId) -> Option<u64> {
        let measured = self.0.measured.borrow();
        let uses = measured.uses.as_ref()?;
        Some(uses.memory.get(&thread).copied().unwrap_or(0))
    }

    pub fn has_measured_folders(&self, mut sizes: Sizes, own: HostStorage) {
        self.0.measured.send_modify(|measured| {
            for (thread, had) in measured.folders.take().unwrap_or_default() {
                if let Some(its) = sizes.get_mut(&thread) {
                    its.worked_in_ms = had.worked_in_ms;
                }
            }
            measured.folders = Some(sizes);
            measured.own = Some(own);
        });
        self.says_whats_taken();
    }

    fn says_whats_taken(&self) {
        let sizes = self.folder_sizes().unwrap_or_default();
        let bytes = sizes.values().map(ThreadStorage::temporary_bytes).sum();
        self.set_info(|info| info.threads.disk_bytes = bytes);
    }

    pub(super) fn is_worked_in_since(&self, thread: ThreadId, at_ms: u64) {
        self.0.measured.send_if_modified(|measured| {
            let folders = measured.folders.as_mut();
            let its = folders.and_then(|folders| folders.get_mut(&thread));
            its.is_some_and(|its| its.worked_in_ms.replace(at_ms) != Some(at_ms))
        });
    }

    pub(super) fn folder_sizes(&self) -> Option<Sizes> {
        self.0.measured.borrow().folders.clone()
    }

    pub(super) fn has_removed_the_folder_of(&self, thread: ThreadId) {
        self.0.measured.send_if_modified(|measured| {
            let Some(folders) = measured.folders.as_mut() else {
                return false;
            };
            let Some(its) = folders.remove(&thread) else {
                return false;
            };
            let left = its.once_cleaned_up();
            if left.all_bytes() > 0 {
                folders.insert(thread, left);
            }
            true
        });
        self.says_whats_taken();
    }

    pub(super) fn set_cleanup_log(&self, entries: Vec<CleanUp>) {
        self.0.measured.send_if_modified(|measured| {
            let is_news = measured.cleanup_log.as_ref() != Some(&entries);
            measured.cleanup_log = Some(entries);
            is_news
        });
    }

    pub(super) async fn hand_over_load(&self) {
        let mut measured = self.0.measured.subscribe();
        let mut had = Had::default();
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
    }

    async fn hand_over_measured(&self, had: &mut Had) -> Result<(), String> {
        let Some(load) = self.0.held.lock().unwrap().load.clone() else {
            return Ok(());
        };
        let measured = {
            let measured = self.0.measured.borrow();
            let (folders, cleanup_log) = (measured.folders.as_ref(), measured.cleanup_log.as_ref());
            let uses = measured.uses.clone().unwrap_or_default();
            worker_rpc::Measured {
                load,
                moments: measured.history.moments().to_vec(),
                memory: uses.memory,
                cpu: uses.cpu,
                taken: folders
                    .filter(|now| had.folders.as_ref() != Some(now))
                    .cloned(),
                own: measured.own.filter(|now| had.own != Some(*now)),
                cleaned: cleanup_log
                    .filter(|now| had.cleanup_log.as_ref() != Some(now))
                    .cloned(),
            }
        };
        let Some(last) = measured.moments.last().map(|it| it.at_ms) else {
            return Ok(());
        };
        let (taken, cleanup_log) = (measured.taken.clone(), measured.cleaned.clone());
        let own = measured.own;
        self.ask(measured).await.map_err(error_string)?;
        had.folders = taken.or(had.folders.take());
        had.own = own.or(had.own);
        had.cleanup_log = cleanup_log.or(had.cleanup_log.take());
        self.0.measured.send_if_modified(|measured| {
            measured.history.prune_before(last);
            false
        });
        Ok(())
    }
}
