use super::Tried;
use crate::{desk::Desk, log_error, update::trial, worker::WorkerError};
use meh_proto::id::ThreadId;
use std::time::Instant;

impl Desk {
    pub(super) async fn forget_snapshots(
        &self,
        tried: &mut Tried<ThreadId>,
    ) -> Result<(), WorkerError> {
        if trial::is_on(self.home()) {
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
