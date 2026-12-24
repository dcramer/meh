use super::Tried;
use crate::{desk::Desk, log_error, now_ms, update::trial, worker::WorkerError};
use meh_proto::id::ThreadId;
use meh_thread::Due;
use std::{collections::BTreeSet, time::Instant};

impl Desk {
    pub(super) async fn forget_snapshots(
        &self,
        due: &mut Due,
        tried: &mut Tried<ThreadId>,
    ) -> Result<(), WorkerError> {
        if trial::is_on(self.home()) {
            return Ok(());
        }
        let (now, worker) = (now_ms(), self.worker());
        let stays_ms = worker.advanced().archived_stays_ms();
        let by = stays_ms.map(|stays| now.saturating_sub(stays));
        let old = worker.look_up(|reads| reads.to_forget(by))?;
        let old = old.iter().map(|(thread, summary)| (*thread, summary));
        let due = due.look(old, stays_ms, now, Instant::now());
        let made_room = worker.threads_that_make_room()?;
        let made_room = worker.look_up(|reads| reads.these(&made_room))?;
        let made_room = made_room
            .into_iter()
            .filter(|(_, _, local)| local.removed && !local.forgotten);
        let goes: BTreeSet<_> = due
            .into_iter()
            .chain(made_room.map(|(thread, ..)| thread))
            .collect();
        for thread in goes {
            if tried.is_too_soon(&thread, Instant::now()) {
                continue;
            }
            let gone = worker.forget_folder(thread, now_ms()).await;
            match log_error("couldn't delete a thread's snapshot", gone) {
                Some(()) => tried.went_well(&thread),
                None => tried.in_vain(thread, Instant::now()),
            }
        }
        Ok(())
    }
}
