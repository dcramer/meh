use super::{Serving, Source};
use crate::{
    log_error,
    mcp::{Cause, Refusal},
    now_ms,
    words::truncate,
    worker::Worker,
};
use meh_link::{api::ConnectorUse, seen};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const KEPT: &str = "connectors_tried";
pub const STILL_NEWS_AFTER_MS: u64 = 60 * 1000;
pub const LONGEST_PROBLEM: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tried {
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

impl Tried {
    pub fn listed(now: u64) -> Self {
        Self {
            worked_ms: Some(now),
            failed: None,
        }
    }

    pub fn worked(&mut self, now: u64) {
        let last = self.worked_ms.filter(|_| self.failed.is_none());
        if last.is_none_or(|last| now.saturating_sub(last) >= STILL_NEWS_AFTER_MS) {
            *self = Self::listed(now);
        }
    }

    pub fn failed(&mut self, now: u64, why: &Refusal) {
        self.failed = Some(Failed {
            at_ms: now,
            problem: truncate(&seen::on_one_line(&why.message), LONGEST_PROBLEM),
            cause: why.cause,
            printed: why.printed.clone(),
        });
    }

    pub fn was_refused(&self) -> bool {
        let failed = self.failed.as_ref();
        failed.is_some_and(|failed| failed.cause == Cause::NotLetIn)
    }

    pub fn tell(&self, used: &mut ConnectorUse) {
        used.worked_ms = self.worked_ms;
        if let Some(failed) = &self.failed {
            used.failed_ms = Some(failed.at_ms);
            used.problem = Some(failed.problem.clone());
            used.was_refused = self.was_refused();
            used.lacks_its_program = failed.cause == Cause::NoProgram;
            used.printed.clone_from(&failed.printed);
        }
    }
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
        self.change(serving, |tried| *tried = Tried::listed(now_ms()));
    }

    pub fn worked(&self, serving: &Serving) -> bool {
        self.change(serving, |tried| tried.worked(now_ms()))
    }

    pub fn failed(&self, serving: &Serving, why: &Refusal) -> bool {
        self.change(serving, |tried| tried.failed(now_ms(), why))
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
        if let Some(tried) = kept.get(&serving.key()) {
            tried.tell(used);
        }
    }

    fn save(&self, kept: &BTreeMap<String, Tried>) {
        let saved = self.worker.set_setting(KEPT, kept);
        log_error("couldn't save how connectors did", saved);
    }
}
