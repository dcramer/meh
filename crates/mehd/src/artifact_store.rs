pub(crate) mod blobs;
pub(crate) mod editable;
#[cfg(test)]
mod tests;

use blobs::{BlobStore, sha256_hex};
use meh_daemon_common::{
    blocking_mutex::BlockingMutex,
    home::Home,
    migrate::{Step, migrate},
};
use meh_link::{
    api::artifacts::{
        ArtifactBlobSelection, ArtifactLocation, CreateArtifactReply, CreateArtifactRequest,
        EditArtifactReply, EditArtifactRequest, ListArtifactVersionsReply, ManageArtifactAction,
        MoveArtifactTarget, WorkerArtifactChange, WorkerArtifactCreated, WorkerArtifactData,
        WorkerArtifactEdited, WorkerArtifactEvent, WorkerArtifactManaged,
        WorkerArtifactStateMutated,
    },
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{
        ArtifactFileMeta, ArtifactKind, ArtifactManifest, ArtifactSummary, ArtifactVersion,
        INDEX_HTML, LegacyArtifactScope, MAX_BUNDLE_BYTES, MAX_FILES_PER_VERSION,
        MAX_RECEIPTS_PER_ARTIFACT, RETAINED_CHECKPOINTS, RETAINED_VERSIONS, StateMutation,
        StateMutationOutcome, apply_file_edits, apply_state_ops, guess_mime, normalize_icon,
        normalize_name, validate_rel_path, validate_state_json,
    },
    id::{ArtifactId, DeviceId, SpaceId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

const NOT_FOUND: &str = "artifact not found";

const SCHEMA_V1: &str = "
CREATE TABLE artifact_store_meta (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE artifacts (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    owner_thread_id TEXT NOT NULL,
    space_id TEXT,
    ownership_generation INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL,
    icon TEXT,
    latest_version INTEGER NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_rev INTEGER NOT NULL,
    created_by TEXT,
    idempotency_key TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    archived_at_ms INTEGER,
    sandbox_tainted INTEGER NOT NULL DEFAULT 0,
    last_editor_thread TEXT
) STRICT, WITHOUT ROWID;

CREATE INDEX artifacts_by_owner ON artifacts (owner_thread_id);
CREATE UNIQUE INDEX artifacts_idempotency
    ON artifacts (created_by, owner_thread_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

CREATE TABLE artifact_versions (
    artifact_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    files_manifest_json TEXT NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_checkpoint_hash TEXT,
    note TEXT,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, version)
) STRICT, WITHOUT ROWID;

CREATE TABLE artifact_state (
    artifact_id TEXT PRIMARY KEY,
    state_rev INTEGER NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_json TEXT NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE artifact_receipts (
    artifact_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    outcome_json TEXT NOT NULL,
    PRIMARY KEY (artifact_id, operation_id)
) STRICT, WITHOUT ROWID;
";

const FOLDER_VERSION: &str = "
ALTER TABLE artifacts ADD COLUMN folder_version INTEGER NOT NULL DEFAULT 0;
UPDATE artifacts SET folder_version = latest_version;
";

const UNSAVED_FOLDER: &str =
    "its folder has changes that only an agent's edit with from_folder saves";

const STEPS: [Step; 2] = [Step::Sql(SCHEMA_V1), Step::Sql(FOLDER_VERSION)];

#[derive(Debug, Serialize, Deserialize)]
struct AppliedReceipt {
    state_rev: u64,
    state_schema_version: u32,
}

struct Inner {
    db: Connection,
    last_seq: u64,
}

#[derive(Clone)]
pub struct WorkerArtifactStore {
    inner: Arc<BlockingMutex<Inner>>,
    folders: Arc<BlockingMutex<()>>,
    blobs: BlobStore,
    home: Home,
    own_device: DeviceId,
    generation: u64,
}

fn bad(msg: impl Into<String>) -> RpcError {
    RpcError::from(msg.into())
}

fn gone(msg: impl Into<String>) -> RpcError {
    RpcError::new(RpcErrorKind::Gone, msg)
}

fn sql_err(err: rusqlite::Error) -> RpcError {
    RpcError::from(format!("artifact store error: {err}"))
}

fn json_string<T: Serialize>(value: &T) -> Result<String, RpcError> {
    serde_json::to_string(value).map_err(|e| bad(e.to_string()))
}

fn parse_json<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, RpcError> {
    serde_json::from_str(raw).map_err(|e| bad(format!("corrupt artifact data: {e}")))
}

impl WorkerArtifactStore {
    pub fn open(home: Home, own_device: DeviceId) -> Result<Self, String> {
        let db_path = home.worker_artifacts_db();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("couldn't create artifact db dir: {e}"))?;
        }
        let mut db =
            Connection::open(&db_path).map_err(|e| format!("couldn't open artifact db: {e}"))?;
        db.busy_timeout(Duration::from_secs(5))
            .map_err(|e| format!("couldn't set artifact db busy timeout: {e}"))?;
        db.set_prepared_statement_cache_capacity(128);
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("couldn't set WAL on artifact db: {e}"))?;
        db.pragma_update(None, "synchronous", "FULL")
            .map_err(|e| format!("couldn't set synchronous on artifact db: {e}"))?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|e| format!("couldn't set foreign_keys on artifact db: {e}"))?;
        migrate(&mut db, Some(&db_path), &STEPS)
            .map_err(|e| format!("couldn't migrate artifact db: {e}"))?;

        let generation = {
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| format!("couldn't start meta tx: {e}"))?;
            let prev: Option<i64> = tx
                .query_row(
                    "SELECT value FROM artifact_store_meta WHERE key = 'worker_generation'",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| format!("couldn't read worker_generation: {e}"))?;
            let next = prev.map_or(1u64, |v| v.cast_unsigned().saturating_add(1).max(1));
            tx.execute(
                "INSERT INTO artifact_store_meta (key, value) VALUES ('worker_generation', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [next.cast_signed()],
            )
            .map_err(|e| format!("couldn't update worker_generation: {e}"))?;
            tx.commit()
                .map_err(|e| format!("couldn't commit worker_generation: {e}"))?;
            next
        };

        let blobs = BlobStore::new(home.worker_artifacts_blobs());
        let store = Self {
            inner: Arc::new(BlockingMutex::new(Inner { db, last_seq: 0 })),
            folders: Arc::new(BlockingMutex::new(())),
            blobs,
            home,
            own_device,
            generation,
        };
        store.finish_folders();
        Ok(store)
    }

    fn finish_folders(&self) {
        let unfinished: Vec<ArtifactId> = {
            let guard = self.inner.lock();
            let query = "SELECT id FROM artifacts WHERE folder_version != latest_version";
            let Ok(mut stmt) = guard.db.prepare(query) else {
                return;
            };
            let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
                return;
            };
            rows.filter_map(|id| id.ok()?.parse().ok()).collect()
        };
        for artifact in unfinished {
            if let Err(err) = self.save_folder(artifact, None, crate::now_ms()) {
                tracing::warn!(%artifact, %err, "couldn't finish an artifact's folder");
            }
        }
    }

    pub fn finish_folder(
        &self,
        artifact: ArtifactId,
        now_ms: u64,
    ) -> Result<Option<WorkerArtifactEvent>, RpcError> {
        let latest = {
            let guard = self.inner.lock();
            let (summary, _) = load_summary_row(&guard.db, self.own_device, artifact)?;
            (summary.latest_version, folder_version(&guard.db, artifact)?)
        };
        match latest {
            (latest, in_folder) if latest == in_folder => Ok(None),
            _ => self.save_folder(artifact, None, now_ms),
        }
    }

    fn note_folder_version(&self, artifact: ArtifactId, version: u64) -> Result<(), RpcError> {
        let guard = self.inner.lock();
        let noted = guard.db.execute(
            "UPDATE artifacts SET folder_version = ?2 WHERE id = ?1",
            params![artifact.to_string(), version.cast_signed()],
        );
        noted.map(drop).map_err(sql_err)
    }

    fn write_folder(
        &self,
        folder: editable::EditableTarget,
        manifest: &ArtifactManifest,
        version: u64,
    ) -> Result<(), RpcError> {
        let artifact = folder.artifact;
        editable::materialize_bundle(&self.home, folder, manifest, &self.blobs)
            .map_err(|why| bad(format!("its folder can't be written: {why}")))
            .and_then(|()| self.note_folder_version(artifact, version))
            .inspect_err(|err| {
                tracing::warn!(%artifact, %err, "couldn't write an artifact's folder");
            })
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_broken(&self) -> bool {
        self.inner.is_poisoned()
    }

    pub fn artifact_ids(&self) -> BTreeSet<ArtifactId> {
        let guard = self.inner.lock();
        let mut stmt = match guard.db.prepare("SELECT id FROM artifacts") {
            Ok(stmt) => stmt,
            Err(_) => return BTreeSet::new(),
        };
        let rows = match stmt.query_map([], |row| row.get::<_, String>(0)) {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(%err, "failed to query worker artifact ids");
                return BTreeSet::new();
            }
        };
        rows.filter_map(|r| r.ok().and_then(|s| s.parse().ok()))
            .collect()
    }

    pub fn artifact_summaries(&self) -> BTreeMap<ArtifactId, ArtifactSummary> {
        let guard = self.inner.lock();
        let ids: Vec<ArtifactId> = match guard.db.prepare("SELECT id FROM artifacts") {
            Ok(mut stmt) => match stmt.query_map([], |row| row.get::<_, String>(0)) {
                Ok(rows) => rows
                    .filter_map(|r| r.ok().and_then(|s| s.parse().ok()))
                    .collect(),
                Err(err) => {
                    tracing::warn!(%err, "failed to list worker artifact summaries");
                    return BTreeMap::new();
                }
            },
            Err(err) => {
                tracing::warn!(%err, "failed to prepare worker artifact summaries query");
                return BTreeMap::new();
            }
        };
        let mut out = BTreeMap::new();
        for id in ids {
            if let Ok((summary, _)) = load_summary_row(&guard.db, self.own_device, id) {
                out.insert(id, summary);
            }
        }
        out
    }

    pub fn editable_dir_for(&self, artifact: ArtifactId) -> Option<PathBuf> {
        let guard = self.inner.lock();
        let row: Option<(String, Option<String>)> = guard
            .db
            .query_row(
                "SELECT owner_thread_id, space_id FROM artifacts WHERE id = ?1",
                [artifact.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()?;
        let (owner_str, space_str) = row?;
        let owner: ThreadId = owner_str.parse().ok()?;
        let space: Option<SpaceId> = space_str.and_then(|s| s.parse().ok());
        Some(editable::editable_dir(&self.home, owner, space, artifact))
    }

    pub fn create(
        &self,
        location: ArtifactLocation,
        is_sandboxed: bool,
        req: &CreateArtifactRequest,
        now_ms: u64,
    ) -> Result<(WorkerArtifactCreated, Option<WorkerArtifactEvent>), RpcError> {
        if matches!(
            req.legacy_scope,
            Some(LegacyArtifactScope::Project(_) | LegacyArtifactScope::Global)
        ) {
            return Err(bad(
                "project and global artifact scopes have been removed; artifacts are owned by threads",
            ));
        }
        let name = normalize_name(&req.name).map_err(bad)?;
        let icon = normalize_icon(req.icon.as_deref()).map_err(bad)?;
        let _folders = self.folders.lock();
        let _gc = self.blobs.hold_gc();
        let manifest = validate_and_store_files(&self.blobs, req.kind, &req.files)?;
        let initial_state = req
            .initial_state
            .clone()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let state_bytes = validate_state_json(&initial_state).map_err(bad)?;
        let state_json = String::from_utf8(state_bytes).map_err(|e| bad(e.to_string()))?;
        let checkpoint_hash = self
            .blobs
            .put(state_json.as_bytes())
            .map_err(|e| bad(format!("couldn't store initial state checkpoint: {e}")))?;

        let mut guard = self.inner.lock();
        let inner = &mut *guard;
        let tx = inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;

        if let Some(idem) = req.idempotency_key.as_deref().filter(|s| !s.is_empty()) {
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM artifacts
                     WHERE created_by = ?1 AND owner_thread_id = ?2 AND idempotency_key = ?3",
                    params![req.thread.to_string(), location.owner.to_string(), idem],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql_err)?;
            if let Some(existing_id) = existing {
                let artifact_id: ArtifactId = existing_id.parse().map_err(|_| bad("bad id"))?;
                let (summary, _space) = load_summary_row(&tx, self.own_device, artifact_id)?;
                let version = load_version_row(&tx, artifact_id, summary.latest_version)?;
                let seq = inner.last_seq;
                drop(tx);
                return Ok((
                    WorkerArtifactCreated {
                        reply: CreateArtifactReply {
                            summary,
                            files: version.files,
                            created: false,
                        },
                        worker_generation: self.generation,
                        seq,
                    },
                    None,
                ));
            }
        }

        let artifact_id = ArtifactId::made_at(now_ms);
        let kind_str = match req.kind {
            ArtifactKind::Widget => "widget",
        };
        let space_str = location.space.map(|s| s.to_string());
        tx.execute(
            "INSERT INTO artifacts (
                 id, kind, owner_thread_id, space_id, ownership_generation, name, icon,
                 latest_version, state_schema_version, state_rev, created_by, idempotency_key,
                 created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
             ) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, 1, 1, 0, ?7, ?8, ?9, ?9, NULL, ?10, ?7)",
            params![
                artifact_id.to_string(),
                kind_str,
                location.owner.to_string(),
                space_str,
                name,
                icon,
                req.thread.to_string(),
                req.idempotency_key.as_deref().filter(|s| !s.is_empty()),
                now_ms.cast_signed(),
                i64::from(is_sandboxed),
            ],
        )
        .map_err(sql_err)?;

        tx.execute(
            "INSERT INTO artifact_versions (
                 artifact_id, version, files_manifest_json, state_schema_version,
                 state_checkpoint_hash, note, created_at_ms
             ) VALUES (?1, 1, ?2, 1, ?3, NULL, ?4)",
            params![
                artifact_id.to_string(),
                json_string(&manifest)?,
                checkpoint_hash,
                now_ms.cast_signed(),
            ],
        )
        .map_err(sql_err)?;

        tx.execute(
            "INSERT INTO artifact_state (
                 artifact_id, state_rev, state_schema_version, state_json
             ) VALUES (?1, 0, 1, ?2)",
            params![artifact_id.to_string(), state_json],
        )
        .map_err(sql_err)?;

        tx.commit().map_err(sql_err)?;
        inner.last_seq = inner.last_seq.saturating_add(1);
        let seq = inner.last_seq;
        drop(guard);

        let target = editable::EditableTarget {
            owner: location.owner,
            space: location.space,
            artifact: artifact_id,
        };
        let _ = self.write_folder(target, &manifest, 1);

        let summary = ArtifactSummary {
            id: artifact_id,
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
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            archived_at_ms: None,
        };
        let event = WorkerArtifactEvent {
            artifact: artifact_id,
            worker_generation: self.generation,
            seq,
            ownership_generation: summary.ownership_generation,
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
                seq,
            },
            Some(event),
        ))
    }

    pub fn edit(
        &self,
        caller_sandboxed: bool,
        req: &EditArtifactRequest,
        now_ms: u64,
    ) -> Result<(WorkerArtifactEdited, Option<WorkerArtifactEvent>), RpcError> {
        let _folders = self.folders.lock();
        self.edit_alone(caller_sandboxed, req, now_ms)
    }

    fn edit_alone(
        &self,
        caller_sandboxed: bool,
        req: &EditArtifactRequest,
        now_ms: u64,
    ) -> Result<(WorkerArtifactEdited, Option<WorkerArtifactEvent>), RpcError> {
        let _gc = self.blobs.hold_gc();
        let mut guard = self.inner.lock();
        let inner = &mut *guard;
        let tx = inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;

        let (summary, space) = load_summary_row(&tx, self.own_device, req.artifact)?;
        if caller_sandboxed && !summary.is_sandboxed {
            return Err(bad("sandboxed thread cannot edit an untainted artifact"));
        }
        if summary.archived_at_ms.is_some() {
            return Err(bad("archived artifact must be restored before editing"));
        }
        if summary.latest_version != req.expected_version {
            return Err(bad(format!(
                "version conflict: expected v{}, current is v{}",
                req.expected_version, summary.latest_version
            )));
        }

        let prev = load_version_row(&tx, req.artifact, summary.latest_version)?;
        let prev_files = prev.files.clone();
        let editable_target = editable::EditableTarget {
            owner: summary.owner,
            space,
            artifact: req.artifact,
        };

        let mut next_manifest = if req.from_folder {
            if caller_sandboxed {
                return Err(bad("sandboxed threads cannot commit from host folders"));
            }
            let raw_folder =
                editable::read_editable_bundle(&self.home, editable_target).map_err(bad)?;
            let mut by_bytes = BTreeMap::new();
            for (path, bytes) in raw_folder {
                by_bytes.insert(path, Bytes(bytes));
            }
            validate_and_store_files(&self.blobs, summary.kind, &by_bytes)?
        } else if req.replace_files {
            ArtifactManifest::new()
        } else {
            prev.files
        };

        for del in &req.delete_files {
            let clean = validate_rel_path(del).map_err(bad)?;
            next_manifest.remove(&clean);
        }

        for (path, bytes) in &req.put_files {
            let clean = validate_rel_path(path).map_err(bad)?;
            let hash = self
                .blobs
                .put(&bytes.0)
                .map_err(|e| bad(format!("couldn't store artifact file {clean}: {e}")))?;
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
            let clean = validate_rel_path(target).map_err(bad)?;
            let existing_meta = next_manifest
                .get(&clean)
                .ok_or_else(|| bad(format!("file {clean} does not exist in artifact")))?;
            let raw = self
                .blobs
                .get(&existing_meta.hash)
                .map_err(|e| bad(format!("couldn't read blob for {clean}: {e}")))?
                .ok_or_else(|| bad(format!("blob missing for {clean}")))?;
            let text_content = String::from_utf8(raw)
                .map_err(|_| bad(format!("file {clean} is not valid UTF-8 text")))?;
            let edited = apply_file_edits(&text_content, &req.edits).map_err(bad)?;
            let hash = self
                .blobs
                .put(edited.as_bytes())
                .map_err(|e| bad(format!("couldn't store edited file {clean}: {e}")))?;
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
            return Err(bad("artifact must contain at least one file"));
        }
        if next_manifest.len() > MAX_FILES_PER_VERSION {
            return Err(bad(format!(
                "artifact exceeds maximum of {MAX_FILES_PER_VERSION} files"
            )));
        }
        let total_bytes: u64 = next_manifest.values().map(|f| f.bytes).sum();
        if total_bytes as usize > MAX_BUNDLE_BYTES {
            return Err(bad(format!(
                "artifact bundle exceeds maximum size of {MAX_BUNDLE_BYTES} bytes"
            )));
        }
        if summary.kind == ArtifactKind::Widget && !next_manifest.contains_key(INDEX_HTML) {
            return Err(bad("widget artifact must include index.html"));
        }

        let (mut state_rev, mut state_schema_version, mut state) =
            load_state_row(&tx, req.artifact)?;
        let mut state_changed = false;
        if let Some(next_schema) = req.next_state_schema_version {
            if next_schema < state_schema_version {
                return Err(bad("state_schema_version cannot decrease"));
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
                return Err(bad(format!(
                    "state revision conflict: expected rev {expected_rev}, current is rev {state_rev}"
                )));
            }
        } else if state_changed {
            return Err(bad(format!(
                "state-changing edit requires expected_state_rev (current is rev {state_rev})"
            )));
        }
        if !req.state_ops.is_empty() {
            apply_state_ops(&mut state, &req.state_ops).map_err(bad)?;
        }

        if req.from_folder && next_manifest == prev_files && !state_changed && !req.save_checkpoint
        {
            let seq = inner.last_seq;
            drop(tx);
            return Ok((
                WorkerArtifactEdited {
                    reply: EditArtifactReply {
                        summary,
                        files: prev_files,
                    },
                    state: None,
                    worker_generation: self.generation,
                    seq,
                },
                None,
            ));
        }

        let base_version = if state_changed {
            let backup_note = if req
                .next_state_schema_version
                .is_some_and(|next| next != summary.state_schema_version)
            {
                "Before schema migration"
            } else {
                "Before state edit"
            };
            ensure_live_state_checkpoint(
                &tx,
                &self.blobs,
                req.artifact,
                &summary,
                &prev_files,
                backup_note,
                now_ms,
            )?
        } else {
            summary.latest_version
        };

        let checkpoint_hash = if req.save_checkpoint || state_changed {
            let bytes = validate_state_json(&state).map_err(bad)?;
            Some(
                self.blobs
                    .put(&bytes)
                    .map_err(|e| bad(format!("couldn't store state checkpoint: {e}")))?,
            )
        } else {
            None
        };

        if state_changed {
            state_rev += 1;
            let state_json = json_string(&state)?;
            tx.execute(
                "UPDATE artifact_state
                 SET state_rev = ?2, state_schema_version = ?3, state_json = ?4
                 WHERE artifact_id = ?1",
                params![
                    req.artifact.to_string(),
                    state_rev.cast_signed(),
                    i64::from(state_schema_version),
                    state_json,
                ],
            )
            .map_err(sql_err)?;
        }

        let next_version = base_version + 1;
        tx.execute(
            "INSERT INTO artifact_versions (
                 artifact_id, version, files_manifest_json, state_schema_version,
                 state_checkpoint_hash, note, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                req.artifact.to_string(),
                next_version.cast_signed(),
                json_string(&next_manifest)?,
                i64::from(state_schema_version),
                checkpoint_hash,
                req.note,
                now_ms.cast_signed(),
            ],
        )
        .map_err(sql_err)?;

        tx.execute(
            "UPDATE artifacts
             SET latest_version = ?2, state_schema_version = ?3, state_rev = ?4, updated_at_ms = ?5,
                 sandbox_tainted = sandbox_tainted | ?6, last_editor_thread = ?7
             WHERE id = ?1",
            params![
                req.artifact.to_string(),
                next_version.cast_signed(),
                i64::from(state_schema_version),
                state_rev.cast_signed(),
                now_ms.cast_signed(),
                i64::from(caller_sandboxed),
                req.thread.to_string(),
            ],
        )
        .map_err(sql_err)?;

        prune_old_versions(&tx, req.artifact)?;
        tx.commit().map_err(sql_err)?;
        inner.last_seq = inner.last_seq.saturating_add(1);
        let seq = inner.last_seq;
        drop(guard);

        let _ = self.write_folder(editable_target, &next_manifest, next_version);

        let updated = ArtifactSummary {
            latest_version: next_version,
            state_schema_version,
            state_rev,
            has_errors: false,
            is_sandboxed: summary.is_sandboxed || caller_sandboxed,
            updated_at_ms: now_ms,
            ..summary
        };
        let state_out = state_changed.then_some(state);
        let event = WorkerArtifactEvent {
            artifact: req.artifact,
            worker_generation: self.generation,
            seq,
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
                seq,
            },
            Some(event),
        ))
    }

    pub fn read(
        &self,
        artifact: ArtifactId,
        version: Option<u64>,
        known_state_rev: Option<u64>,
        include_state: bool,
        include_checkpoint: bool,
        blobs_sel: &ArtifactBlobSelection,
    ) -> Result<WorkerArtifactData, RpcError> {
        let _gc = self.blobs.hold_gc();
        let guard = self.inner.lock();
        let (summary, _space) = load_summary_row(&guard.db, self.own_device, artifact)?;
        let target_version = version.unwrap_or(summary.latest_version);
        let version_info = load_version_row(&guard.db, artifact, target_version)?;
        let is_historical = version.is_some() && target_version != summary.latest_version;
        let state = if include_state {
            let (state_rev, _, state_val) = load_state_row(&guard.db, artifact)?;
            (known_state_rev != Some(state_rev)).then_some(state_val)
        } else {
            None
        };
        let seq = guard.last_seq;
        drop(guard);

        let checkpoint_state = if include_checkpoint && is_historical {
            match version_info.state_checkpoint_hash.as_deref() {
                Some(hash) => match self
                    .blobs
                    .get(hash)
                    .map_err(|e| bad(format!("couldn't read checkpoint blob: {e}")))?
                {
                    Some(raw) => serde_json::from_slice::<Value>(&raw).ok(),
                    None => None,
                },
                None => None,
            }
        } else {
            None
        };

        let mut blobs = BTreeMap::new();
        match blobs_sel {
            ArtifactBlobSelection::None => {}
            ArtifactBlobSelection::Missing { known_hashes } => {
                for (path, meta) in &version_info.files {
                    if known_hashes.contains(&meta.hash) || blobs.contains_key(&meta.hash) {
                        continue;
                    }
                    let raw = self
                        .blobs
                        .get(&meta.hash)
                        .map_err(|e| bad(format!("couldn't read blob for {path}: {e}")))?
                        .ok_or_else(|| bad(format!("artifact blob missing for {path}")))?;
                    blobs.insert(meta.hash.clone(), Bytes(raw));
                }
            }
            ArtifactBlobSelection::Paths { paths } => {
                for wanted in paths {
                    let clean = validate_rel_path(wanted).map_err(bad)?;
                    if let Some(meta) = version_info.files.get(&clean)
                        && !blobs.contains_key(&meta.hash)
                    {
                        let raw = self
                            .blobs
                            .get(&meta.hash)
                            .map_err(|e| bad(format!("couldn't read blob for {clean}: {e}")))?
                            .ok_or_else(|| bad(format!("artifact blob missing for {clean}")))?;
                        blobs.insert(meta.hash.clone(), Bytes(raw));
                    }
                }
            }
        }

        Ok(WorkerArtifactData {
            summary,
            version: version_info,
            state,
            checkpoint_state,
            blobs,
            worker_generation: self.generation,
            seq,
        })
    }

    pub fn list_versions(
        &self,
        artifact: ArtifactId,
    ) -> Result<ListArtifactVersionsReply, RpcError> {
        let guard = self.inner.lock();
        let _ = load_summary_row(&guard.db, self.own_device, artifact)?;
        let mut query = guard
            .db
            .prepare(
                "SELECT version, files_manifest_json, state_schema_version,
                        state_checkpoint_hash, note, created_at_ms
                 FROM artifact_versions
                 WHERE artifact_id = ?1
                 ORDER BY version DESC",
            )
            .map_err(sql_err)?;
        let mut rows = query.query([artifact.to_string()]).map_err(sql_err)?;
        let mut versions = Vec::new();
        while let Some(row) = rows.next().map_err(sql_err)? {
            let ver: i64 = row.get(0).map_err(sql_err)?;
            let manifest_json: String = row.get(1).map_err(sql_err)?;
            let schema: i64 = row.get(2).map_err(sql_err)?;
            let checkpoint_hash: Option<String> = row.get(3).map_err(sql_err)?;
            let note: Option<String> = row.get(4).map_err(sql_err)?;
            let created_at_ms: i64 = row.get(5).map_err(sql_err)?;
            let files: ArtifactManifest = parse_json(&manifest_json)?;
            versions.push(ArtifactVersion {
                version: ver.cast_unsigned(),
                files,
                state_schema_version: schema as u32,
                state_checkpoint_hash: checkpoint_hash,
                note,
                created_at_ms: created_at_ms.cast_unsigned(),
            });
        }
        Ok(ListArtifactVersionsReply { versions })
    }

    pub fn mutate_state(
        &self,
        artifact: ArtifactId,
        mutation: &StateMutation,
        caller_thread: Option<ThreadId>,
        caller_sandboxed: bool,
        now_ms: u64,
    ) -> Result<(WorkerArtifactStateMutated, Option<WorkerArtifactEvent>), RpcError> {
        if mutation.operation_id.trim().is_empty() {
            return Err(bad("operation_id cannot be empty"));
        }
        let mut guard = self.inner.lock();
        let inner = &mut *guard;
        let tx = inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;

        let (summary, _space) = load_summary_row(&tx, self.own_device, artifact)?;
        if caller_sandboxed && !summary.is_sandboxed {
            return Err(bad("sandboxed thread cannot mutate an untainted artifact"));
        }
        if summary.archived_at_ms.is_some() {
            return Err(bad("archived artifact state cannot be mutated"));
        }

        let existing_receipt: Option<String> = tx
            .query_row(
                "SELECT outcome_json FROM artifact_receipts
                 WHERE artifact_id = ?1 AND operation_id = ?2",
                params![artifact.to_string(), mutation.operation_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql_err)?;
        if let Some(raw) = existing_receipt {
            let _: AppliedReceipt = parse_json(&raw)?;
            let (current_rev, current_schema, current_state) = load_state_row(&tx, artifact)?;
            let seq = inner.last_seq;
            drop(tx);
            return Ok((
                WorkerArtifactStateMutated {
                    outcome: StateMutationOutcome::Applied {
                        state_rev: current_rev,
                        state_schema_version: current_schema,
                        state: current_state,
                    },
                    summary,
                    worker_generation: self.generation,
                    seq,
                },
                None,
            ));
        }

        let (current_rev, current_schema, mut state) = load_state_row(&tx, artifact)?;
        let conflict_reason = if mutation.state_schema_version != current_schema {
            Some(format!(
                "state schema mismatch: sent v{}, current is v{current_schema}",
                mutation.state_schema_version
            ))
        } else if let Some(base_ver) = mutation.base_content_version
            && base_ver != summary.latest_version
        {
            Some(format!(
                "content version mismatch: sent v{base_ver}, current is v{}",
                summary.latest_version
            ))
        } else if mutation.base_state_rev != current_rev {
            Some(format!(
                "state revision conflict: base rev {}, current rev {current_rev}",
                mutation.base_state_rev
            ))
        } else {
            None
        };

        if let Some(reason) = conflict_reason {
            let seq = inner.last_seq;
            drop(tx);
            return Ok((
                WorkerArtifactStateMutated {
                    outcome: StateMutationOutcome::Conflict {
                        current_state_rev: current_rev,
                        current_content_version: summary.latest_version,
                        current_state_schema_version: current_schema,
                        state,
                        reason,
                    },
                    summary,
                    worker_generation: self.generation,
                    seq,
                },
                None,
            ));
        }

        apply_state_ops(&mut state, &mutation.ops).map_err(bad)?;
        let next_rev = current_rev + 1;
        let state_json = json_string(&state)?;

        tx.execute(
            "UPDATE artifact_state SET state_rev = ?2, state_json = ?3 WHERE artifact_id = ?1",
            params![artifact.to_string(), next_rev.cast_signed(), state_json],
        )
        .map_err(sql_err)?;

        let taint_delta = i64::from(caller_thread.is_some() && caller_sandboxed);
        tx.execute(
            "UPDATE artifacts
             SET state_rev = ?2, updated_at_ms = ?3, sandbox_tainted = sandbox_tainted | ?4
             WHERE id = ?1",
            params![
                artifact.to_string(),
                next_rev.cast_signed(),
                now_ms.cast_signed(),
                taint_delta,
            ],
        )
        .map_err(sql_err)?;

        record_receipt(
            &tx,
            artifact,
            &mutation.operation_id,
            &AppliedReceipt {
                state_rev: next_rev,
                state_schema_version: current_schema,
            },
        )?;

        tx.commit().map_err(sql_err)?;
        inner.last_seq = inner.last_seq.saturating_add(1);
        let seq = inner.last_seq;

        let updated = ArtifactSummary {
            state_rev: next_rev,
            is_sandboxed: summary.is_sandboxed || taint_delta != 0,
            updated_at_ms: now_ms,
            ..summary
        };
        let event = WorkerArtifactEvent {
            artifact,
            worker_generation: self.generation,
            seq,
            ownership_generation: updated.ownership_generation,
            change: WorkerArtifactChange::StateUpdated {
                summary: updated.clone(),
                state: state.clone(),
            },
        };
        Ok((
            WorkerArtifactStateMutated {
                outcome: StateMutationOutcome::Applied {
                    state_rev: next_rev,
                    state_schema_version: current_schema,
                    state,
                },
                summary: updated,
                worker_generation: self.generation,
                seq,
            },
            Some(event),
        ))
    }

    pub fn manage(
        &self,
        artifact: ArtifactId,
        action: &ManageArtifactAction,
        actor_thread: Option<ThreadId>,
        actor_sandboxed: bool,
        move_target: Option<MoveArtifactTarget>,
        now_ms: u64,
    ) -> Result<(WorkerArtifactManaged, Option<WorkerArtifactEvent>), RpcError> {
        let _folders = self.folders.lock();
        let _gc = self.blobs.hold_gc();
        let mut guard = self.inner.lock();
        let inner = &mut *guard;
        let tx = inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;

        let (summary, old_space) = load_summary_row(&tx, self.own_device, artifact)?;
        let sandbox_tainted = actor_thread.is_some() && actor_sandboxed;
        if sandbox_tainted && !summary.is_sandboxed {
            return Err(bad("sandboxed thread cannot modify an untainted artifact"));
        }

        match action {
            ManageArtifactAction::LegacyPromote { .. } => Err(bad(
                "artifact promote has been replaced by move; project and global scopes are no longer supported",
            )),
            ManageArtifactAction::Move {
                thread,
                expected_generation,
            } => {
                if actor_thread.is_some() {
                    return Err(bad(
                        "moving artifacts between threads is only available from the app",
                    ));
                }
                let target =
                    move_target.ok_or_else(|| bad("missing move target location for worker"))?;
                if summary.archived_at_ms.is_some() && !target.allow_archived {
                    return Err(bad("archived artifact cannot be moved"));
                }
                if summary.ownership_generation != *expected_generation {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        format!(
                            "artifact was already moved (expected generation {expected_generation}, current is {})",
                            summary.ownership_generation
                        ),
                    ));
                }
                if target.owner != *thread {
                    return Err(bad("mismatched move target owner"));
                }
                if *thread == summary.owner && target.space == old_space {
                    let seq = inner.last_seq;
                    drop(tx);
                    return Ok((
                        WorkerArtifactManaged {
                            summary,
                            restored_state: None,
                            worker_generation: self.generation,
                            seq,
                        },
                        None,
                    ));
                }
                let latest_ver = load_version_row(&tx, artifact, summary.latest_version)?;
                let old_target = editable::EditableTarget {
                    owner: summary.owner,
                    space: old_space,
                    artifact,
                };
                let new_target = editable::EditableTarget {
                    owner: target.owner,
                    space: target.space,
                    artifact,
                };
                let has_its_folder = old_target.is_same_folder(&new_target)
                    || editable::move_editable_dir(&self.home, old_target, new_target)
                        .map_err(|why| bad(format!("couldn't move its folder: {why}")))?;
                let next_generation = summary.ownership_generation + 1;
                let moved = tx.execute(
                    "UPDATE artifacts
                     SET owner_thread_id = ?2, space_id = ?3, ownership_generation = ?4,
                         sandbox_tainted = sandbox_tainted | ?5,
                         idempotency_key = NULL, updated_at_ms = ?6
                     WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        target.owner.to_string(),
                        target.space.map(|s| s.to_string()),
                        next_generation.cast_signed(),
                        i64::from(target.target_sandboxed),
                        now_ms.cast_signed(),
                    ],
                );
                if let Err(err) = moved.and_then(|_| tx.commit()) {
                    let _ = editable::move_editable_dir(&self.home, new_target, old_target);
                    return Err(sql_err(err));
                }
                inner.last_seq = inner.last_seq.saturating_add(1);
                let seq = inner.last_seq;
                drop(guard);

                if !has_its_folder {
                    let _ =
                        self.write_folder(new_target, &latest_ver.files, summary.latest_version);
                }

                let updated = ArtifactSummary {
                    owner: target.owner,
                    ownership_generation: next_generation,
                    is_sandboxed: summary.is_sandboxed || target.target_sandboxed,
                    updated_at_ms: now_ms,
                    ..summary
                };
                let event = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq,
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
                        seq,
                    },
                    Some(event),
                ))
            }
            ManageArtifactAction::Archive => {
                let archived_at_ms = summary.archived_at_ms.unwrap_or(now_ms);
                tx.execute(
                    "UPDATE artifacts SET archived_at_ms = ?2, updated_at_ms = ?3 WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        archived_at_ms.cast_signed(),
                        now_ms.cast_signed(),
                    ],
                )
                .map_err(sql_err)?;
                tx.commit().map_err(sql_err)?;
                inner.last_seq = inner.last_seq.saturating_add(1);
                let seq = inner.last_seq;
                let updated = ArtifactSummary {
                    archived_at_ms: Some(archived_at_ms),
                    updated_at_ms: now_ms,
                    ..summary
                };
                let event = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq,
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
                        seq,
                    },
                    Some(event),
                ))
            }
            ManageArtifactAction::RestoreArchived => {
                tx.execute(
                    "UPDATE artifacts SET archived_at_ms = NULL, updated_at_ms = ?2 WHERE id = ?1",
                    params![artifact.to_string(), now_ms.cast_signed()],
                )
                .map_err(sql_err)?;
                tx.commit().map_err(sql_err)?;
                inner.last_seq = inner.last_seq.saturating_add(1);
                let seq = inner.last_seq;
                let updated = ArtifactSummary {
                    archived_at_ms: None,
                    updated_at_ms: now_ms,
                    ..summary
                };
                let event = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq,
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
                        seq,
                    },
                    Some(event),
                ))
            }
            ManageArtifactAction::Rename { name, icon } => {
                let clean = normalize_name(name).map_err(bad)?;
                let next_icon = match icon {
                    Some(raw) => normalize_icon(raw.as_deref()).map_err(bad)?,
                    None => summary.icon.clone(),
                };
                tx.execute(
                    "UPDATE artifacts
                     SET name = ?2, icon = ?3, updated_at_ms = ?4,
                         sandbox_tainted = MAX(sandbox_tainted, ?5)
                     WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        clean,
                        next_icon,
                        now_ms.cast_signed(),
                        i64::from(sandbox_tainted),
                    ],
                )
                .map_err(sql_err)?;
                tx.commit().map_err(sql_err)?;
                inner.last_seq = inner.last_seq.saturating_add(1);
                let seq = inner.last_seq;
                let updated = ArtifactSummary {
                    name: clean,
                    icon: next_icon,
                    is_sandboxed: summary.is_sandboxed || sandbox_tainted,
                    updated_at_ms: now_ms,
                    ..summary
                };
                let event = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq,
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
                        seq,
                    },
                    Some(event),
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
                if summary.archived_at_ms.is_some() {
                    return Err(bad(
                        "archived artifact must be restored before changing version",
                    ));
                }
                if let Some(expected) = expected_version
                    && *expected != summary.latest_version
                {
                    return Err(bad(format!(
                        "version conflict: expected v{expected}, current is v{}",
                        summary.latest_version
                    )));
                }
                let target_ver = load_version_row(&tx, artifact, *version)?;
                for (path, meta) in &target_ver.files {
                    if self
                        .blobs
                        .get(&meta.hash)
                        .map_err(|e| bad(format!("couldn't read blob for {path}: {e}")))?
                        .is_none()
                    {
                        return Err(bad(format!(
                            "cannot restore v{version}: missing blob for {path}"
                        )));
                    }
                }
                let with_state = matches!(action, ManageArtifactAction::RestoreCheckpoint { .. });
                let expected_state_rev = match action {
                    ManageArtifactAction::RestoreCheckpoint {
                        expected_state_rev, ..
                    } => *expected_state_rev,
                    _ => None,
                };
                let (mut state_rev, mut state_schema_version) = load_state_meta(&tx, artifact)?;
                if let Some(expected_rev) = expected_state_rev
                    && expected_rev != state_rev
                {
                    return Err(bad(format!(
                        "state revision conflict: expected rev {expected_rev}, current is rev {state_rev}"
                    )));
                }
                if !with_state && target_ver.state_schema_version != state_schema_version {
                    return Err(bad(format!(
                        "cannot restore code only: data structure changed (v{} vs current v{state_schema_version})",
                        target_ver.state_schema_version
                    )));
                }
                let mut restored_state = None;
                let mut new_checkpoint_hash = None;
                let validated_checkpoint = if with_state {
                    let hash = target_ver
                        .state_checkpoint_hash
                        .as_deref()
                        .ok_or_else(|| bad(format!("version {version} has no state checkpoint")))?;
                    let raw = self
                        .blobs
                        .get(hash)
                        .map_err(|e| bad(format!("couldn't read state checkpoint: {e}")))?
                        .ok_or_else(|| bad("state checkpoint blob is missing"))?;
                    let state: Value =
                        serde_json::from_slice(&raw).map_err(|e| bad(e.to_string()))?;
                    validate_state_json(&state).map_err(bad)?;
                    Some((hash.to_owned(), state))
                } else {
                    None
                };
                let latest_ver = load_version_row(&tx, artifact, summary.latest_version)?;
                let base_version = if validated_checkpoint.is_some() {
                    ensure_live_state_checkpoint(
                        &tx,
                        &self.blobs,
                        artifact,
                        &summary,
                        &latest_ver.files,
                        "Before restore",
                        now_ms,
                    )?
                } else {
                    summary.latest_version
                };
                if let Some((hash, state)) = validated_checkpoint {
                    state_rev += 1;
                    state_schema_version = target_ver.state_schema_version;
                    let state_json = json_string(&state)?;
                    tx.execute(
                        "UPDATE artifact_state
                         SET state_rev = ?2, state_schema_version = ?3, state_json = ?4
                         WHERE artifact_id = ?1",
                        params![
                            artifact.to_string(),
                            state_rev.cast_signed(),
                            i64::from(state_schema_version),
                            state_json,
                        ],
                    )
                    .map_err(sql_err)?;
                    new_checkpoint_hash = Some(hash);
                    restored_state = Some(state);
                }
                let next_version = base_version + 1;
                let note = Some(format!(
                    "Restored {} from v{version}",
                    if with_state { "checkpoint" } else { "content" }
                ));
                tx.execute(
                    "INSERT INTO artifact_versions (
                         artifact_id, version, files_manifest_json, state_schema_version,
                         state_checkpoint_hash, note, created_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        artifact.to_string(),
                        next_version.cast_signed(),
                        json_string(&target_ver.files)?,
                        i64::from(state_schema_version),
                        new_checkpoint_hash,
                        note,
                        now_ms.cast_signed(),
                    ],
                )
                .map_err(sql_err)?;
                tx.execute(
                    "UPDATE artifacts
                     SET latest_version = ?2, state_schema_version = ?3,
                         state_rev = ?4, updated_at_ms = ?5,
                         sandbox_tainted = MAX(sandbox_tainted, ?6)
                     WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        next_version.cast_signed(),
                        i64::from(state_schema_version),
                        state_rev.cast_signed(),
                        now_ms.cast_signed(),
                        i64::from(sandbox_tainted),
                    ],
                )
                .map_err(sql_err)?;
                prune_old_versions(&tx, artifact)?;
                tx.commit().map_err(sql_err)?;
                inner.last_seq = inner.last_seq.saturating_add(1);
                let seq = inner.last_seq;
                drop(guard);

                let editable_target = editable::EditableTarget {
                    owner: summary.owner,
                    space: old_space,
                    artifact,
                };
                let _ = self.write_folder(editable_target, &target_ver.files, next_version);

                let updated = ArtifactSummary {
                    latest_version: next_version,
                    state_schema_version,
                    state_rev,
                    has_errors: false,
                    is_sandboxed: summary.is_sandboxed || sandbox_tainted,
                    updated_at_ms: now_ms,
                    ..summary
                };
                let event = WorkerArtifactEvent {
                    artifact,
                    worker_generation: self.generation,
                    seq,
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
                        seq,
                    },
                    Some(event),
                ))
            }
        }
    }

    pub fn delete(&self, artifact: ArtifactId) -> Result<Option<WorkerArtifactEvent>, RpcError> {
        let _folders = self.folders.lock();
        let mut guard = self.inner.lock();
        let inner = &mut *guard;
        let tx = inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql_err)?;
        let (summary, space) = match load_summary_row(&tx, self.own_device, artifact) {
            Ok(existing) => existing,
            Err(error) if error.kind == RpcErrorKind::Gone => return Ok(None),
            Err(error) => return Err(error),
        };
        let folder = editable::EditableTarget {
            owner: summary.owner,
            space,
            artifact,
        };
        editable::remove_editable_dir(&self.home, folder)
            .map_err(|err| bad(format!("couldn't remove its folder: {err}")))?;
        let key = artifact.to_string();
        for sql in [
            "DELETE FROM artifacts WHERE id = ?1",
            "DELETE FROM artifact_versions WHERE artifact_id = ?1",
            "DELETE FROM artifact_state WHERE artifact_id = ?1",
            "DELETE FROM artifact_receipts WHERE artifact_id = ?1",
        ] {
            tx.execute(sql, [&key]).map_err(sql_err)?;
        }
        tx.commit().map_err(sql_err)?;
        inner.last_seq = inner.last_seq.saturating_add(1);
        let seq = inner.last_seq;
        drop(guard);

        Ok(Some(WorkerArtifactEvent {
            artifact,
            worker_generation: self.generation,
            seq,
            ownership_generation: summary.ownership_generation,
            change: WorkerArtifactChange::Deleted,
        }))
    }

    pub fn sync_editable_for_owner(
        &self,
        owner: ThreadId,
        editing_thread: ThreadId,
        now_ms: u64,
    ) -> Vec<WorkerArtifactEvent> {
        let _folders = self.folders.lock();
        let candidates: Vec<ArtifactId> = {
            let guard = self.inner.lock();
            let mut stmt = match guard
                .db
                .prepare("SELECT id FROM artifacts WHERE owner_thread_id = ?1")
            {
                Ok(stmt) => stmt,
                Err(_) => return Vec::new(),
            };
            let rows = match stmt.query_map([owner.to_string()], |row| row.get::<_, String>(0)) {
                Ok(rows) => rows,
                Err(_) => return Vec::new(),
            };
            rows.filter_map(|id| id.ok()?.parse().ok()).collect()
        };
        candidates
            .into_iter()
            .filter_map(|artifact| {
                let saved = self.save_folder_alone(artifact, Some(editing_thread), now_ms);
                saved.unwrap_or_else(|err| {
                    tracing::debug!(%artifact, %err, "skipped an artifact's folder at turn end");
                    None
                })
            })
            .collect()
    }

    pub fn save_folder(
        &self,
        artifact: ArtifactId,
        editing_thread: Option<ThreadId>,
        now_ms: u64,
    ) -> Result<Option<WorkerArtifactEvent>, RpcError> {
        let _folders = self.folders.lock();
        self.save_folder_alone(artifact, editing_thread, now_ms)
    }

    fn save_folder_alone(
        &self,
        artifact: ArtifactId,
        editing_thread: Option<ThreadId>,
        now_ms: u64,
    ) -> Result<Option<WorkerArtifactEvent>, RpcError> {
        let (summary, space, latest, written) = {
            let guard = self.inner.lock();
            let (summary, space) = load_summary_row(&guard.db, self.own_device, artifact)?;
            let latest = load_version_row(&guard.db, artifact, summary.latest_version)?;
            let written = match folder_version(&guard.db, artifact)? {
                version if version == summary.latest_version => None,
                version => Some(load_version_row(&guard.db, artifact, version).ok()),
            };
            (summary, space, latest, written)
        };
        let folder = editable::EditableTarget {
            owner: summary.owner,
            space,
            artifact,
        };
        let in_folder = editable::read_existing_bundle(&self.home, folder)
            .map_err(|why| bad(format!("its folder can't be saved: {why}")))?;
        if let Some(before) = &written {
            let before = before.as_ref().map(|its| &its.files);
            let is_ours = |(path, bytes): (&String, &Vec<u8>)| {
                has_file(&latest.files, path, bytes)
                    || before.is_some_and(|files| has_file(files, path, bytes))
            };
            if in_folder.iter().flatten().all(is_ours) {
                self.write_folder(folder, &latest.files, summary.latest_version)?;
                return Ok(None);
            }
        }
        if in_folder.is_none_or(|its| manifests_match_bytes(&latest.files, &its)) {
            return Ok(None);
        }
        if summary.archived_at_ms.is_some() || summary.is_sandboxed {
            return Err(bad(UNSAVED_FOLDER));
        }
        if written.is_some() {
            self.note_folder_version(artifact, summary.latest_version)?;
        }
        let req = EditArtifactRequest {
            thread: editing_thread.unwrap_or(summary.owner),
            artifact,
            expected_version: summary.latest_version,
            expected_state_rev: None,
            file: None,
            edits: Vec::new(),
            put_files: BTreeMap::new(),
            delete_files: Vec::new(),
            replace_files: false,
            from_folder: true,
            note: Some("Updated files on disk".to_owned()),
            next_state_schema_version: None,
            state_ops: Vec::new(),
            save_checkpoint: false,
        };
        self.edit_alone(false, &req, now_ms)
            .map(|(_, event)| event)
            .map_err(|why| bad(format!("its folder can't be saved: {why}")))
    }

    pub fn gc_blobs(&self) -> Result<usize, String> {
        let guard_gc = self.blobs.lock_gc();
        let referenced = {
            let guard = self.inner.lock();
            referenced_blobs(&guard.db).map_err(|e| e.to_string())?
        };
        self.blobs
            .gc_locked(&guard_gc, &referenced)
            .map_err(|e| e.to_string())
    }
}

