use super::{Desk, TRY_AGAIN};
use crate::{load::Day, runner::Uses, words::say};
use meh_link::{
    api::{Report, ask},
    disk::{CleanUp, Own, Taken},
    load::Load,
};
use meh_proto::id::ThreadId;
use std::collections::BTreeMap;
use tokio::sync::mpsc;

type Sizes = BTreeMap<ThreadId, Taken>;

#[derive(Default)]
pub(super) struct Measured {
    day: Day,
    uses: Option<Uses>,
    folders: Option<Sizes>,
    own: Option<Own>,
    cleaned: Option<Vec<CleanUp>>,
}

#[derive(Default)]
struct Had {
    folders: Option<Sizes>,
    own: Option<Own>,
    cleaned: Option<Vec<CleanUp>>,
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

    pub fn has_measured(&self, now_ms: u64, load: &Load, uses: Uses) {
        self.0.measured.send_modify(|measured| {
            measured.day.add(now_ms, load, &uses);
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

    pub fn has_stopped_all_of(&self, thread: ThreadId) {
        self.0.measured.send_if_modified(|measured| {
            let Some(uses) = measured.uses.as_mut() else {
                return false;
            };
            let had = uses.memory.contains_key(&thread);
            uses.keep_only(|its| its != thread);
            had
        });
    }

    pub fn has_measured_folders(&self, mut sizes: Sizes, own: Own) {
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
        let all_bytes = sizes.values().map(Taken::all_bytes).sum();
        self.set_info(|info| info.threads.disk_bytes = all_bytes);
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

    pub(super) fn has_cleaned(&self, cleaned: Vec<CleanUp>) {
        self.0.measured.send_if_modified(|measured| {
            let is_news = measured.cleaned.as_ref() != Some(&cleaned);
            measured.cleaned = Some(cleaned);
            is_news
        });
    }

    pub(super) async fn hand_over_load(&self, gateway: mpsc::Sender<Report>) {
        let mut measured = self.0.measured.subscribe();
        let handing_over = async {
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
        };
        tokio::select! {
            () = handing_over => {}
            () = gateway.closed() => {}
        }
    }

    async fn hand_over_measured(&self, had: &mut Had) -> Result<(), String> {
        let Some(load) = self.0.held.lock().unwrap().load.clone() else {
            return Ok(());
        };
        let measured = {
            let measured = self.0.measured.borrow();
            let (folders, cleaned) = (measured.folders.as_ref(), measured.cleaned.as_ref());
            let uses = measured.uses.clone().unwrap_or_default();
            ask::Measured {
                load,
                moments: measured.day.moments().to_vec(),
                memory: uses.memory,
                cpu: uses.cpu,
                taken: folders
                    .filter(|now| had.folders.as_ref() != Some(now))
                    .cloned(),
                own: measured.own.filter(|now| had.own != Some(*now)),
                cleaned: cleaned
                    .filter(|now| had.cleaned.as_ref() != Some(now))
                    .cloned(),
            }
        };
        let Some(last) = measured.moments.last().map(|it| it.at_ms) else {
            return Ok(());
        };
        let (taken, cleaned) = (measured.taken.clone(), measured.cleaned.clone());
        let own = measured.own;
        self.ask(measured).await.map_err(say)?;
        had.folders = taken.or(had.folders.take());
        had.own = own.or(had.own);
        had.cleaned = cleaned.or(had.cleaned.take());
        self.0.measured.send_if_modified(|measured| {
            measured.day.is_handed_over_until(last);
            false
        });
        Ok(())
    }
}
