use super::Tried;
use crate::{log_error, outpost::Outpost, update::rollback, worker::WorkerError};
use meh_proto::id::ThreadId;
use std::time::Instant;

impl Outpost {
    pub(super) async fn forget_snapshots(
        &self,
        tried: &mut Tried<ThreadId>,
    ) -> Result<(), WorkerError> {
        if rollback::is_on_trial(self.home()) {
            return Ok(());
        }
        let worker = self.worker();
        for thread in worker.look_up(|reads| reads.to_forget())? {
            if tried.is_too_soon(&thread, Instant::now()) {
                continue;
            }
            let gone = worker.forget_folder(thread).await;
            match log_error("couldn't delete a thread's snapshot", gone) {
                Some(()) => tried.went_well(&thread),
                None => tried.in_vain(thread, Instant::now()),
            }
        }
        Ok(())
    }
}
