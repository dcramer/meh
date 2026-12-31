use crate::{Gateway, test_harness::Worker};
use meh_link::{
    api::{
        GatewayEnvelope, GatewayRequest, Report, WorkerInfo,
        artifacts::{
            ArtifactBlobSelection, ArtifactLocation, ArtifactsThere, CreateArtifactReply,
            CreateArtifactRequest, EditArtifactReply, EditArtifactRequest,
            ListArtifactVersionsReply, ManageArtifactAction, MoveArtifactTarget,
            WorkerArtifactChange, WorkerArtifactCreated, WorkerArtifactData, WorkerArtifactEdited,
            WorkerArtifactEvent, WorkerArtifactManaged, WorkerArtifactStateMutated,
        },
        gateway_rpc,
        worker_commands::WorkerCommand,
    },
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{
        ArtifactFileMeta, ArtifactKind, ArtifactManifest, ArtifactSummary, ArtifactVersion,
        INDEX_HTML, MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION, MAX_RECEIPTS_PER_ARTIFACT,
        RETAINED_CHECKPOINTS, RETAINED_VERSIONS, StateMutation, StateMutationOutcome,
        apply_file_edits, apply_state_ops, guess_mime, normalize_icon, normalize_name,
        validate_rel_path, validate_state_json,
    },
    id::{ArtifactId, DeviceId, SpaceId, ThreadId},
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::{sync::mpsc, task::JoinHandle};

#[derive(Clone)]
struct StoredArtifact {
    summary: ArtifactSummary,
    space: Option<SpaceId>,
    created_by: ThreadId,
    idempotency_key: Option<String>,
    versions: BTreeMap<u64, ArtifactVersion>,
    state: Value,
    receipts: Vec<(String, u64, u32)>,
}

struct StoreInner {
    own_device: DeviceId,
    generation: u64,
    seq: u64,
    now: u64,
    artifacts: BTreeMap<ArtifactId, StoredArtifact>,
    blobs: BTreeMap<String, Vec<u8>>,
}

impl StoreInner {
    fn new(own_device: DeviceId) -> Self {
        Self {
            own_device,
            generation: 1,
            seq: 0,
            now: 1_700_000_000_000,
            artifacts: BTreeMap::new(),
            blobs: BTreeMap::new(),
        }
    }

    fn tick(&mut self) -> u64 {
        self.now += 10;
        self.now
    }

    fn put_blob(&mut self, bytes: &[u8]) -> String {
        let hash = sha256_hex(bytes);
        self.blobs
            .entry(hash.clone())
            .or_insert_with(|| bytes.to_vec());
        hash
    }

    fn ids(&self) -> BTreeSet<ArtifactId> {
        self.artifacts.keys().copied().collect()
    }

    fn create(
        &mut self,
        location: ArtifactLocation,
        is_sandboxed: bool,
        req: &CreateArtifactRequest,
    ) -> Result<(WorkerArtifactCreated, Option<WorkerArtifactEvent>), RpcError> {
        let name = normalize_name(&req.name).map_err(RpcError::from)?;
        let icon = normalize_icon(req.icon.as_deref()).map_err(RpcError::from)?;
        if let Some(idem) = req.idempotency_key.as_deref().filter(|s| !s.is_empty())
            && let Some(existing) = self.artifacts.values().find(|a| {
                a.created_by == req.thread
                    && a.summary.owner == location.owner
                    && a.idempotency_key.as_deref() == Some(idem)
            })
        {
            let ver = existing
                .versions
                .get(&existing.summary.latest_version)
                .unwrap();
            return Ok((
                WorkerArtifactCreated {
                    reply: CreateArtifactReply {
                        summary: existing.summary.clone(),
                        files: ver.files.clone(),
                        created: false,
                    },
                    worker_generation: self.generation,
                    seq: self.seq,
                },
                None,
            ));
        }

        let manifest = self.store_files(req.kind, &req.files)?;
        let initial_state = req
            .initial_state
            .clone()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let state_bytes = validate_state_json(&initial_state).map_err(RpcError::from)?;
        let checkpoint_hash = self.put_blob(&state_bytes);
        let now = self.tick();
        let id = ArtifactId::made_at(now);
        let summary = ArtifactSummary {
            id,
            kind: req.kind,
            owner: location.owner,
            owner_device: Some(self.own_device),
            ownership_generation: 0,
            name,
            icon,
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 0,
            has_errors: false,
            is_sandboxed,
            created_at_ms: now,
            updated_at_ms: now,
            archived_at_ms: None,
        };
        let version = ArtifactVersion {
            version: 1,
            files: manifest.clone(),
            state_schema_version: 1,
            state_checkpoint_hash: Some(checkpoint_hash),
            note: None,
            created_at_ms: now,
        };
        self.artifacts.insert(
            id,
            StoredArtifact {
                summary: summary.clone(),
                space: location.space,
                created_by: req.thread,
                idempotency_key: req.idempotency_key.clone().filter(|s| !s.is_empty()),
                versions: BTreeMap::from([(1, version)]),
                state: initial_state,
                receipts: Vec::new(),
            },
        );
        self.seq += 1;
        let event = WorkerArtifactEvent {
            artifact: id,
            worker_generation: self.generation,
            seq: self.seq,
            ownership_generation: 0,
            change: WorkerArtifactChange::Created {
                summary: summary.clone(),
            },
        };
        Ok((
            WorkerArtifactCreated {
                reply: CreateArtifactReply {
                    summary,
                    files: manifest,
                    created: true,
                },
                worker_generation: self.generation,
                seq: self.seq,
            },
            Some(event),
        ))
    }

    fn edit(
        &mut self,
        caller_sandboxed: bool,
        req: &EditArtifactRequest,
    ) -> Result<(WorkerArtifactEdited, Option<WorkerArtifactEvent>), RpcError> {
        let now = self.tick();
        let entry = self
            .artifacts
            .get(&req.artifact)
            .cloned()
            .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
        if caller_sandboxed && !entry.summary.is_sandboxed {
            return Err(RpcError::from(
                "sandboxed thread cannot edit an untainted artifact",
            ));
        }
        if entry.summary.archived_at_ms.is_some() {
            return Err(RpcError::from(
                "archived artifact must be restored before editing",
            ));
        }
        if entry.summary.latest_version != req.expected_version {
            return Err(RpcError::from(format!(
                "version conflict: expected v{}, current is v{}",
                req.expected_version, entry.summary.latest_version
            )));
        }
        let prev = entry
            .versions
            .get(&entry.summary.latest_version)
            .cloned()
            .ok_or_else(|| RpcError::from("missing latest version"))?;
        let mut next_manifest = if req.replace_files {
            ArtifactManifest::new()
        } else {
            prev.files.clone()
        };
        for del in &req.delete_files {
            let clean = validate_rel_path(del).map_err(RpcError::from)?;
            next_manifest.remove(&clean);
        }
        for (path, bytes) in &req.put_files {
            let clean = validate_rel_path(path).map_err(RpcError::from)?;
            let hash = self.put_blob(&bytes.0);
            next_manifest.insert(
                clean.clone(),
                ArtifactFileMeta {
                    hash,
                    mime: guess_mime(&clean).to_owned(),
                    bytes: bytes.0.len() as u64,
                },
            );
        }
        if !req.edits.is_empty() {
            let target = req.file.as_deref().unwrap_or(INDEX_HTML);
            let clean = validate_rel_path(target).map_err(RpcError::from)?;
            let meta = next_manifest.get(&clean).ok_or_else(|| {
                RpcError::from(format!("file {clean} does not exist in artifact"))
            })?;
            let raw = self
                .blobs
                .get(&meta.hash)
                .ok_or_else(|| RpcError::from("blob missing"))?;
            let text = String::from_utf8(raw.clone())
                .map_err(|_| RpcError::from(format!("file {clean} is not valid UTF-8 text")))?;
            let edited = apply_file_edits(&text, &req.edits).map_err(RpcError::from)?;
            let hash = self.put_blob(edited.as_bytes());
            next_manifest.insert(
                clean.clone(),
                ArtifactFileMeta {
                    hash,
                    mime: guess_mime(&clean).to_owned(),
                    bytes: edited.len() as u64,
                },
            );
        }
        if next_manifest.is_empty() {
            return Err(RpcError::from("artifact must contain at least one file"));
        }
        if next_manifest.len() > MAX_FILES_PER_VERSION {
            return Err(RpcError::from("too many files"));
        }
        let total: u64 = next_manifest.values().map(|f| f.bytes).sum();
        if total as usize > MAX_BUNDLE_BYTES {
            return Err(RpcError::from("artifact bundle exceeds maximum size"));
        }
        if entry.summary.kind == ArtifactKind::Widget && !next_manifest.contains_key(INDEX_HTML) {
            return Err(RpcError::from("widget artifact must include index.html"));
        }

        let mut state = entry.state.clone();
        let mut state_rev = entry.summary.state_rev;
        let mut state_schema_version = entry.summary.state_schema_version;
        let mut state_changed = false;
        if let Some(next_schema) = req.next_state_schema_version {
            if next_schema < state_schema_version {
                return Err(RpcError::from("state_schema_version cannot decrease"));
            }
            if next_schema != state_schema_version {
                state_schema_version = next_schema;
                state_changed = true;
            }
        }
        if !req.state_ops.is_empty() {
            state_changed = true;
        }
        if let Some(expected_rev) = req.expected_state_rev {
            if expected_rev != state_rev {
                return Err(RpcError::from(format!(
                    "state revision conflict: expected rev {expected_rev}, current is rev {state_rev}"
                )));
            }
        } else if state_changed {
            return Err(RpcError::from(format!(
                "state-changing edit requires expected_state_rev (current is rev {state_rev})"
            )));
        }
        if !req.state_ops.is_empty() {
            apply_state_ops(&mut state, &req.state_ops).map_err(RpcError::from)?;
        }

        let mut versions = entry.versions.clone();
        let base_version = if state_changed {
            let live_bytes = validate_state_json(&entry.state).map_err(RpcError::from)?;
            let live_hash = self.put_blob(&live_bytes);
            let latest = versions.get_mut(&entry.summary.latest_version).unwrap();
            if latest.state_checkpoint_hash.as_deref() == Some(live_hash.as_str()) {
                entry.summary.latest_version
            } else if latest.state_checkpoint_hash.is_none()
                && latest.state_schema_version == entry.summary.state_schema_version
            {
                latest.state_checkpoint_hash = Some(live_hash);
                entry.summary.latest_version
            } else {
                let backup_ver = entry.summary.latest_version + 1;
                versions.insert(
                    backup_ver,
                    ArtifactVersion {
                        version: backup_ver,
                        files: prev.files.clone(),
                        state_schema_version: entry.summary.state_schema_version,
                        state_checkpoint_hash: Some(live_hash),
                        note: Some("Before state edit".to_owned()),
                        created_at_ms: now,
                    },
                );
                backup_ver
            }
        } else {
            entry.summary.latest_version
        };

        let checkpoint_hash = if req.save_checkpoint || state_changed {
            let bytes = validate_state_json(&state).map_err(RpcError::from)?;
            Some(self.put_blob(&bytes))
        } else {
            None
        };
        if state_changed {
            state_rev += 1;
        }
        let next_version = base_version + 1;
        versions.insert(
            next_version,
            ArtifactVersion {
                version: next_version,
                files: next_manifest.clone(),
                state_schema_version,
                state_checkpoint_hash: checkpoint_hash,
                note: req.note.clone(),
                created_at_ms: now,
            },
        );
        prune_versions(&mut versions);

        let updated = ArtifactSummary {
            latest_version: next_version,
            state_schema_version,
            state_rev,
            has_errors: false,
            is_sandboxed: entry.summary.is_sandboxed || caller_sandboxed,
            updated_at_ms: now,
            ..entry.summary
        };
        let state_out = state_changed.then(|| state.clone());
        let slot = self.artifacts.get_mut(&req.artifact).unwrap();
        slot.summary = updated.clone();
        slot.versions = versions;
        slot.state = state;

        self.seq += 1;
        let event = WorkerArtifactEvent {
            artifact: req.artifact,
            worker_generation: self.generation,
            seq: self.seq,
            ownership_generation: updated.ownership_generation,
            change: WorkerArtifactChange::VersionUpdated {
                summary: updated.clone(),
                state: state_out.clone(),
            },
        };
        Ok((
            WorkerArtifactEdited {
                reply: EditArtifactReply {
                    summary: updated,
                    files: next_manifest,
                },
                state: state_out,
                worker_generation: self.generation,
                seq: self.seq,
            },
            Some(event),
        ))
    }

    fn read(
        &self,
        artifact: ArtifactId,
        version: Option<u64>,
        known_state_rev: Option<u64>,
        include_state: bool,
        include_checkpoint: bool,
        blobs_sel: &ArtifactBlobSelection,
    ) -> Result<WorkerArtifactData, RpcError> {
        let entry = self
            .artifacts
            .get(&artifact)
            .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
        let target_ver = version.unwrap_or(entry.summary.latest_version);
        let version_info =
            entry.versions.get(&target_ver).cloned().ok_or_else(|| {
                RpcError::from(format!("artifact version {target_ver} not found"))
            })?;
        let is_historical = version.is_some() && target_ver != entry.summary.latest_version;
        let state = if include_state && known_state_rev != Some(entry.summary.state_rev) {
            Some(entry.state.clone())
        } else {
            None
        };
        let checkpoint_state = if include_checkpoint && is_historical {
            version_info
                .state_checkpoint_hash
                .as_deref()
                .and_then(|h| self.blobs.get(h))
                .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        } else {
            None
        };
        let mut blobs = BTreeMap::new();
        match blobs_sel {
            ArtifactBlobSelection::None => {}
            ArtifactBlobSelection::Missing { known_hashes } => {
                for meta in version_info.files.values() {
                    if known_hashes.contains(&meta.hash) || blobs.contains_key(&meta.hash) {
                        continue;
                    }
                    if let Some(raw) = self.blobs.get(&meta.hash) {
                        blobs.insert(meta.hash.clone(), Bytes(raw.clone()));
                    }
                }
            }
            ArtifactBlobSelection::Paths { paths } => {
                for p in paths {
                    let clean = validate_rel_path(p).map_err(RpcError::from)?;
                    if let Some(meta) = version_info.files.get(&clean)
                        && let Some(raw) = self.blobs.get(&meta.hash)
                    {
                        blobs.insert(meta.hash.clone(), Bytes(raw.clone()));
                    }
                }
            }
        }
        Ok(WorkerArtifactData {
            summary: entry.summary.clone(),
            version: version_info,
            state,
            checkpoint_state,
            blobs,
            worker_generation: self.generation,
            seq: self.seq,
        })
    }

    fn list_versions(&self, artifact: ArtifactId) -> Result<ListArtifactVersionsReply, RpcError> {
        let entry = self
            .artifacts
            .get(&artifact)
            .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
        let versions = entry.versions.values().rev().cloned().collect();
        Ok(ListArtifactVersionsReply { versions })
    }

    fn mutate_state(
        &mut self,
        artifact: ArtifactId,
        mutation: &StateMutation,
        caller_thread: Option<ThreadId>,
        caller_sandboxed: bool,
    ) -> Result<(WorkerArtifactStateMutated, Option<WorkerArtifactEvent>), RpcError> {
        if mutation.operation_id.trim().is_empty() {
            return Err(RpcError::from("operation_id cannot be empty"));
        }
        let now = self.tick();
        let entry = self
            .artifacts
            .get_mut(&artifact)
            .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
        if caller_sandboxed && !entry.summary.is_sandboxed {
            return Err(RpcError::from(
                "sandboxed thread cannot mutate an untainted artifact",
            ));
        }
        if entry.summary.archived_at_ms.is_some() {
            return Err(RpcError::from("archived artifact state cannot be mutated"));
        }
        if entry
            .receipts
            .iter()
            .any(|(op, _, _)| op == &mutation.operation_id)
        {
            return Ok((
                WorkerArtifactStateMutated {
                    outcome: StateMutationOutcome::Applied {
                        state_rev: entry.summary.state_rev,
                        state_schema_version: entry.summary.state_schema_version,
                        state: entry.state.clone(),
                    },
                    summary: entry.summary.clone(),
                    worker_generation: self.generation,
                    seq: self.seq,
                },
                None,
            ));
        }
        let conflict = if mutation.state_schema_version != entry.summary.state_schema_version {
            Some("state schema mismatch".to_owned())
        } else if let Some(v) = mutation.base_content_version
            && v != entry.summary.latest_version
        {
            Some("content version mismatch".to_owned())
        } else if mutation.base_state_rev != entry.summary.state_rev {
            Some("state revision conflict".to_owned())
        } else {
            None
        };
        if let Some(reason) = conflict {
            return Ok((
                WorkerArtifactStateMutated {
                    outcome: StateMutationOutcome::Conflict {
                        current_state_rev: entry.summary.state_rev,
                        current_content_version: entry.summary.latest_version,
                        current_state_schema_version: entry.summary.state_schema_version,
                        state: entry.state.clone(),
                        reason,
                    },
                    summary: entry.summary.clone(),
                    worker_generation: self.generation,
                    seq: self.seq,
                },
                None,
            ));
        }
        apply_state_ops(&mut entry.state, &mutation.ops).map_err(RpcError::from)?;
        entry.summary.state_rev += 1;
        entry.summary.updated_at_ms = now;
        if caller_thread.is_some() && caller_sandboxed {
            entry.summary.is_sandboxed = true;
        }
        entry.receipts.push((
            mutation.operation_id.clone(),
            entry.summary.state_rev,
            entry.summary.state_schema_version,
        ));
        if entry.receipts.len() > MAX_RECEIPTS_PER_ARTIFACT {
            let excess = entry.receipts.len() - MAX_RECEIPTS_PER_ARTIFACT;
            entry.receipts.drain(..excess);
        }
        let summary = entry.summary.clone();
        let state = entry.state.clone();
        self.seq += 1;
        let event = WorkerArtifactEvent {
            artifact,
            worker_generation: self.generation,
            seq: self.seq,
            ownership_generation: summary.ownership_generation,
            change: WorkerArtifactChange::StateUpdated {
                summary: summary.clone(),
                state: state.clone(),
            },
        };
        Ok((
            WorkerArtifactStateMutated {
                outcome: StateMutationOutcome::Applied {
                    state_rev: summary.state_rev,
                    state_schema_version: summary.state_schema_version,
                    state,
                },
                summary,
                worker_generation: self.generation,
                seq: self.seq,
            },
            Some(event),
        ))
    }

    fn manage(
        &mut self,
        artifact: ArtifactId,
        action: &ManageArtifactAction,
        actor_thread: Option<ThreadId>,
        actor_sandboxed: bool,
        move_target: Option<MoveArtifactTarget>,
    ) -> Result<(WorkerArtifactManaged, Option<WorkerArtifactEvent>), RpcError> {
        let now = self.tick();
        let entry = self
            .artifacts
            .get(&artifact)
            .cloned()
            .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
        let taint = actor_thread.is_some() && actor_sandboxed;
        if taint && !entry.summary.is_sandboxed {
            return Err(RpcError::from(
                "sandboxed thread cannot modify an untainted artifact",
            ));
        }
        match action {
            ManageArtifactAction::LegacyPromote { .. } => {
                Err(RpcError::from("promote is no longer supported"))
            }
            ManageArtifactAction::Move {
                thread,
                expected_generation,
            } => {
                let target = move_target.ok_or_else(|| RpcError::from("missing move_target"))?;
                if entry.summary.archived_at_ms.is_some() && !target.allow_archived {
                    return Err(RpcError::from("archived artifact cannot be moved"));
                }
                if entry.summary.ownership_generation != *expected_generation {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        "artifact was already moved",
                    ));
                }
                let slot = self.artifacts.get_mut(&artifact).unwrap();
                if *thread != slot.summary.owner {
                    slot.summary.owner = target.owner;
                    slot.space = target.space;
                    slot.summary.ownership_generation += 1;
                    slot.summary.is_sandboxed |= target.target_sandboxed;
                    slot.summary.updated_at_ms = now;
                    slot.idempotency_key = None;
                }
                let updated = slot.summary.clone();
                self.seq += 1;
                let ev = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq: self.seq,
                    ownership_generation: updated.ownership_generation,
                    change: WorkerArtifactChange::MetadataUpdated {
                        summary: updated.clone(),
                    },
                };
                Ok((
                    WorkerArtifactManaged {
                        summary: updated,
                        restored_state: None,
                        worker_generation: self.generation,
                        seq: self.seq,
                    },
                    Some(ev),
                ))
            }
            ManageArtifactAction::Archive => {
                let slot = self.artifacts.get_mut(&artifact).unwrap();
                slot.summary.archived_at_ms = Some(slot.summary.archived_at_ms.unwrap_or(now));
                slot.summary.updated_at_ms = now;
                let updated = slot.summary.clone();
                self.seq += 1;
                let ev = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq: self.seq,
                    ownership_generation: updated.ownership_generation,
                    change: WorkerArtifactChange::MetadataUpdated {
                        summary: updated.clone(),
                    },
                };
                Ok((
                    WorkerArtifactManaged {
                        summary: updated,
                        restored_state: None,
                        worker_generation: self.generation,
                        seq: self.seq,
                    },
                    Some(ev),
                ))
            }
            ManageArtifactAction::RestoreArchived => {
                let slot = self.artifacts.get_mut(&artifact).unwrap();
                slot.summary.archived_at_ms = None;
                slot.summary.updated_at_ms = now;
                let updated = slot.summary.clone();
                self.seq += 1;
                let ev = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq: self.seq,
                    ownership_generation: updated.ownership_generation,
                    change: WorkerArtifactChange::MetadataUpdated {
                        summary: updated.clone(),
                    },
                };
                Ok((
                    WorkerArtifactManaged {
                        summary: updated,
                        restored_state: None,
                        worker_generation: self.generation,
                        seq: self.seq,
                    },
                    Some(ev),
                ))
            }
            ManageArtifactAction::Rename { name, icon } => {
                let clean = normalize_name(name).map_err(RpcError::from)?;
                let next_icon = match icon {
                    Some(raw) => normalize_icon(raw.as_deref()).map_err(RpcError::from)?,
                    None => entry.summary.icon.clone(),
                };
                let slot = self.artifacts.get_mut(&artifact).unwrap();
                slot.summary.name = clean;
                slot.summary.icon = next_icon;
                slot.summary.is_sandboxed |= taint;
                slot.summary.updated_at_ms = now;
                let updated = slot.summary.clone();
                self.seq += 1;
                let ev = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq: self.seq,
                    ownership_generation: updated.ownership_generation,
                    change: WorkerArtifactChange::MetadataUpdated {
                        summary: updated.clone(),
                    },
                };
                Ok((
                    WorkerArtifactManaged {
                        summary: updated,
                        restored_state: None,
                        worker_generation: self.generation,
                        seq: self.seq,
                    },
                    Some(ev),
                ))
            }
            ManageArtifactAction::RestoreVersion {
                version,
                expected_version,
            }
            | ManageArtifactAction::RestoreCheckpoint {
                version,
                expected_version,
                ..
            } => {
                if entry.summary.archived_at_ms.is_some() {
                    return Err(RpcError::from(
                        "archived artifact must be restored before changing version",
                    ));
                }
                if let Some(exp) = expected_version
                    && *exp != entry.summary.latest_version
                {
                    return Err(RpcError::from("version conflict"));
                }
                let target_ver = entry.versions.get(version).cloned().ok_or_else(|| {
                    RpcError::from(format!("artifact version {version} not found"))
                })?;
                let with_state = matches!(action, ManageArtifactAction::RestoreCheckpoint { .. });
                let expected_rev = match action {
                    ManageArtifactAction::RestoreCheckpoint {
                        expected_state_rev, ..
                    } => *expected_state_rev,
                    _ => None,
                };
                if let Some(exp_rev) = expected_rev
                    && exp_rev != entry.summary.state_rev
                {
                    return Err(RpcError::from("state revision conflict"));
                }
                if !with_state
                    && target_ver.state_schema_version != entry.summary.state_schema_version
                {
                    return Err(RpcError::from(
                        "cannot restore code only: data structure changed",
                    ));
                }
                let mut versions = entry.versions.clone();
                let mut state = entry.state.clone();
                let mut state_rev = entry.summary.state_rev;
                let mut state_schema_version = entry.summary.state_schema_version;
                let mut restored_state = None;
                let mut new_cp = None;
                let mut base_version = entry.summary.latest_version;
                if with_state {
                    let hash = target_ver
                        .state_checkpoint_hash
                        .clone()
                        .ok_or_else(|| RpcError::from("version has no state checkpoint"))?;
                    let raw = self
                        .blobs
                        .get(&hash)
                        .ok_or_else(|| RpcError::from("state checkpoint blob is missing"))?;
                    let parsed: Value =
                        serde_json::from_slice(raw).map_err(|e| RpcError::from(e.to_string()))?;
                    let live_bytes = validate_state_json(&entry.state).map_err(RpcError::from)?;
                    let live_hash = self.put_blob(&live_bytes);
                    let latest = versions.get_mut(&base_version).unwrap();
                    if latest.state_checkpoint_hash.as_deref() != Some(live_hash.as_str()) {
                        if latest.state_checkpoint_hash.is_none()
                            && latest.state_schema_version == entry.summary.state_schema_version
                        {
                            latest.state_checkpoint_hash = Some(live_hash);
                        } else {
                            let latest_files = latest.files.clone();
                            base_version += 1;
                            versions.insert(
                                base_version,
                                ArtifactVersion {
                                    version: base_version,
                                    files: latest_files,
                                    state_schema_version: entry.summary.state_schema_version,
                                    state_checkpoint_hash: Some(live_hash),
                                    note: Some("Before restore".to_owned()),
                                    created_at_ms: now,
                                },
                            );
                        }
                    }
                    state = parsed.clone();
                    state_rev += 1;
                    state_schema_version = target_ver.state_schema_version;
                    new_cp = Some(hash);
                    restored_state = Some(parsed);
                }
                let next_ver = base_version + 1;
                versions.insert(
                    next_ver,
                    ArtifactVersion {
                        version: next_ver,
                        files: target_ver.files,
                        state_schema_version,
                        state_checkpoint_hash: new_cp,
                        note: Some(format!(
                            "Restored {} from v{version}",
                            if with_state { "checkpoint" } else { "content" }
                        )),
                        created_at_ms: now,
                    },
                );
                prune_versions(&mut versions);
                let slot = self.artifacts.get_mut(&artifact).unwrap();
                slot.versions = versions;
                slot.state = state;
                slot.summary.latest_version = next_ver;
                slot.summary.state_rev = state_rev;
                slot.summary.state_schema_version = state_schema_version;
                slot.summary.is_sandboxed |= taint;
                slot.summary.updated_at_ms = now;
                let updated = slot.summary.clone();
                self.seq += 1;
                let ev = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq: self.seq,
                    ownership_generation: updated.ownership_generation,
                    change: WorkerArtifactChange::VersionUpdated {
                        summary: updated.clone(),
                        state: restored_state.clone(),
                    },
                };
                Ok((
                    WorkerArtifactManaged {
                        summary: updated,
                        restored_state,
                        worker_generation: self.generation,
                        seq: self.seq,
                    },
                    Some(ev),
                ))
            }
        }
    }

    fn delete(&mut self, artifact: ArtifactId) -> Option<WorkerArtifactEvent> {
        let removed = self.artifacts.remove(&artifact)?;
        self.seq += 1;
        Some(WorkerArtifactEvent {
            artifact,
            worker_generation: self.generation,
            seq: self.seq,
            ownership_generation: removed.summary.ownership_generation,
            change: WorkerArtifactChange::Deleted,
        })
    }

    fn store_files(
        &mut self,
        kind: ArtifactKind,
        raw_files: &BTreeMap<String, Bytes>,
    ) -> Result<ArtifactManifest, RpcError> {
        if raw_files.is_empty() {
            return Err(RpcError::from("artifact must contain at least one file"));
        }
        if raw_files.len() > MAX_FILES_PER_VERSION {
            return Err(RpcError::from("too many files"));
        }
        let mut total = 0usize;
        let mut normalized = BTreeMap::new();
        for (path, bytes) in raw_files {
            let clean = validate_rel_path(path).map_err(RpcError::from)?;
            total = total
                .checked_add(bytes.0.len())
                .ok_or_else(|| RpcError::from("bundle overflow"))?;
            if total > MAX_BUNDLE_BYTES {
                return Err(RpcError::from("artifact bundle exceeds maximum size"));
            }
            normalized.insert(clean, bytes.0.as_slice());
        }
        if kind == ArtifactKind::Widget && !normalized.contains_key(INDEX_HTML) {
            return Err(RpcError::from("widget artifact must include index.html"));
        }
        let mut manifest = ArtifactManifest::new();
        for (path, bytes) in normalized {
            let hash = self.put_blob(bytes);
            manifest.insert(
                path.clone(),
                ArtifactFileMeta {
                    hash,
                    mime: guess_mime(&path).to_owned(),
                    bytes: bytes.len() as u64,
                },
            );
        }
        Ok(manifest)
    }
}

