use crate::{
    Gateway, Keep, While,
    components::{artifacts, extensions::OwnCache},
    shared::{
        extension_http::{ExtensionHttp, SendFailure},
        permissions::{
            Approval, delete_tool_receipt, host_supports_idempotency,
            save_tool_receipt_may_have_worked, save_tool_receipt_started,
        },
    },
    workflows::artifacts::snapshot::{
        ArtifactMetadataView, PinnedArtifactSnapshot, answer_snapshot_read, load_pinned_snapshot,
    },
};
use meh_extensions::{Ask, HttpAsk, OfArtifact};
use meh_proto::{extension::fits, id::DeviceId};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex};

use super::action::ExtensionToolAction;

type Said<T> = std::result::Result<T, String>;

pub struct ReadOnlyToolHost {
    snapshot: Option<PinnedArtifactSnapshot>,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl ReadOnlyToolHost {
    pub fn new(snapshot: Option<PinnedArtifactSnapshot>) -> Self {
        Self {
            snapshot,
            bundles: Mutex::default(),
        }
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { .. }) => {
                Err("describe is read-only and can't save".to_owned())
            }
            Ask::Artifact(of) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(_) => Err("describe is read-only and can't make HTTP requests".to_owned()),
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

pub struct AutoToolHost {
    gateway: Gateway,
    caller_worker: DeviceId,
    extension_id: String,
    http: ExtensionHttp,
    metadata: Option<ArtifactMetadataView>,
    lazy_snapshot: tokio::sync::OnceCell<PinnedArtifactSnapshot>,
    is_sandboxed: bool,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
    cache: OwnCache,
}

impl AutoToolHost {
    pub fn new(
        gateway: Gateway,
        caller_worker: DeviceId,
        extension_id: String,
        (hosts, drawn_for): (Vec<String>, Option<String>),
        metadata: Option<ArtifactMetadataView>,
        is_sandboxed: bool,
    ) -> Self {
        let cache = gateway.with(|core| OwnCache::of(&core.view(), &extension_id));
        let http = ExtensionHttp::new(gateway.clone(), extension_id.clone(), hosts, drawn_for);
        Self {
            gateway,
            caller_worker,
            extension_id,
            http,
            metadata,
            lazy_snapshot: tokio::sync::OnceCell::new(),
            is_sandboxed,
            bundles: Mutex::default(),
            cache,
        }
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { keep }) => {
                if self.is_sandboxed {
                    return Err(
                        "sandboxed threads and artifacts can't save external state".to_owned()
                    );
                }
                let Some(meta) = &self.metadata else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let next = (!keep.is_null()).then_some(keep);
                if let Some(ref val) = next
                    && !fits(val)
                {
                    return Err(
                        "that's more than an extension can keep about an artifact".to_owned()
                    );
                }
                let artifact_id = meta.summary.id;
                let extension_id = self.extension_id.clone();
                self.gateway
                    .with(|core| {
                        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                            artifacts::save_extension_note(
                                step,
                                artifact_id,
                                &extension_id,
                                next.as_ref(),
                            )
                        })
                    })
                    .map_err(|err| err.to_string())?;
                Ok(Value::Null)
            }
            Ask::Artifact(of) => {
                let Some(meta) = &self.metadata else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let snapshot = self
                    .lazy_snapshot
                    .get_or_try_init(|| async {
                        load_pinned_snapshot(
                            &self.gateway,
                            self.caller_worker,
                            meta.summary.id,
                            Some(meta.summary.latest_version),
                            Some(meta.summary.ownership_generation),
                            true,
                            &self.extension_id,
                        )
                        .await
                        .map_err(|err| err.to_string())
                    })
                    .await?;
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(http_ask) => {
                if self.is_sandboxed {
                    return Err(
                        "sandboxed threads and artifacts can't make external network requests"
                            .to_owned(),
                    );
                }
                let prepared = self.http.prepare(http_ask, &self.bundles).await?;
                let host = prepared.host().to_owned();
                let sent = self.http.send(prepared).await;
                sent.map(|answered| answered.response)
                    .map_err(|failure| failure.words(&host))
            }
            Ask::Cache(_) if self.is_sandboxed => {
                Err("sandboxed threads and artifacts can't save external state".to_owned())
            }
            Ask::Cache(ask) => self.cache.run(ask).await,
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

#[derive(Default)]
struct ApprovedState {
    last_host: Option<String>,
    may_have_worked: Option<String>,
    had_uncertain_write: bool,
}

pub struct ApprovedToolHost {
    gateway: Gateway,
    approval: Approval<ExtensionToolAction>,
    http: ExtensionHttp,
    snapshot: Option<PinnedArtifactSnapshot>,
    bundles: Mutex<BTreeMap<String, Vec<u8>>>,
    cache: OwnCache,
    state: Mutex<ApprovedState>,
}

impl ApprovedToolHost {
    pub fn new(
        gateway: Gateway,
        approval: Approval<ExtensionToolAction>,
        hosts: Vec<String>,
        snapshot: Option<PinnedArtifactSnapshot>,
    ) -> Self {
        let action = approval.action();
        let extension = action.extension.as_str();
        let cache = gateway.with(|core| OwnCache::of(&core.view(), extension));
        let http = ExtensionHttp::new(
            gateway.clone(),
            extension.to_owned(),
            hosts,
            action.drawn_for.clone(),
        );
        Self {
            gateway,
            approval,
            http,
            snapshot,
            bundles: Mutex::default(),
            cache,
            state: Mutex::default(),
        }
    }

    pub fn may_have_worked(&self) -> Option<String> {
        self.state.lock().unwrap().may_have_worked.clone()
    }

    pub fn had_uncertain_write(&self) -> bool {
        self.state.lock().unwrap().had_uncertain_write
    }

    pub fn last_host(&self) -> Option<String> {
        self.state.lock().unwrap().last_host.clone()
    }

    pub fn clear_started_receipt(&self) {
        let key = self.approval.action().idempotency_key.clone();
        let by = Some(self.approval.by());
        let _ = self.gateway.with(|core| {
            core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                delete_tool_receipt(step, &key)
            })
        });
    }