fn has_file(manifest: &ArtifactManifest, path: &str, bytes: &[u8]) -> bool {
    manifest
        .get(path)
        .is_some_and(|meta| meta.bytes as usize == bytes.len() && meta.hash == sha256_hex(bytes))
}

fn manifests_match_bytes(manifest: &ArtifactManifest, files: &BTreeMap<String, Vec<u8>>) -> bool {
    manifest.len() == files.len()
        && files
            .iter()
            .all(|(path, bytes)| has_file(manifest, path, bytes))
}

fn load_summary_row(
    db: &Connection,
    own_device: DeviceId,
    artifact: ArtifactId,
) -> Result<(ArtifactSummary, Option<SpaceId>), RpcError> {
    let row = db
        .query_row(
            "SELECT id, kind, owner_thread_id, space_id, ownership_generation, name, icon,
                    latest_version, state_schema_version, state_rev, created_at_ms, updated_at_ms,
                    archived_at_ms, sandbox_tainted
             FROM artifacts WHERE id = ?1",
            [artifact.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, Option<i64>>(12)?,
                    row.get::<_, i64>(13)?,
                ))
            },
        )
        .optional()
        .map_err(sql_err)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    let id: ArtifactId = row.0.parse().map_err(|_| bad("bad artifact id"))?;
    let kind: ArtifactKind = parse_json(&format!("\"{}\"", row.1))?;
    let owner: ThreadId = row.2.parse().map_err(|_| bad("bad owner thread id"))?;
    let space: Option<SpaceId> = row
        .3
        .as_deref()
        .map(|s| s.parse::<SpaceId>().map_err(|_| bad("bad space id")))
        .transpose()?;
    Ok((
        ArtifactSummary {
            id,
            kind,
            owner,
            owner_device: Some(own_device),
            ownership_generation: row.4.cast_unsigned(),
            name: row.5,
            icon: row.6,
            latest_version: row.7.cast_unsigned(),
            state_schema_version: row.8 as u32,
            state_rev: row.9.cast_unsigned(),
            has_errors: false,
            is_sandboxed: row.13 != 0,
            created_at_ms: row.10.cast_unsigned(),
            updated_at_ms: row.11.cast_unsigned(),
            archived_at_ms: row.12.map(i64::cast_unsigned),
        },
        space,
    ))
}

