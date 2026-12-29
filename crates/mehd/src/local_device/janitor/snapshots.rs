use super::RetryBackoff;
use crate::{local_device::LocalDevice, log_error, worker::WorkerError};
use meh_daemon_common::update::rollback;
use meh_proto::id::ThreadId;
use std::time::Instant;

impl LocalDevice {
    pub(super) async fn forget_snapshots(
        &self,
        backoff: &mut RetryBackoff<ThreadId>,
    ) -> Result<(), WorkerError> {
        if rollback::is_on_trial(self.home()) {
            return Ok(());
        }
        let worker = self.worker();
        for thread in worker.look_up(|reads| reads.to_forget())? {
            if backoff.is_backing_off(&thread, Instant::now()) {
                continue;
            }
            let gone = worker.forget_folder(thread).await;
            match log_error("couldn't delete a thread's snapshot", gone) {
                Some(()) => backoff.clear(&thread),
                None => backoff.record_failure(thread, Instant::now()),
            }
        }
        Ok(())
    }
}