    fn save_started_receipt(&self, host: &str) -> Said<()> {
        let action = self.approval.action();
        let by = Some(self.approval.by());
        let saved = self.gateway.with(|core| {
            core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                save_tool_receipt_started(
                    step,
                    &action.idempotency_key,
                    self.approval.request(),
                    action.extension.as_str(),
                    &action.tool,
                    self.snapshot.as_ref().map(|snapshot| snapshot.summary.id),
                    Some(host),
                )
            })
        });
        saved.map_err(|error| error.to_string())
    }

    fn save_uncertain_receipt(&self, why: String) {
        let key = self.approval.action().idempotency_key.clone();
        let by = Some(self.approval.by());
        let _ = self.gateway.with(|core| {
            core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                save_tool_receipt_may_have_worked(step, &key, &why)
            })
        });
        self.state.lock().unwrap().may_have_worked = Some(why);
    }

    async fn http(&self, ask: HttpAsk) -> Said<Value> {
        let prepared = self.http.prepare(ask, &self.bundles).await?;
        let host = prepared.host().to_owned();
        let is_write = prepared.is_write();
        let is_unsafe_to_repeat = is_write && !host_is_idempotent(&self.gateway, &host);
        if is_write {
            self.save_started_receipt(&host)?;
        }
        let failure = match self.http.send(prepared).await {
            Ok(answered) => {
                if is_write && (400..500).contains(&answered.status) {
                    self.clear_started_receipt();
                }
                let mut state = self.state.lock().unwrap();
                state.last_host = Some(host);
                state.had_uncertain_write = false;
                return Ok(answered.response);
            }
            Err(failure) => failure,
        };
        let words = failure.words(&host);
        let reason = match &failure {
            SendFailure::NeverArrived | SendFailure::Redirected(_) => None,
            SendFailure::Lost => Some("connection lost"),
            SendFailure::TimedOut => Some("timed out"),
            SendFailure::ServerError(_) => Some(&*words),
            SendFailure::Unread { is_idempotent, .. } => (!is_idempotent).then_some(&*words),
        };
        if is_write {
            match failure.did_nothing() {
                true => self.clear_started_receipt(),
                false => self.state.lock().unwrap().had_uncertain_write = true,
            }
        }
        if let Some(reason) = reason.filter(|_| is_unsafe_to_repeat) {
            self.save_uncertain_receipt(may_have_run(&host, reason));
        }
        Err(words)
    }

    pub async fn answer(&self, ask: Ask) -> Said<Value> {
        match ask {
            Ask::Artifact(OfArtifact::ArtifactSave { keep }) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let next = (!keep.is_null()).then_some(keep);
                if let Some(ref val) = next
                    && !fits(val)
                {
                    return Err(
                        "that's more than an extension can keep about an artifact".to_owned()
                    );
                }
                let artifact_id = snapshot.summary.id;
                let extension_id = self.approval.action().extension.as_str().to_owned();
                let by = Some(self.approval.by());
                let saved = self.gateway.with(|core| {
                    core.save_by(by, While::ItsTheGateway, Keep::ForSure, |step| {
                        artifacts::save_extension_note(
                            step,
                            artifact_id,
                            &extension_id,
                            next.as_ref(),
                        )
                    })
                });
                saved.map_err(|err| err.to_string())?;
                Ok(Value::Null)
            }
            Ask::Artifact(of) => {
                let Some(snapshot) = &self.snapshot else {
                    return Err("this tool has no target artifact".to_owned());
                };
                let excludes_state = self
                    .approval
                    .action()
                    .target_artifact
                    .as_ref()
                    .is_some_and(|pin| !pin.include_state);
                if excludes_state {
                    match of {
                        OfArtifact::ArtifactBundle {
                            include_state: true,
                        } => {
                            return Err("this approval did not include saved state".to_owned());
                        }
                        OfArtifact::ArtifactState => {
                            return Ok(json!({}));
                        }
                        _ => {}
                    }
                }
                answer_snapshot_read(snapshot, &self.bundles, of)
            }
            Ask::Http(http_ask) => self.http(http_ask).await,
            Ask::Cache(ask) => self.cache.run(ask).await,
            _ => Err("this tool can't ask for that".to_owned()),
        }
    }
}

pub fn may_have_run(host: &str, why: &str) -> String {
    format!(
        "It may have worked on {host} ({why}), and {host} hasn't confirmed that trying again is safe. Check {host} first."
    )
}

fn host_is_idempotent(gateway: &Gateway, host: &str) -> bool {
    let found = gateway.with(|core| core.view().read(|db| host_supports_idempotency(db, host)));
    found.unwrap_or(false)
}
