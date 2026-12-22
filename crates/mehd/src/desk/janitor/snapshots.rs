use crate::{desk::Desk, now_ms, worker::WorkerError};
use meh_thread::Due;
use std::{collections::BTreeSet, time::Instant};

impl Desk {
    pub(super) async fn forget_snapshots(&self, due: &mut Due) -> Result<(), WorkerError> {
        let (now, worker) = (now_ms(), self.worker());
        let stays_ms = worker.advanced().archived_stays_ms();
        let old = match stays_ms {
            Some(stays) => worker.look_up(|reads| reads.to_forget(now.saturating_sub(stays)))?,
            None => vec![],
        };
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
        let mut went = Ok(());
        for thread in goes {
            went = went.and(worker.forget_folder(thread, now_ms()).await);
        }
        went
    }
}
