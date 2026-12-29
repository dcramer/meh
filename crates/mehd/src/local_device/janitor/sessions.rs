use super::RetryBackoff;
use crate::{local_device::LocalDevice, log_error, store::sessions::Left, worker::WorkerError};
use meh_daemon_common::update::rollback::is_on_trial;
use meh_proto::id::ProfileId;
use std::{collections::BTreeMap, time::Instant};

const MOST_AT_ONCE: usize = 20;

impl LocalDevice {
    pub(super) async fn forget_sessions(
        &self,
        backoff: &mut RetryBackoff<Left>,
    ) -> Result<(), WorkerError> {
        let mut of = BTreeMap::<ProfileId, Vec<Left>>::new();
        for (profile, left) in self.worker().look_up(|reads| reads.sessions_left())? {
            if !backoff.is_backing_off(&left, Instant::now()) {
                of.entry(profile).or_default().push(left);
            }
        }
        if of.is_empty() || is_on_trial(self.home()) {
            return Ok(());
        }
        for (profile, mut left) in of {
            left.sort_by_key(|its| backoff.has_failed(its));
            let now = &left[..left.len().min(MOST_AT_ONCE)];
            let gone = self.worker().forget_sessions(profile, now).await;
            let gone = log_error("couldn't delete agents' sessions", gone);
            if gone.is_some() {
                left.truncate(MOST_AT_ONCE);
            }
            let gone = gone.unwrap_or_default();
            if !gone.is_empty() {
                self.measures_soon();
            }
            for its in left {
                match gone.contains(&its) {
                    true => backoff.clear(&its),
                    false => backoff.record_failure(its, Instant::now()),
                }
            }
        }
        Ok(())
    }
}
