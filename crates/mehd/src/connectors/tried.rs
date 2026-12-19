use super::{Serving, Source};
use crate::{
    log_error,
    mcp::{Cause, Refusal, shortened},
    now_ms,
    worker::Worker,
};
use meh_link::{api::ConnectorUse, seen};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const KEPT: &str = "connectors_tried";
const STILL_NEWS_AFTER_MS: u64 = 60 * 1000;
pub const LONGEST_PROBLEM: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Tried {
    worked_ms: Option<u64>,
    failed: Option<Failed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Failed {
    at_ms: u64,
    problem: String,
    #[serde(default)]
    cause: Cause,
    #[serde(default)]
    printed: String,
}

pub struct AllTried {
    worker: Worker,
    kept: Mutex<BTreeMap<String, Tried>>,
}

impl AllTried {
    pub fn new(worker: Worker) -> Self {
        let kept = log_error("couldn't read how connectors did", worker.setting(KEPT));
        Self {
            worker,
            kept: Mutex::new(kept.unwrap_or_default()),
        }
    }

    pub fn listed_its_tools(&self, serving: &Serving) {
        let worked = Tried {
            worked_ms: Some(now_ms()),
            failed: None,
        };
        self.change(serving, |tried| *tried = worked);
    }

    pub fn worked(&self, serving: &Serving) -> bool {
        let now = now_ms();
        self.change(serving, |tried| {
            let last = tried.worked_ms.filter(|_| tried.failed.is_none());
            if last.is_none_or(|last| now.saturating_sub(last) >= STILL_NEWS_AFTER_MS) {
                (tried.worked_ms, tried.failed) = (Some(now), None);
            }
        })
    }

    pub fn failed(&self, serving: &Serving, why: &Refusal) -> bool {
        let failed = Failed {
            at_ms: now_ms(),
            problem: shortened(&seen::on_one_line(&why.message), LONGEST_PROBLEM),
            cause: why.cause,
            printed: why.printed.clone(),
        };
        self.change(serving, |tried| tried.failed = Some(failed))
    }

    fn change(&self, serving: &Serving, change: impl FnOnce(&mut Tried)) -> bool {
        if !matches!(serving.source, Source::Connector(_)) {
            return false;
        }
        let mut kept = self.kept.lock().unwrap();
        let tried = kept.entry(serving.key()).or_default();
        let before = tried.clone();
        change(tried);
        let has_changed = *tried != before;
        if has_changed {
            self.save(&kept);
        }
        has_changed
    }

    pub fn keep_only(&self, keys: &BTreeSet<String>) {
        let mut kept = self.kept.lock().unwrap();
        let before = kept.len();
        kept.retain(|key, _| keys.contains(key));
        if kept.len() != before {
            self.save(&kept);
        }
    }

    pub fn tell(&self, serving: &Serving, used: &mut ConnectorUse) {
        let kept = self.kept.lock().unwrap();
        let Some(tried) = kept.get(&serving.key()) else {
            return;
        };
        used.worked_ms = tried.worked_ms;
        if let Some(failed) = &tried.failed {
            used.failed_ms = Some(failed.at_ms);
            used.problem = Some(failed.problem.clone());
            used.was_refused = failed.cause == Cause::NotLetIn;
            used.lacks_its_program = failed.cause == Cause::NoProgram;
            used.printed.clone_from(&failed.printed);
        }
    }

    fn save(&self, kept: &BTreeMap<String, Tried>) {
        let saved = self.worker.set_setting(KEPT, kept);
        log_error("couldn't save how connectors did", saved);
    }
}