fn folder_version(db: &Connection, artifact: ArtifactId) -> Result<u64, RpcError> {
    let version: i64 = db
        .query_row(
            "SELECT folder_version FROM artifacts WHERE id = ?1",
            [artifact.to_string()],
            |row| row.get(0),
        )
        .map_err(sql_err)?;
    Ok(version.cast_unsigned())
}

fn load_version_row(
    db: &Connection,
    artifact: ArtifactId,
    version: u64,
) -> Result<ArtifactVersion, RpcError> {
    let row = db
        .query_row(
            "SELECT version, files_manifest_json, state_schema_version,
                    state_checkpoint_hash, note, created_at_ms
             FROM artifact_versions
             WHERE artifact_id = ?1 AND version = ?2",
            params![artifact.to_string(), version.cast_signed()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()
        .map_err(sql_err)?
        .ok_or_else(|| bad(format!("artifact version {version} not found")))?;
    let files: ArtifactManifest = parse_json(&row.1)?;
    Ok(ArtifactVersion {
        version: row.0.cast_unsigned(),
        files,
        state_schema_version: row.2 as u32,
        state_checkpoint_hash: row.3,
        note: row.4,
        created_at_ms: row.5.cast_unsigned(),
    })
}

fn load_state_row(db: &Connection, artifact: ArtifactId) -> Result<(u64, u32, Value), RpcError> {
    let row = db
        .query_row(
            "SELECT state_rev, state_schema_version, state_json
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(sql_err)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    let state: Value = parse_json(&row.2)?;
    Ok((row.0.cast_unsigned(), row.1 as u32, state))
}

fn load_state_meta(db: &Connection, artifact: ArtifactId) -> Result<(u64, u32), RpcError> {
    let row = db
        .query_row(
            "SELECT state_rev, state_schema_version
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()
        .map_err(sql_err)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    Ok((row.0.cast_unsigned(), row.1 as u32))
}

fn validate_and_store_files(
    blobs: &BlobStore,
    kind: ArtifactKind,
    raw_files: &BTreeMap<String, Bytes>,
) -> Result<ArtifactManifest, RpcError> {
    if raw_files.is_empty() {
        return Err(bad("artifact must contain at least one file"));
    }
    if raw_files.len() > MAX_FILES_PER_VERSION {
        return Err(bad(format!(
            "artifact exceeds maximum of {MAX_FILES_PER_VERSION} files"
        )));
    }
    let mut normalized = BTreeMap::new();
    let mut total_bytes: usize = 0;
    for (path, content) in raw_files {
        let clean = validate_rel_path(path).map_err(bad)?;
        total_bytes = total_bytes
            .checked_add(content.0.len())
            .ok_or_else(|| bad("artifact bundle size overflow"))?;
        if total_bytes > MAX_BUNDLE_BYTES {
            return Err(bad(format!(
                "artifact bundle exceeds maximum size of {MAX_BUNDLE_BYTES} bytes"
            )));
        }
        normalized.insert(clean, content.0.as_slice());
    }
    if kind == ArtifactKind::Widget && !normalized.contains_key(INDEX_HTML) {
        return Err(bad("widget artifact must include index.html"));
    }
    let mut manifest = ArtifactManifest::new();
    for (path, bytes) in normalized {
        let hash = blobs
            .put(bytes)
            .map_err(|e| bad(format!("couldn't store artifact file {path}: {e}")))?;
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

fn ensure_live_state_checkpoint(
    db: &Connection,
    blobs: &BlobStore,
    artifact: ArtifactId,
    summary: &ArtifactSummary,
    current_manifest: &ArtifactManifest,
    backup_note: &str,
    now_ms: u64,
) -> Result<u64, RpcError> {
    let row: Option<(i64, String)> = db
        .query_row(
            "SELECT state_schema_version, state_json
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(sql_err)?;
    let Some((live_schema, raw_json)) = row else {
        return Ok(summary.latest_version);
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_json) else {
        return Ok(summary.latest_version);
    };
    let Ok(canonical_bytes) = validate_state_json(&parsed) else {
        return Ok(summary.latest_version);
    };
    let hash = blobs
        .put(&canonical_bytes)
        .map_err(|e| bad(format!("couldn't store backup checkpoint: {e}")))?;
    let latest_ver = load_version_row(db, artifact, summary.latest_version)?;
    if latest_ver.state_checkpoint_hash.as_deref() == Some(hash.as_str()) {
        return Ok(summary.latest_version);
    }
    if latest_ver.state_checkpoint_hash.is_none()
        && latest_ver.state_schema_version == live_schema as u32
    {
        db.execute(
            "UPDATE artifact_versions
             SET state_checkpoint_hash = ?3
             WHERE artifact_id = ?1 AND version = ?2",
            params![
                artifact.to_string(),
                summary.latest_version.cast_signed(),
                hash,
            ],
        )
        .map_err(sql_err)?;
        return Ok(summary.latest_version);
    }
    let backup_version = summary.latest_version + 1;
    db.execute(
        "INSERT INTO artifact_versions (
             artifact_id, version, files_manifest_json, state_schema_version,
             state_checkpoint_hash, note, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            artifact.to_string(),
            backup_version.cast_signed(),
            json_string(current_manifest)?,
            live_schema,
            hash,
            backup_note,
            now_ms.cast_signed(),
        ],
    )
    .map_err(sql_err)?;
    Ok(backup_version)
}

fn record_receipt(
    db: &Connection,
    artifact: ArtifactId,
    operation_id: &str,
    receipt: &AppliedReceipt,
) -> Result<(), RpcError> {
    let next_seq: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM artifact_receipts WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| row.get(0),
        )
        .map_err(sql_err)?;
    db.execute(
        "INSERT OR REPLACE INTO artifact_receipts (artifact_id, operation_id, seq, outcome_json)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            artifact.to_string(),
            operation_id,
            next_seq,
            json_string(receipt)?,
        ],
    )
    .map_err(sql_err)?;
    db.execute(
        "DELETE FROM artifact_receipts
         WHERE artifact_id = ?1
           AND seq NOT IN (
               SELECT seq FROM artifact_receipts
               WHERE artifact_id = ?1
               ORDER BY seq DESC
               LIMIT ?2
           )",
        params![artifact.to_string(), MAX_RECEIPTS_PER_ARTIFACT as i64],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn prune_old_versions(db: &Connection, artifact: ArtifactId) -> Result<(), RpcError> {
    db.execute(
        "DELETE FROM artifact_versions
         WHERE artifact_id = ?1
           AND version NOT IN (
               SELECT version FROM artifact_versions
               WHERE artifact_id = ?1
               ORDER BY version DESC
               LIMIT ?2
           )
           AND version NOT IN (
               SELECT version FROM artifact_versions
               WHERE artifact_id = ?1
                 AND state_checkpoint_hash IS NOT NULL
               ORDER BY version DESC
               LIMIT ?3
           )",
        params![
            artifact.to_string(),
            RETAINED_VERSIONS as i64,
            RETAINED_CHECKPOINTS as i64,
        ],
    )
    .map_err(sql_err)?;
    Ok(())
}

fn referenced_blobs(db: &Connection) -> Result<BTreeSet<String>, RpcError> {
    let mut query = db
        .prepare("SELECT files_manifest_json, state_checkpoint_hash FROM artifact_versions")
        .map_err(sql_err)?;
    let mut rows = query.query([]).map_err(sql_err)?;
    let mut hashes = BTreeSet::new();
    while let Some(row) = rows.next().map_err(sql_err)? {
        let manifest_json: String = row.get(0).map_err(sql_err)?;
        let manifest: ArtifactManifest = parse_json(&manifest_json)?;
        for meta in manifest.values() {
            hashes.insert(meta.hash.clone());
        }
        let checkpoint: Option<String> = row.get(1).map_err(sql_err)?;
        if let Some(hash) = checkpoint {
            hashes.insert(hash);
        }
    }
    Ok(hashes)
}
