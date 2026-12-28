use super::{Result, Shared, Update, Worker};
use crate::{log_error, now_ms};
use meh_link::api::projects::FailedSetup;
use meh_proto::id::{ProjectId, ThreadId};
use std::collections::BTreeMap;

const FAILED: &str = "setups_failed";

type All = BTreeMap<ProjectId, FailedSetup>;

impl Shared {
    pub(super) fn setup_ended(&self, thread: ThreadId, script: &str, failed_at: Option<u64>) {
        let changed = self.store.with(|store| {
            let Some(project) = store.target(thread)?.project() else {
                return Ok(false);
            };
            let mut all: All = store.setting(FAILED)?;
            let is_its = all.get(&project).is_some_and(|its| its.script == script);
            if let Some(seq) = failed_at {
                let failed = FailedSetup {
                    thread,
                    seq,
                    at_ms: now_ms(),
                    script: script.to_owned(),
                };
                all.insert(project, failed);
            } else if is_its {
                all.remove(&project);
            } else {
                return Ok(false);
            }
            store.set_setting(FAILED, &all).map(|()| true)
        });
        if log_error("couldn't keep how a setup ended", changed) == Some(true) {
            let _ = self.updates.send(Update::SetupsChanged);
        }
    }
}

impl Worker {
    pub fn failed_setups(
        &self,
        still_has: impl Fn(ProjectId, &str) -> bool,
    ) -> Result<BTreeMap<ProjectId, FailedSetup>> {
        Ok(self.shared.store.with(|store| {
            let mut all: All = store.setting(FAILED)?;
            let before = all.len();
            all.retain(|project, its| still_has(*project, &its.script));
            if all.len() != before {
                store.set_setting(FAILED, &all)?;
            }
            Ok::<_, crate::store::StoreError>(all)
        })?)
    }
}
