use crate::{log_error, now_ms, worker::Worker};
use meh_daemon_common::{
    mcp::Refusal,
    mcp_servers::{ConnectionStatus, ServerConfig, ServerSource},
};
use meh_link::api::ConnectorUse;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

const KEPT: &str = "connectors_tried";

pub struct ConnectionStatuses {
    worker: Worker,
    kept: Mutex<BTreeMap<String, ConnectionStatus>>,
}

impl ConnectionStatuses {
    pub fn new(worker: Worker) -> Self {
        let kept = log_error("couldn't read how connectors did", worker.setting(KEPT));
        Self {
            worker,
            kept: Mutex::new(kept.unwrap_or_default()),
        }
    }

    pub fn listed_its_tools(&self, serving: &ServerConfig) {
        self.change(serving, |status| {
            *status = ConnectionStatus::connected(now_ms())
        });
    }

    pub fn worked(&self, serving: &ServerConfig) -> bool {
        self.change(serving, |status| status.worked(now_ms()))
    }

    pub fn failed(&self, serving: &ServerConfig, why: &Refusal) -> bool {
        self.change(serving, |status| status.failed(now_ms(), why))
    }

    fn change(&self, serving: &ServerConfig, change: impl FnOnce(&mut ConnectionStatus)) -> bool {
        if !matches!(serving.source, ServerSource::Connector(_)) {
            return false;
        }
        let mut kept = self.kept.lock().unwrap();
        let status = kept.entry(serving.key()).or_default();
        let before = status.clone();
        change(status);
        let has_changed = *status != before;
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

    pub fn fill_use(&self, serving: &ServerConfig, used: &mut ConnectorUse) {
        let kept = self.kept.lock().unwrap();
        if let Some(status) = kept.get(&serving.key()) {
            status.fill_use(used);
        }
    }

    fn save(&self, kept: &BTreeMap<String, ConnectionStatus>) {
        let saved = self.worker.set_setting(KEPT, kept);
        log_error("couldn't save how connectors did", saved);
    }
}
