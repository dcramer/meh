use super::LocalDevice;
use meh_link::api::Report;
use meh_proto::id::ProfileId;
use std::{
    collections::BTreeSet,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use tokio::sync::Notify;

const BETWEEN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Due {
    profiles: Mutex<BTreeSet<ProfileId>>,
    more: Notify,
}

impl Due {
    pub(super) fn add(&self, profiles: impl IntoIterator<Item = ProfileId>) {
        let mut due = self.profiles.lock().unwrap_or_else(PoisonError::into_inner);
        due.extend(profiles);
        drop(due);
        self.more.notify_one();
    }

    async fn next(&self) -> BTreeSet<ProfileId> {
        self.more.notified().await;
        let mut due = self.profiles.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *due)
    }
}

impl LocalDevice {
    pub async fn follow_limits(self) {
        loop {
            let mut has_asked = false;
            for profile in self.0.limits_due.next().await {
                has_asked |= self.look_at_limits(profile).await;
            }
            if has_asked {
                tokio::time::sleep(BETWEEN).await;
            }
        }
    }

    async fn look_at_limits(&self, profile: ProfileId) -> bool {
        if self.worker().agent_is_off(profile) {
            return false;
        }
        match self.catalog().limits(profile).await {
            Ok(None) => return false,
            Ok(Some(readings)) => self.report(Report::Quota { profile, readings }),
            Err(error) => tracing::warn!(
                "exception.message" = %error,
                "couldn't ask an agent for a profile's limits"
            ),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
        runner::SignInSpec,
        test_worker,
    };
    use meh_proto::{profile::Harness, quota::Reading};
    use std::{path::Path, sync::Arc};
    use tokio::time::Instant;

    struct SaysWhenAsked(ProfileId);

    impl Catalog for SaysWhenAsked {
        fn prepare(&self, _: Launch) -> Reply<'_, Prepared, NotStarted> {
            unreachable!()
        }
        fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
        fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
            unreachable!()
        }
        fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
            unreachable!()
        }
        fn limits(&self, id: ProfileId) -> Reply<'_, Option<Vec<Reading>>> {
            let says = (id == self.0).then(Vec::new);
            Box::pin(async { Ok(says) })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn turns_that_end_together_ask_once_and_the_next_waits_its_turn() {
        let [asked, works_it_out] = [1, 2].map(ProfileId::made_at);
        let folder = meh_testing::TestDir::new();
        let local_device =
            test_worker::local_device_with_catalog(&folder, Arc::new(SaysWhenAsked(asked)));
        let mut reports = local_device.0.reporting.listen();
        let mut said = async || loop {
            if let Report::Quota { profile, .. } = reports.recv().await.unwrap() {
                return (profile, Instant::now());
            }
        };
        let following = tokio::spawn(local_device.clone().follow_limits());

        local_device.0.limits_due.add([works_it_out]);
        tokio::time::sleep(Duration::from_millis(1)).await;
        let began = Instant::now();
        local_device.0.limits_due.add([asked]);
        local_device.0.limits_due.add([asked]);
        assert_eq!(said().await, (asked, began), "the other one costs no wait");

        local_device.0.limits_due.add([asked]);
        local_device.0.limits_due.add([asked]);
        assert_eq!(said().await, (asked, began + BETWEEN));
        let more = tokio::time::timeout(BETWEEN * 5, said()).await;
        assert!(more.is_err(), "nothing is asked while no turn ends");
        following.abort();
    }
}