fn prune_versions(versions: &mut BTreeMap<u64, ArtifactVersion>) {
    let mut keep: BTreeSet<u64> = versions
        .keys()
        .rev()
        .take(RETAINED_VERSIONS)
        .copied()
        .collect();
    keep.extend(
        versions
            .iter()
            .rev()
            .filter(|(_, v)| v.state_checkpoint_hash.is_some())
            .take(RETAINED_CHECKPOINTS)
            .map(|(k, _)| *k),
    );
    versions.retain(|k, _| keep.contains(k));
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub struct ArtifactWorkerHandle {
    pub id: DeviceId,
    pub link: u64,
    store: Arc<Mutex<StoreInner>>,
    pub other_orders: mpsc::Receiver<GatewayEnvelope>,
    task: JoinHandle<()>,
}

impl Drop for ArtifactWorkerHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl ArtifactWorkerHandle {
    pub fn spawn(gateway: Gateway, worker: Worker) -> Self {
        let store = Arc::new(Mutex::new(StoreInner::new(worker.id)));
        Self::spawn_with_store(gateway, worker, store)
    }

    fn hello_report(gateway: &Gateway, id: DeviceId, info: WorkerInfo) -> Report {
        let index = gateway.index();
        let threads = index
            .threads
            .iter()
            .filter(|(_, listed)| listed.worker == id)
            .map(|(tid, listed)| (*tid, (listed.target, listed.summary.clone())))
            .collect();
        Report::Hello {
            info,
            threads,
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: Default::default(),
        }
    }

    pub fn spawn_and_report(gateway: Gateway, worker: Worker) -> Self {
        let handle = Self::spawn(gateway.clone(), worker);
        let report = Self::hello_report(&gateway, handle.id, handle.info());
        let _ = gateway.report(handle.id, handle.link, vec![report]);
        handle
    }

    pub fn spawn_for_device(gateway: Gateway, id: DeviceId) -> Self {
        let (link, orders) = gateway.link(id);
        let worker = Worker { id, link, orders };
        Self::spawn_and_report(gateway, worker)
    }

    pub fn disconnect(&mut self, gateway: &Gateway) {
        self.task.abort();
        gateway.unlink(self.id, self.link);
    }

    pub fn reconnect_and_report(&mut self, gateway: &Gateway) {
        self.reconnect(gateway);
        let report = Self::hello_report(gateway, self.id, self.info());
        let _ = gateway.report(self.id, self.link, vec![report]);
    }

    fn spawn_loop(
        gateway: Gateway,
        mut worker: Worker,
        store: Arc<Mutex<StoreInner>>,
    ) -> (mpsc::Receiver<GatewayEnvelope>, JoinHandle<()>) {
        let id = worker.id;
        let link = worker.link;
        let (tx, other_orders) = mpsc::channel(64);
        let task = tokio::spawn(async move {
            while let Some(order) = worker.orders.recv().await {
                match order.what {
                    GatewayRequest::Worker(gateway_rpc::Worker { command }) => {
                        let handled = handle_command(&store, command);
                        match handled {
                            Handled::Replied(result, event) => {
                                let _ = gateway.report(
                                    id,
                                    link,
                                    vec![Report::Answer {
                                        order: order.id,
                                        result,
                                    }],
                                );
                                if let Some(ev) = event {
                                    let _ = gateway.report(
                                        id,
                                        link,
                                        vec![Report::ArtifactEvent {
                                            event: Box::new(ev),
                                        }],
                                    );
                                }
                            }
                            Handled::NotArtifact(cmd) => {
                                let _ = tx
                                    .send(GatewayEnvelope {
                                        id: order.id,
                                        device: order.device,
                                        what: GatewayRequest::Worker(gateway_rpc::Worker {
                                            command: cmd,
                                        }),
                                        traceparent: order.traceparent,
                                    })
                                    .await;
                            }
                        }
                    }
                    other => {
                        let _ = tx
                            .send(GatewayEnvelope {
                                id: order.id,
                                device: order.device,
                                what: other,
                                traceparent: order.traceparent,
                            })
                            .await;
                    }
                }
            }
        });
        (other_orders, task)
    }

    fn spawn_with_store(gateway: Gateway, worker: Worker, store: Arc<Mutex<StoreInner>>) -> Self {
        let id = worker.id;
        let link = worker.link;
        let (other_orders, task) = Self::spawn_loop(gateway, worker, Arc::clone(&store));
        Self {
            id,
            link,
            store,
            other_orders,
            task,
        }
    }

    pub fn info(&self) -> WorkerInfo {
        let inner = self.store.lock().unwrap();
        let summaries = inner
            .artifacts
            .iter()
            .map(|(id, entry)| (*id, entry.summary.clone()))
            .collect();
        WorkerInfo {
            online: true,
            artifacts: ArtifactsThere {
                is_supported: true,
                generation: inner.generation,
                ids: inner.ids(),
                summaries,
            },
            ..WorkerInfo::default()
        }
    }

    pub fn has_artifact(&self, artifact: ArtifactId) -> bool {
        self.store.lock().unwrap().artifacts.contains_key(&artifact)
    }

    pub fn bump_seq_for_gap(&self, delta: u64) {
        self.store.lock().unwrap().seq += delta;
    }

    pub fn emit_state_event_directly(
        &self,
        gateway: &Gateway,
        artifact: ArtifactId,
        new_state: Value,
        ownership_generation: u64,
        seq_override: Option<u64>,
    ) {
        let mut inner = self.store.lock().unwrap();
        let seq = match seq_override {
            Some(s) => {
                inner.seq = s;
                s
            }
            None => {
                inner.seq += 1;
                inner.seq
            }
        };
        let entry = inner.artifacts.get_mut(&artifact).unwrap();
        entry.state = new_state.clone();
        entry.summary.state_rev += 1;
        let summary = entry.summary.clone();
        let generation = inner.generation;
        drop(inner);
        let _ = gateway.report(
            self.id,
            self.link,
            vec![Report::ArtifactEvent {
                event: Box::new(WorkerArtifactEvent {
                    artifact,
                    worker_generation: generation,
                    seq,
                    ownership_generation,
                    change: WorkerArtifactChange::StateUpdated {
                        summary,
                        state: new_state,
                    },
                }),
            }],
        );
    }

    pub fn reconnect(&mut self, gateway: &Gateway) {
        self.task.abort();
        let (link, orders) = gateway.link(self.id);
        let worker = Worker {
            id: self.id,
            link,
            orders,
        };
        let (other_orders, task) =
            Self::spawn_loop(gateway.clone(), worker, Arc::clone(&self.store));
        self.link = link;
        self.other_orders = other_orders;
        self.task = task;
    }
}

enum Handled {
    Replied(Result<Value, RpcError>, Option<WorkerArtifactEvent>),
    NotArtifact(WorkerCommand),
}

fn handle_command(store: &Arc<Mutex<StoreInner>>, command: WorkerCommand) -> Handled {
    let mut inner = store.lock().unwrap();
    match command {
        WorkerCommand::CreateArtifact(cmd) => {
            match inner.create(cmd.location, cmd.is_sandboxed, &cmd.request) {
                Ok((reply, ev)) => Handled::Replied(Ok(json!(reply)), ev),
                Err(err) => Handled::Replied(Err(err), None),
            }
        }
        WorkerCommand::EditArtifact(cmd) => match inner.edit(cmd.caller_sandboxed, &cmd.request) {
            Ok((reply, ev)) => Handled::Replied(Ok(json!(reply)), ev),
            Err(err) => Handled::Replied(Err(err), None),
        },
        WorkerCommand::ReadArtifact(cmd) => match inner.read(
            cmd.artifact,
            cmd.version,
            cmd.known_state_rev,
            cmd.include_state,
            cmd.include_checkpoint,
            &cmd.blobs,
        ) {
            Ok(data) => Handled::Replied(Ok(json!(data)), None),
            Err(err) => Handled::Replied(Err(err), None),
        },
        WorkerCommand::ListArtifactVersions(cmd) => match inner.list_versions(cmd.artifact) {
            Ok(list) => Handled::Replied(Ok(json!(list)), None),
            Err(err) => Handled::Replied(Err(err), None),
        },
        WorkerCommand::MutateArtifactState(cmd) => match inner.mutate_state(
            cmd.artifact,
            &cmd.mutation,
            cmd.caller_thread,
            cmd.caller_sandboxed,
        ) {
            Ok((reply, ev)) => Handled::Replied(Ok(json!(reply)), ev),
            Err(err) => Handled::Replied(Err(err), None),
        },
        WorkerCommand::ManageArtifact(cmd) => match inner.manage(
            cmd.artifact,
            &cmd.action,
            cmd.actor_thread,
            cmd.actor_sandboxed,
            cmd.move_target,
        ) {
            Ok((reply, ev)) => Handled::Replied(Ok(json!(reply)), ev),
            Err(err) => Handled::Replied(Err(err), None),
        },
        WorkerCommand::DeleteArtifact(cmd) => {
            let ev = inner.delete(cmd.artifact);
            Handled::Replied(Ok(Value::Null), ev)
        }
        other => Handled::NotArtifact(other),
    }
}
