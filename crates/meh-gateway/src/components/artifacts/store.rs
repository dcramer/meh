use super::{BlobStore, State};
use crate::{
    Result, Step, StoreError,
    base::db::{Stored, id, json, parse, text},
};
use meh_link::{
    api::{
        Artifacts, Index, News,
        artifacts::{
            ArtifactDisposition, ArtifactEvent, CreateArtifactReply, CreateArtifactRequest,
            EditArtifactReply, EditArtifactRequest, ManageArtifactAction, ReadArtifactReply,
            owner_target, root_of, space_for_owner,
        },
    },
    pairing::Bytes,
    placement,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactFileMeta, ArtifactKind, ArtifactManifest, ArtifactSummary,
        ArtifactVersion, INDEX_HTML, LegacyArtifactScope, MAX_BUNDLE_BYTES,
        MAX_DIAGNOSTIC_MESSAGE_BYTES, MAX_DIAGNOSTIC_SOURCE_BYTES, MAX_DIAGNOSTICS_PER_ARTIFACT,
        MAX_FILES_PER_VERSION, MAX_RECEIPTS_PER_ARTIFACT, RETAINED_CHECKPOINTS, RETAINED_VERSIONS,
        StateMutation, StateMutationOutcome, apply_file_edits, apply_state_ops, guess_mime,
        normalize_icon, normalize_name, sanitize_diagnostic_text, validate_rel_path,
        validate_state_json,
    },
    id::{ArtifactId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Serialize, Deserialize)]
struct AppliedReceipt {
    state_rev: u64,
    state_schema_version: u32,
}

pub const LEGACY_TABLES: &str = "CREATE TABLE living_artifacts (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    name TEXT NOT NULL,
    icon TEXT,
    latest_version INTEGER NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_rev INTEGER NOT NULL,
    created_by TEXT,
    idempotency_key TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    archived_at_ms INTEGER
) STRICT, WITHOUT ROWID;
CREATE INDEX living_artifacts_by_scope ON living_artifacts (scope_kind, scope_id);
CREATE UNIQUE INDEX living_artifacts_idempotency
    ON living_artifacts (created_by, scope_kind, scope_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
CREATE TABLE living_artifact_versions (
    artifact_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    files_manifest_json TEXT NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_checkpoint_hash TEXT,
    note TEXT,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, version)
) STRICT, WITHOUT ROWID;
CREATE TABLE living_artifact_state (
    artifact_id TEXT PRIMARY KEY,
    state_rev INTEGER NOT NULL,
    state_schema_version INTEGER NOT NULL,
    state_json TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE living_artifact_receipts (
    artifact_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    outcome_json TEXT NOT NULL,
    PRIMARY KEY (artifact_id, operation_id)
) STRICT, WITHOUT ROWID;
CREATE TABLE living_artifact_diagnostics (
    seq INTEGER PRIMARY KEY,
    artifact_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    message TEXT NOT NULL,
    source TEXT,
    line INTEGER,
    at_ms INTEGER NOT NULL
) STRICT;
CREATE INDEX living_artifact_diagnostics_by_artifact
    ON living_artifact_diagnostics (artifact_id, seq);";

pub const LEGACY_SANDBOX_AND_EDITOR: &str = "ALTER TABLE living_artifacts
    ADD COLUMN sandbox_tainted INTEGER NOT NULL DEFAULT 1;
ALTER TABLE living_artifacts
    ADD COLUMN last_editor_thread TEXT;";

pub const RENAME_TO_ARTIFACTS: &str = "ALTER TABLE living_artifacts RENAME TO artifacts;
DROP INDEX living_artifacts_by_scope;
DROP INDEX living_artifacts_idempotency;
CREATE INDEX artifacts_by_scope ON artifacts (scope_kind, scope_id);
CREATE UNIQUE INDEX artifacts_idempotency
    ON artifacts (created_by, scope_kind, scope_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
ALTER TABLE living_artifact_versions RENAME TO artifact_versions;
ALTER TABLE living_artifact_state RENAME TO artifact_state;
ALTER TABLE living_artifact_receipts RENAME TO artifact_receipts;
ALTER TABLE living_artifact_diagnostics RENAME TO artifact_diagnostics;
DROP INDEX living_artifact_diagnostics_by_artifact;
CREATE INDEX artifact_diagnostics_by_artifact
    ON artifact_diagnostics (artifact_id, seq);";

pub const EXTENSION_NOTES_TABLE: &str = "CREATE TABLE artifact_extension_notes (
    artifact_id TEXT NOT NULL,
    extension_id TEXT NOT NULL,
    value_json TEXT NOT NULL,
    PRIMARY KEY (artifact_id, extension_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX artifact_extension_notes_by_extension
    ON artifact_extension_notes (extension_id);";

pub fn load_extension_note(
    db: &Connection,
    artifact: ArtifactId,
    extension: &str,
) -> Result<Option<Value>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value_json FROM artifact_extension_notes
             WHERE artifact_id = ?1 AND extension_id = ?2",
            params![artifact.to_string(), extension],
            |row| row.get(0),
        )
        .optional()
        .map_err(StoreError::from)?;
    raw.map(|text| parse(&text)).transpose().map_err(Into::into)
}

pub fn save_extension_note(
    step: &mut Step,
    artifact: ArtifactId,
    extension: &str,
    value: Option<&Value>,
) -> Result<()> {
    let key = artifact.to_string();
    match value.filter(|v| !v.is_null()) {
        Some(value) => {
            if !meh_proto::extension::fits(value) {
                return Err(bad(
                    "that's more than an extension can keep about an artifact",
                ));
            }
            let exists = step
                .tx()
                .query_row(
                    "SELECT 1 FROM artifacts WHERE id = ?1",
                    params![&key],
                    |_| Ok(()),
                )
                .optional()
                .map_err(StoreError::from)?
                .is_some();
            if !exists {
                return Ok(());
            }
            step.tx()
                .execute(
                    "INSERT INTO artifact_extension_notes (artifact_id, extension_id, value_json)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT (artifact_id, extension_id) DO UPDATE SET value_json = excluded.value_json",
                    params![key, extension, json(value)],
                )
                .map_err(StoreError::from)?;
        }
        None => {
            step.tx()
                .execute(
                    "DELETE FROM artifact_extension_notes
                     WHERE artifact_id = ?1 AND extension_id = ?2",
                    params![key, extension],
                )
                .map_err(StoreError::from)?;
        }
    }
    step.change(|state: &mut State| state.bump_notes());
    Ok(())
}

pub fn delete_extension_notes_for_missing(step: &mut Step) -> Result<()> {
    let mut query = step
        .tx()
        .prepare("SELECT DISTINCT extension_id FROM artifact_extension_notes")
        .map_err(StoreError::from)?;
    let existing: Vec<String> = query
        .query_map([], |row| text(row, 0))
        .map_err(StoreError::from)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(StoreError::from)?;
    drop(query);
    let mut removed = step
        .tx()
        .execute(
            "DELETE FROM artifact_extension_notes WHERE artifact_id NOT IN (SELECT id FROM artifacts)",
            [],
        )
        .map_err(StoreError::from)?
        > 0;
    for ext in existing {
        if !step.settings().extensions.contains_key(&ext) {
            step.tx()
                .execute(
                    "DELETE FROM artifact_extension_notes WHERE extension_id = ?1",
                    [&ext],
                )
                .map_err(StoreError::from)?;
            removed = true;
        }
    }
    if removed {
        step.change(|state: &mut State| state.bump_notes());
    }
    Ok(())
}

const NOT_FOUND: &str = "artifact not found";

fn bad(msg: impl Into<String>) -> crate::GatewayError {
    RpcError::from(msg.into()).into()
}

fn gone(msg: impl Into<String>) -> crate::GatewayError {
    RpcError::new(RpcErrorKind::Gone, msg).into()
}

pub fn all(db: &Connection) -> Stored<Artifacts> {
    let mut query = db.prepare(
        "SELECT id, kind, owner_thread_id, ownership_generation, name, icon, latest_version,
                state_schema_version, state_rev, created_at_ms, updated_at_ms, archived_at_ms,
                EXISTS (
                    SELECT 1 FROM artifact_diagnostics d
                    WHERE d.artifact_id = artifacts.id
                      AND d.version = artifacts.latest_version
                ),
                sandbox_tainted
         FROM artifacts",
    )?;
    let mut rows = query.query([])?;
    let mut found = Artifacts::new();
    while let Some(row) = rows.next()? {
        let read = || -> Stored<(ArtifactId, ArtifactSummary)> {
            let artifact_id: ArtifactId = id(&text(row, 0)?)?;
            let kind: ArtifactKind = parse(&format!("\"{}\"", text(row, 1)?))?;
            let owner: ThreadId = id(&text(row, 2)?)?;
            let ownership_generation = row.get::<_, i64>(3)?.cast_unsigned();
            let archived: Option<i64> = row.get(11)?;
            let is_sandboxed: i64 = row.get(13)?;
            let summary = ArtifactSummary {
                id: artifact_id,
                kind,
                owner,
                ownership_generation,
                name: text(row, 4)?,
                icon: row.get(5)?,
                latest_version: row.get::<_, i64>(6)?.cast_unsigned(),
                state_schema_version: row.get::<_, i64>(7)? as u32,
                state_rev: row.get::<_, i64>(8)?.cast_unsigned(),
                has_errors: row.get(12)?,
                is_sandboxed: is_sandboxed != 0,
                created_at_ms: row.get::<_, i64>(9)?.cast_unsigned(),
                updated_at_ms: row.get::<_, i64>(10)?.cast_unsigned(),
                archived_at_ms: archived.map(i64::cast_unsigned),
            };
            Ok((artifact_id, summary))
        };
        match read() {
            Ok((artifact_id, summary)) => drop(found.insert(artifact_id, summary)),
            Err(error) => {
                meh_telemetry::report!(error, "left a artifact alone that can't be read")
            }
        }
    }
    Ok(found)
}

pub fn load_summary(db: &Connection, artifact: ArtifactId) -> Result<ArtifactSummary> {
    let mut query = db
        .prepare(
            "SELECT id, kind, owner_thread_id, ownership_generation, name, icon, latest_version,
                    state_schema_version, state_rev, created_at_ms, updated_at_ms, archived_at_ms,
                    EXISTS (
                        SELECT 1 FROM artifact_diagnostics d
                        WHERE d.artifact_id = artifacts.id
                          AND d.version = artifacts.latest_version
                    ),
                    sandbox_tainted
             FROM artifacts WHERE id = ?1",
        )
        .map_err(StoreError::from)?;
    let row = query
        .query_row([artifact.to_string()], |row| {
            let id_str: String = row.get(0)?;
            let kind_str: String = row.get(1)?;
            let owner_str: String = row.get(2)?;
            let ownership_generation: i64 = row.get(3)?;
            let name: String = row.get(4)?;
            let icon: Option<String> = row.get(5)?;
            let latest_version: i64 = row.get(6)?;
            let state_schema_version: i64 = row.get(7)?;
            let state_rev: i64 = row.get(8)?;
            let created_at_ms: i64 = row.get(9)?;
            let updated_at_ms: i64 = row.get(10)?;
            let archived_at_ms: Option<i64> = row.get(11)?;
            let has_errors: bool = row.get(12)?;
            let sandbox_tainted: i64 = row.get(13)?;
            Ok((
                id_str,
                kind_str,
                owner_str,
                ownership_generation,
                name,
                icon,
                latest_version,
                state_schema_version,
                state_rev,
                created_at_ms,
                updated_at_ms,
                archived_at_ms,
                has_errors,
                sandbox_tainted != 0,
            ))
        })
        .optional()
        .map_err(StoreError::from)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    let artifact_id: ArtifactId = id(&row.0)?;
    let kind: ArtifactKind = parse(&format!("\"{}\"", row.1))?;
    let owner: ThreadId = id(&row.2)?;
    Ok(ArtifactSummary {
        id: artifact_id,
        kind,
        owner,
        ownership_generation: row.3.cast_unsigned(),
        name: row.4,
        icon: row.5,
        latest_version: row.6.cast_unsigned(),
        state_schema_version: row.7 as u32,
        state_rev: row.8.cast_unsigned(),
        has_errors: row.12,
        is_sandboxed: row.13,
        created_at_ms: row.9.cast_unsigned(),
        updated_at_ms: row.10.cast_unsigned(),
        archived_at_ms: row.11.map(i64::cast_unsigned),
    })
}

pub fn load_version(
    db: &Connection,
    artifact: ArtifactId,
    version: u64,
) -> Result<ArtifactVersion> {
    let row = db
        .query_row(
            "SELECT version, files_manifest_json, state_schema_version,
                    state_checkpoint_hash, note, created_at_ms
             FROM artifact_versions
             WHERE artifact_id = ?1 AND version = ?2",
            params![artifact.to_string(), version.cast_signed()],
            |row| {
                let version: i64 = row.get(0)?;
                let manifest_json: String = row.get(1)?;
                let schema: i64 = row.get(2)?;
                let checkpoint: Option<String> = row.get(3)?;
                let note: Option<String> = row.get(4)?;
                let created_at_ms: i64 = row.get(5)?;
                Ok((
                    version,
                    manifest_json,
                    schema,
                    checkpoint,
                    note,
                    created_at_ms,
                ))
            },
        )
        .optional()
        .map_err(StoreError::from)?
        .ok_or_else(|| bad(format!("artifact version {version} not found")))?;
    let files: ArtifactManifest = parse(&row.1)?;
    Ok(ArtifactVersion {
        version: row.0.cast_unsigned(),
        files,
        state_schema_version: row.2 as u32,
        state_checkpoint_hash: row.3,
        note: row.4,
        created_at_ms: row.5.cast_unsigned(),
    })
}

pub fn load_state(db: &Connection, artifact: ArtifactId) -> Result<(u64, u32, Value)> {
    let row = db
        .query_row(
            "SELECT state_rev, state_schema_version, state_json
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| {
                let rev: i64 = row.get(0)?;
                let schema: i64 = row.get(1)?;
                let raw: String = row.get(2)?;
                Ok((rev, schema, raw))
            },
        )
        .optional()
        .map_err(StoreError::from)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    let state: Value = parse(&row.2)?;
    Ok((row.0.cast_unsigned(), row.1 as u32, state))
}

pub fn load_diagnostics(
    db: &Connection,
    artifact: ArtifactId,
    version: u64,
) -> Result<Vec<ArtifactDiagnostic>> {
    let mut query = db
        .prepare(
            "SELECT version, message, source, line, at_ms
             FROM artifact_diagnostics
             WHERE artifact_id = ?1 AND version = ?2
             ORDER BY seq DESC
             LIMIT ?3",
        )
        .map_err(StoreError::from)?;
    let mut rows = query
        .query(params![
            artifact.to_string(),
            version.cast_signed(),
            MAX_DIAGNOSTICS_PER_ARTIFACT as i64
        ])
        .map_err(StoreError::from)?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().map_err(StoreError::from)? {
        let line: Option<i64> = row.get(3).map_err(StoreError::from)?;
        items.push(ArtifactDiagnostic {
            version: row
                .get::<_, i64>(0)
                .map_err(StoreError::from)?
                .cast_unsigned(),
            message: row.get(1).map_err(StoreError::from)?,
            source: row.get(2).map_err(StoreError::from)?,
            line: line.map(|l| l as u32),
            at_ms: row
                .get::<_, i64>(4)
                .map_err(StoreError::from)?
                .cast_unsigned(),
        });
    }
    items.reverse();
    Ok(items)
}

fn validate_and_store_files(
    blobs: &BlobStore,
    kind: ArtifactKind,
    raw_files: &BTreeMap<String, Bytes>,
) -> Result<ArtifactManifest> {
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
        let hash = blobs.put(bytes)?;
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

pub struct PreparedCreate {
    pub name: String,
    pub icon: Option<String>,
    pub manifest: ArtifactManifest,
    pub state_json: String,
    pub checkpoint_hash: String,
}

pub fn prepare_create(blobs: &BlobStore, req: &CreateArtifactRequest) -> Result<PreparedCreate> {
    let name = normalize_name(&req.name).map_err(bad)?;
    let icon = normalize_icon(req.icon.as_deref()).map_err(bad)?;
    let manifest = validate_and_store_files(blobs, req.kind, &req.files)?;
    let initial_state = req
        .initial_state
        .clone()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let state_bytes = validate_state_json(&initial_state).map_err(bad)?;
    let state_json = String::from_utf8(state_bytes).map_err(|e| bad(e.to_string()))?;
    let checkpoint_hash = blobs.put(state_json.as_bytes())?;
    Ok(PreparedCreate {
        name,
        icon,
        manifest,
        state_json,
        checkpoint_hash,
    })
}

pub fn create(
    step: &mut Step,
    req: &CreateArtifactRequest,
    prepared: PreparedCreate,
) -> Result<CreateArtifactReply> {
    if matches!(
        req.legacy_scope,
        Some(LegacyArtifactScope::Project(_) | LegacyArtifactScope::Global)
    ) {
        return Err(bad(
            "project and global artifact scopes have been removed; artifacts are owned by threads",
        ));
    }
    let owner = root_of(step.index(), req.thread);
    verify_owner_exists(step, owner)?;
    if let Some(idem) = req.idempotency_key.as_deref().filter(|s| !s.is_empty()) {
        let existing: Option<String> = step
            .tx()
            .query_row(
                "SELECT id FROM artifacts
                 WHERE created_by = ?1 AND owner_thread_id = ?2 AND idempotency_key = ?3",
                params![req.thread.to_string(), owner.to_string(), idem],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::from)?;
        if let Some(existing_id) = existing {
            let artifact_id: ArtifactId = id(&existing_id)?;
            let summary = load_summary(step.tx(), artifact_id)?;
            let version = load_version(step.tx(), artifact_id, summary.latest_version)?;
            return Ok(CreateArtifactReply {
                summary,
                files: version.files,
                created: false,
            });
        }
    }

    let PreparedCreate {
        name,
        icon,
        manifest,
        state_json,
        checkpoint_hash,
    } = prepared;

    let now = step.now_ms();
    let artifact_id = ArtifactId::made_at(now);
    let kind_str = match req.kind {
        ArtifactKind::Widget => "widget",
    };
    let is_sandboxed = step
        .index()
        .threads
        .get(&req.thread)
        .is_some_and(|t| t.summary.is_sandboxed)
        || step
            .index()
            .threads
            .get(&owner)
            .is_some_and(|t| t.summary.is_sandboxed);

    step.tx()
        .execute(
            "INSERT INTO artifacts (
                 id, kind, owner_thread_id, ownership_generation, name, icon, latest_version,
                 state_schema_version, state_rev, created_by, idempotency_key,
                 created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
             ) VALUES (?1, ?2, ?3, 0, ?4, ?5, 1, 1, 0, ?6, ?7, ?8, ?8, NULL, ?9, ?6)",
            params![
                artifact_id.to_string(),
                kind_str,
                owner.to_string(),
                name,
                icon,
                req.thread.to_string(),
                req.idempotency_key.as_deref().filter(|s| !s.is_empty()),
                now.cast_signed(),
                i64::from(is_sandboxed),
            ],
        )
        .map_err(StoreError::from)?;

    step.tx()
        .execute(
            "INSERT INTO artifact_versions (
                 artifact_id, version, files_manifest_json, state_schema_version,
                 state_checkpoint_hash, note, created_at_ms
             ) VALUES (?1, 1, ?2, 1, ?3, NULL, ?4)",
            params![
                artifact_id.to_string(),
                json(&manifest),
                checkpoint_hash,
                now.cast_signed(),
            ],
        )
        .map_err(StoreError::from)?;

    step.tx()
        .execute(
            "INSERT INTO artifact_state (
                 artifact_id, state_rev, state_schema_version, state_json
             ) VALUES (?1, 0, 1, ?2)",
            params![artifact_id.to_string(), state_json],
        )
        .map_err(StoreError::from)?;

    let summary = ArtifactSummary {
        id: artifact_id,
        kind: req.kind,
        owner,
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
    publish_summary(step, &summary);
    Ok(CreateArtifactReply {
        summary,
        files: manifest,
        created: true,
    })
}

pub fn edit(
    step: &mut Step,
    blobs: &BlobStore,
    req: &EditArtifactRequest,
) -> Result<EditArtifactReply> {
    let summary = load_summary(step.tx(), req.artifact)?;
    let caller_is_sandboxed = step
        .index()
        .threads
        .get(&req.thread)
        .is_some_and(|t| t.summary.is_sandboxed);
    if caller_is_sandboxed && !summary.is_sandboxed {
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
    let prev = load_version(step.tx(), req.artifact, summary.latest_version)?;
    let prev_files = prev.files.clone();
    let mut next_manifest = prev.files;

    for del in &req.delete_files {
        let clean = validate_rel_path(del).map_err(bad)?;
        next_manifest.remove(&clean);
    }

    for (path, bytes) in &req.put_files {
        let clean = validate_rel_path(path).map_err(bad)?;
        let hash = blobs.put(&bytes.0)?;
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
        let raw = blobs
            .get(&existing_meta.hash)?
            .ok_or_else(|| bad(format!("blob missing for {clean}")))?;
        let text_content = String::from_utf8(raw)
            .map_err(|_| bad(format!("file {clean} is not valid UTF-8 text")))?;
        let edited = apply_file_edits(&text_content, &req.edits).map_err(bad)?;
        let hash = blobs.put(edited.as_bytes())?;
        next_manifest.insert(
            clean.clone(),
            ArtifactFileMeta {
                hash,
                mime: guess_mime(&clean).to_owned(),
                bytes: edited.len() as u64,
            },
        );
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

    let (mut state_rev, mut state_schema_version, mut state) = load_state(step.tx(), req.artifact)?;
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

    let now = step.now_ms();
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
            step.tx(),
            blobs,
            req.artifact,
            &summary,
            &prev_files,
            backup_note,
            now,
        )?
    } else {
        summary.latest_version
    };

    let checkpoint_hash = if req.save_checkpoint || state_changed {
        let bytes = validate_state_json(&state).map_err(bad)?;
        Some(blobs.put(&bytes)?)
    } else {
        None
    };

    if state_changed {
        state_rev += 1;
        let state_json = serde_json::to_string(&state).map_err(|e| bad(e.to_string()))?;
        step.tx()
            .execute(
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
            .map_err(StoreError::from)?;
    }

    let next_version = base_version + 1;
    step.tx()
        .execute(
            "INSERT INTO artifact_versions (
                 artifact_id, version, files_manifest_json, state_schema_version,
                 state_checkpoint_hash, note, created_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                req.artifact.to_string(),
                next_version.cast_signed(),
                json(&next_manifest),
                i64::from(state_schema_version),
                checkpoint_hash,
                req.note,
                now.cast_signed(),
            ],
        )
        .map_err(StoreError::from)?;

    let is_sandboxed = step
        .index()
        .threads
        .get(&req.thread)
        .is_some_and(|t| t.summary.is_sandboxed);

    step.tx()
        .execute(
            "UPDATE artifacts
             SET latest_version = ?2, state_schema_version = ?3, state_rev = ?4, updated_at_ms = ?5,
                 sandbox_tainted = sandbox_tainted | ?6, last_editor_thread = ?7
             WHERE id = ?1",
            params![
                req.artifact.to_string(),
                next_version.cast_signed(),
                i64::from(state_schema_version),
                state_rev.cast_signed(),
                now.cast_signed(),
                i64::from(is_sandboxed),
                req.thread.to_string(),
            ],
        )
        .map_err(StoreError::from)?;

    prune_old_versions(step.tx(), req.artifact)?;

    let updated = ArtifactSummary {
        latest_version: next_version,
        state_schema_version,
        state_rev,
        has_errors: false,
        is_sandboxed: summary.is_sandboxed || is_sandboxed,
        updated_at_ms: now,
        ..summary
    };
    publish_summary(step, &updated);
    emit_event(
        step,
        req.artifact,
        ArtifactEvent::VersionUpdated {
            summary: updated.clone(),
        },
    );
    if state_changed {
        emit_event(
            step,
            req.artifact,
            ArtifactEvent::StateUpdated {
                state_rev,
                state_schema_version,
                state,
            },
        );
    }
    Ok(EditArtifactReply {
        summary: updated,
        files: next_manifest,
    })
}

pub fn mutate_state(
    step: &mut Step,
    artifact: ArtifactId,
    mutation: &StateMutation,
    caller_thread: Option<ThreadId>,
) -> Result<StateMutationOutcome> {
    if mutation.operation_id.trim().is_empty() {
        return Err(bad("operation_id cannot be empty"));
    }
    let summary = load_summary(step.tx(), artifact)?;
    let caller_is_sandboxed = caller_thread.is_some_and(|thread| {
        step.index()
            .threads
            .get(&thread)
            .is_some_and(|t| t.summary.is_sandboxed)
    });
    if caller_is_sandboxed && !summary.is_sandboxed {
        return Err(bad("sandboxed thread cannot mutate an untainted artifact"));
    }
    if summary.archived_at_ms.is_some() {
        return Err(bad("archived artifact state cannot be mutated"));
    }

    let existing_receipt: Option<String> = step
        .tx()
        .query_row(
            "SELECT outcome_json FROM artifact_receipts
             WHERE artifact_id = ?1 AND operation_id = ?2",
            params![artifact.to_string(), mutation.operation_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(StoreError::from)?;
    if let Some(raw) = existing_receipt {
        let _: AppliedReceipt = parse(&raw)?;
        let (current_rev, current_schema, current_state) = load_state(step.tx(), artifact)?;
        return Ok(StateMutationOutcome::Applied {
            state_rev: current_rev,
            state_schema_version: current_schema,
            state: current_state,
        });
    }

    let (current_rev, current_schema, mut state) = load_state(step.tx(), artifact)?;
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
        return Ok(StateMutationOutcome::Conflict {
            current_state_rev: current_rev,
            current_content_version: summary.latest_version,
            current_state_schema_version: current_schema,
            state,
            reason,
        });
    }

    apply_state_ops(&mut state, &mutation.ops).map_err(bad)?;
    let next_rev = current_rev + 1;
    let state_json = serde_json::to_string(&state).map_err(|e| bad(e.to_string()))?;
    let now = step.now_ms();

    step.tx()
        .execute(
            "UPDATE artifact_state
             SET state_rev = ?2, state_json = ?3
             WHERE artifact_id = ?1",
            params![artifact.to_string(), next_rev.cast_signed(), state_json],
        )
        .map_err(StoreError::from)?;
    let taint_delta = i64::from(caller_thread.is_some_and(|thread| {
        step.index()
            .threads
            .get(&thread)
            .is_some_and(|t| t.summary.is_sandboxed)
    }));
    step.tx()
        .execute(
            "UPDATE artifacts
             SET state_rev = ?2, updated_at_ms = ?3, sandbox_tainted = sandbox_tainted | ?4
             WHERE id = ?1",
            params![
                artifact.to_string(),
                next_rev.cast_signed(),
                now.cast_signed(),
                taint_delta,
            ],
        )
        .map_err(StoreError::from)?;

    let outcome = StateMutationOutcome::Applied {
        state_rev: next_rev,
        state_schema_version: current_schema,
        state: state.clone(),
    };
    record_receipt(
        step.tx(),
        artifact,
        &mutation.operation_id,
        &AppliedReceipt {
            state_rev: next_rev,
            state_schema_version: current_schema,
        },
    )?;

    let updated = ArtifactSummary {
        state_rev: next_rev,
        is_sandboxed: summary.is_sandboxed || taint_delta != 0,
        updated_at_ms: now,
        ..summary
    };
    publish_summary(step, &updated);
    if taint_delta != 0 {
        step.change(move |state: &mut State| {
            state.invalidate_inspect(artifact, "sandbox taint changed");
        });
    }
    emit_event(
        step,
        artifact,
        ArtifactEvent::StateUpdated {
            state_rev: next_rev,
            state_schema_version: current_schema,
            state,
        },
    );
    Ok(outcome)
}

pub fn manage(
    step: &mut Step,
    blobs: &BlobStore,
    artifact: ArtifactId,
    action: &ManageArtifactAction,
    actor_thread: Option<ThreadId>,
) -> Result<ArtifactSummary> {
    let summary = load_summary(step.tx(), artifact)?;
    let now = step.now_ms();
    let sandbox_tainted = match actor_thread {
        Some(thread) => {
            let Some(listed) = step.index().threads.get(&thread) else {
                return Err(bad("unknown actor thread"));
            };
            listed.summary.is_sandboxed
        }
        None => false,
    };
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
            if summary.archived_at_ms.is_some() {
                return Err(bad("archived artifact cannot be moved"));
            }
            if summary.ownership_generation != *expected_generation {
                return Err(RpcError::new(
                    RpcErrorKind::MovedOn,
                    format!(
                        "artifact was already moved (expected generation {expected_generation}, current is {})",
                        summary.ownership_generation
                    ),
                )
                .into());
            }
            if *thread == summary.owner {
                return Ok(summary);
            }
            validate_move_target(step.index(), summary.owner, *thread)?;
            let target_sandboxed = step
                .index()
                .threads
                .get(thread)
                .is_some_and(|t| t.summary.is_sandboxed);
            let next_generation = summary.ownership_generation + 1;
            step.tx()
                .execute(
                    "UPDATE artifacts
                     SET owner_thread_id = ?2, ownership_generation = ?3,
                         sandbox_tainted = sandbox_tainted | ?4,
                         idempotency_key = NULL, updated_at_ms = ?5
                     WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        thread.to_string(),
                        next_generation.cast_signed(),
                        i64::from(target_sandboxed),
                        now.cast_signed(),
                    ],
                )
                .map_err(StoreError::from)?;
            let updated = ArtifactSummary {
                owner: *thread,
                ownership_generation: next_generation,
                is_sandboxed: summary.is_sandboxed || target_sandboxed,
                updated_at_ms: now,
                ..summary
            };
            publish_summary(step, &updated);
            step.change(move |state: &mut State| {
                state.invalidate_inspect(artifact, "artifact moved");
            });
            emit_event(
                step,
                artifact,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
            Ok(updated)
        }
        ManageArtifactAction::Archive => {
            let archived_at_ms = summary.archived_at_ms.unwrap_or(now);
            step.tx()
                .execute(
                    "UPDATE artifacts SET archived_at_ms = ?2, updated_at_ms = ?3 WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        archived_at_ms.cast_signed(),
                        now.cast_signed()
                    ],
                )
                .map_err(StoreError::from)?;
            let updated = ArtifactSummary {
                archived_at_ms: Some(archived_at_ms),
                updated_at_ms: now,
                ..summary
            };
            publish_summary(step, &updated);
            emit_event(
                step,
                artifact,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
            Ok(updated)
        }
        ManageArtifactAction::RestoreArchived => {
            step.tx()
                .execute(
                    "UPDATE artifacts SET archived_at_ms = NULL, updated_at_ms = ?2 WHERE id = ?1",
                    params![artifact.to_string(), now.cast_signed()],
                )
                .map_err(StoreError::from)?;
            let updated = ArtifactSummary {
                archived_at_ms: None,
                updated_at_ms: now,
                ..summary
            };
            publish_summary(step, &updated);
            emit_event(
                step,
                artifact,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
            Ok(updated)
        }
        ManageArtifactAction::Rename { name, icon } => {
            let clean = normalize_name(name).map_err(bad)?;
            let next_icon = match icon {
                Some(raw) => normalize_icon(raw.as_deref()).map_err(bad)?,
                None => summary.icon.clone(),
            };
            step.tx()
                .execute(
                    "UPDATE artifacts
                     SET name = ?2, icon = ?3, updated_at_ms = ?4,
                         sandbox_tainted = MAX(sandbox_tainted, ?5)
                     WHERE id = ?1",
                    params![
                        artifact.to_string(),
                        clean,
                        next_icon,
                        now.cast_signed(),
                        i64::from(sandbox_tainted)
                    ],
                )
                .map_err(StoreError::from)?;
            let updated = ArtifactSummary {
                name: clean,
                icon: next_icon,
                is_sandboxed: summary.is_sandboxed || sandbox_tainted,
                updated_at_ms: now,
                ..summary
            };
            publish_summary(step, &updated);
            emit_event(
                step,
                artifact,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
            Ok(updated)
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
            let target_ver = load_version(step.tx(), artifact, *version)?;
            for (path, meta) in &target_ver.files {
                if blobs.get(&meta.hash)?.is_none() {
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
            let (mut state_rev, mut state_schema_version) = load_state_meta(step.tx(), artifact)?;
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
                let raw = blobs
                    .get(hash)?
                    .ok_or_else(|| bad("state checkpoint blob is missing"))?;
                let state: Value = serde_json::from_slice(&raw).map_err(|e| bad(e.to_string()))?;
                validate_state_json(&state).map_err(bad)?;
                Some((hash.to_owned(), state))
            } else {
                None
            };
            let latest_ver = load_version(step.tx(), artifact, summary.latest_version)?;
            let base_version = if validated_checkpoint.is_some() {
                ensure_live_state_checkpoint(
                    step.tx(),
                    blobs,
                    artifact,
                    &summary,
                    &latest_ver.files,
                    "Before restore",
                    now,
                )?
            } else {
                summary.latest_version
            };
            if let Some((hash, state)) = validated_checkpoint {
                state_rev += 1;
                state_schema_version = target_ver.state_schema_version;
                let state_json = serde_json::to_string(&state).map_err(|e| bad(e.to_string()))?;
                step.tx()
                    .execute(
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
                    .map_err(StoreError::from)?;
                new_checkpoint_hash = Some(hash);
                restored_state = Some(state);
            }
            let next_version = base_version + 1;
            let note = Some(format!(
                "Restored {} from v{version}",
                if with_state { "checkpoint" } else { "content" }
            ));
            step.tx()
                .execute(
                    "INSERT INTO artifact_versions (
                         artifact_id, version, files_manifest_json, state_schema_version,
                         state_checkpoint_hash, note, created_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        artifact.to_string(),
                        next_version.cast_signed(),
                        json(&target_ver.files),
                        i64::from(state_schema_version),
                        new_checkpoint_hash,
                        note,
                        now.cast_signed(),
                    ],
                )
                .map_err(StoreError::from)?;
            step.tx()
                .execute(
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
                        now.cast_signed(),
                        i64::from(sandbox_tainted),
                    ],
                )
                .map_err(StoreError::from)?;
            prune_old_versions(step.tx(), artifact)?;
            let updated = ArtifactSummary {
                latest_version: next_version,
                state_schema_version,
                state_rev,
                has_errors: false,
                is_sandboxed: summary.is_sandboxed || sandbox_tainted,
                updated_at_ms: now,
                ..summary
            };
            publish_summary(step, &updated);
            emit_event(
                step,
                artifact,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
            if let Some(state) = restored_state {
                emit_event(
                    step,
                    artifact,
                    ArtifactEvent::StateUpdated {
                        state_rev,
                        state_schema_version,
                        state,
                    },
                );
            }
            Ok(updated)
        }
    }
}

pub fn delete(step: &mut Step, artifact: ArtifactId) -> Result<()> {
    let key = artifact.to_string();
    let changed = step
        .tx()
        .execute("DELETE FROM artifacts WHERE id = ?1", [&key])
        .map_err(StoreError::from)?;
    if changed == 0 {
        return Err(gone(NOT_FOUND));
    }
    for sql in [
        "DELETE FROM artifact_versions WHERE artifact_id = ?1",
        "DELETE FROM artifact_state WHERE artifact_id = ?1",
        "DELETE FROM artifact_receipts WHERE artifact_id = ?1",
        "DELETE FROM artifact_diagnostics WHERE artifact_id = ?1",
        "DELETE FROM artifact_extension_notes WHERE artifact_id = ?1",
    ] {
        step.tx().execute(sql, [&key]).map_err(StoreError::from)?;
    }
    step.edit(|state| {
        state.artifacts_pinned.remove(&artifact);
        Ok(())
    })?;
    step.show(News::Artifact {
        artifact,
        summary: None,
    });
    step.change(move |state: &mut State| {
        state.cleanup_deleted(artifact);
    });
    emit_event(step, artifact, ArtifactEvent::Deleted);
    Ok(())
}

fn validate_eligible_move_root(index: &Index, target: ThreadId) -> Result<()> {
    if root_of(index, target) != target {
        return Err(bad("artifacts can only be moved to a root thread or Space"));
    }
    if let Some(space_id) = space_for_owner(index, target) {
        if !index.spaces.get(&space_id).is_some_and(|s| !s.deleting) {
            return Err(bad("target Space is being deleted"));
        }
        if index
            .threads
            .get(&target)
            .is_some_and(|listed| listed.summary.archived.is_some() || listed.summary.has_expired())
        {
            return Err(bad("cannot move an artifact to an archived Space"));
        }
        return Ok(());
    }
    let Some(listed) = index.threads.get(&target) else {
        return Err(bad("target thread does not exist"));
    };
    if listed.target.space().is_some() {
        return Err(bad("target Space does not exist or is being deleted"));
    }
    if listed.summary.archived.is_some() || listed.summary.has_expired() {
        return Err(bad("cannot move an artifact to an archived thread"));
    }
    if listed.is_hidden_automation() {
        return Err(bad("cannot move an artifact to a hidden automation run"));
    }
    Ok(())
}

fn validate_move_target(index: &Index, current_owner: ThreadId, target: ThreadId) -> Result<()> {
    validate_eligible_move_root(index, target)?;
    let Some(from_target) = owner_target(index, root_of(index, current_owner)) else {
        return Err(bad("current artifact owner is unavailable"));
    };
    let Some(to_target) = owner_target(index, target) else {
        return Err(bad("target thread is unavailable"));
    };
    if !placement::shares_a_group(&index.state, from_target, to_target) {
        return Err(bad("cannot move an artifact across groups"));
    }
    Ok(())
}

pub fn affected_for_delete(
    index: &Index,
    deleting_threads: &BTreeSet<ThreadId>,
) -> Vec<ArtifactSummary> {
    let mut out: Vec<ArtifactSummary> = index
        .artifacts
        .values()
        .filter(|summary| {
            deleting_threads.contains(&summary.owner)
                && deleting_threads.contains(&root_of(index, summary.owner))
        })
        .cloned()
        .collect();
    out.sort_by_key(|a| a.id);
    out
}

pub fn validate_move_target_for_delete(
    index: &Index,
    affected: &[ArtifactSummary],
    deleting_threads: &BTreeSet<ThreadId>,
    target: ThreadId,
) -> Result<()> {
    if deleting_threads.contains(&target) {
        return Err(bad(
            "cannot move artifacts to a thread that is being deleted",
        ));
    }
    validate_eligible_move_root(index, target)?;
    let Some(to_target) = owner_target(index, target) else {
        return Err(bad("target thread is unavailable"));
    };
    for summary in affected {
        let Some(from_target) = owner_target(index, summary.owner) else {
            return Err(bad("cannot verify group compatibility for artifact"));
        };
        if !placement::shares_a_group(&index.state, from_target, to_target) {
            return Err(bad("cannot move artifacts across groups"));
        }
    }
    Ok(())
}

pub fn apply_delete_disposition(
    step: &mut Step,
    deleting_threads: &BTreeSet<ThreadId>,
    disposition: &ArtifactDisposition,
    expected_artifacts: &BTreeSet<ArtifactId>,
) -> Result<()> {
    let affected = load_affected_in_tx(step, deleting_threads)?;
    if affected.iter().any(|a| !expected_artifacts.contains(&a.id)) {
        return Err(RpcError::new(
            RpcErrorKind::MovedOn,
            "another artifact was added since you looked",
        )
        .into());
    }
    match disposition {
        ArtifactDisposition::Delete => {
            for summary in affected {
                delete(step, summary.id)?;
            }
        }
        ArtifactDisposition::Move { target } => {
            validate_move_target_for_delete(step.index(), &affected, deleting_threads, *target)?;
            for summary in affected {
                move_owner_unchecked(step, summary, *target)?;
            }
        }
    }
    Ok(())
}

fn load_affected_in_tx(
    step: &Step,
    deleting_threads: &BTreeSet<ThreadId>,
) -> Result<Vec<ArtifactSummary>> {
    let mut ids = Vec::new();
    {
        let mut query = step
            .tx()
            .prepare("SELECT id, owner_thread_id FROM artifacts")
            .map_err(StoreError::from)?;
        let mut rows = query.query([]).map_err(StoreError::from)?;
        while let Some(row) = rows.next().map_err(StoreError::from)? {
            let aid_str: String = row.get(0).map_err(StoreError::from)?;
            let owner_str: String = row.get(1).map_err(StoreError::from)?;
            let (Ok(aid), Ok(owner)) =
                (aid_str.parse::<ArtifactId>(), owner_str.parse::<ThreadId>())
            else {
                continue;
            };
            if deleting_threads.contains(&owner)
                && deleting_threads.contains(&root_of(step.index(), owner))
            {
                ids.push(aid);
            }
        }
    }
    ids.sort();
    let mut out = Vec::with_capacity(ids.len());
    for aid in ids {
        out.push(load_summary(step.tx(), aid)?);
    }
    Ok(out)
}

fn move_owner_unchecked(
    step: &mut Step,
    summary: ArtifactSummary,
    target: ThreadId,
) -> Result<ArtifactSummary> {
    if summary.owner == target {
        return Ok(summary);
    }
    let now = step.now_ms();
    let target_sandboxed = step
        .index()
        .threads
        .get(&target)
        .is_some_and(|t| t.summary.is_sandboxed);
    let next_generation = summary.ownership_generation + 1;
    let artifact = summary.id;
    step.tx()
        .execute(
            "UPDATE artifacts
             SET owner_thread_id = ?2, ownership_generation = ?3,
                 sandbox_tainted = sandbox_tainted | ?4,
                 idempotency_key = NULL, updated_at_ms = ?5
             WHERE id = ?1",
            params![
                artifact.to_string(),
                target.to_string(),
                next_generation.cast_signed(),
                i64::from(target_sandboxed),
                now.cast_signed(),
            ],
        )
        .map_err(StoreError::from)?;
    let updated = ArtifactSummary {
        owner: target,
        ownership_generation: next_generation,
        is_sandboxed: summary.is_sandboxed || target_sandboxed,
        updated_at_ms: now,
        ..summary
    };
    publish_summary(step, &updated);
    step.change(move |state: &mut State| {
        state.invalidate_inspect(artifact, "artifact moved");
    });
    emit_event(
        step,
        artifact,
        ArtifactEvent::VersionUpdated {
            summary: updated.clone(),
        },
    );
    Ok(updated)
}

pub fn rehome_for_thread(step: &mut Step, from_thread: ThreadId, to_root: ThreadId) -> Result<()> {
    if from_thread == to_root {
        return Ok(());
    }
    let mut query = step
        .tx()
        .prepare("SELECT id FROM artifacts WHERE owner_thread_id = ?1")
        .map_err(StoreError::from)?;
    let ids: Vec<ArtifactId> = query
        .query_map([from_thread.to_string()], |row| row.get::<_, String>(0))
        .map_err(StoreError::from)?
        .filter_map(|res| res.ok().and_then(|s| s.parse().ok()))
        .collect();
    drop(query);
    for aid in ids {
        let summary = load_summary(step.tx(), aid)?;
        move_owner_unchecked(step, summary, to_root)?;
    }
    Ok(())
}

pub fn delete_for_thread(step: &mut Step, thread: ThreadId) -> Result<()> {
    let mut query = step
        .tx()
        .prepare("SELECT id FROM artifacts WHERE owner_thread_id = ?1")
        .map_err(StoreError::from)?;
    let ids: Vec<ArtifactId> = query
        .query_map([thread.to_string()], |row| row.get::<_, String>(0))
        .map_err(StoreError::from)?
        .filter_map(|res| res.ok().and_then(|s| s.parse().ok()))
        .collect();
    drop(query);
    for artifact in ids {
        delete(step, artifact)?;
    }
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<()> {
    if !step.has_unread_extensions() {
        delete_extension_notes_for_missing(step)?;
    }
    let live: BTreeSet<ArtifactId> = step.index().artifacts.keys().copied().collect();
    let stale_pins: Vec<ArtifactId> = step
        .settings()
        .artifacts_pinned
        .keys()
        .filter(|id| !live.contains(id))
        .copied()
        .collect();
    if !stale_pins.is_empty() {
        step.edit(|state| {
            for id in stale_pins {
                state.artifacts_pinned.remove(&id);
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn verify_owner_exists(step: &Step, owner: ThreadId) -> Result<()> {
    let exists =
        space_for_owner(step.index(), owner).is_some() || step.index().threads.contains_key(&owner);
    if !exists {
        return Err(bad("artifact owner thread does not exist"));
    }
    Ok(())
}

pub fn load_routing_meta(
    db: &Connection,
    artifact: ArtifactId,
) -> Result<(ArtifactSummary, bool, Option<ThreadId>)> {
    let summary = load_summary(db, artifact)?;
    let owner = summary.owner;
    let tainted = summary.is_sandboxed;
    Ok((summary, tainted, Some(owner)))
}

pub struct RecordedDiagnostic {
    pub summary: ArtifactSummary,
    pub diagnostic: ArtifactDiagnostic,
    pub sandbox_tainted: bool,
    pub target_thread: Option<ThreadId>,
}

pub fn report_diagnostic(
    step: &mut Step,
    artifact: ArtifactId,
    version: u64,
    message: &str,
    source: Option<String>,
    line: Option<u32>,
) -> Result<Option<RecordedDiagnostic>> {
    let (summary, sandbox_tainted, target_thread) = load_routing_meta(step.tx(), artifact)?;
    if version != summary.latest_version {
        return Ok(None);
    }
    let truncated = sanitize_diagnostic_text(message, MAX_DIAGNOSTIC_MESSAGE_BYTES);
    let clean_source = source
        .map(|s| sanitize_diagnostic_text(&s, MAX_DIAGNOSTIC_SOURCE_BYTES))
        .filter(|s| !s.is_empty());
    let now = step.now_ms();
    step.tx()
        .execute(
            "INSERT INTO artifact_diagnostics (artifact_id, version, message, source, line, at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                artifact.to_string(),
                version.cast_signed(),
                truncated,
                clean_source,
                line.map(i64::from),
                now.cast_signed(),
            ],
        )
        .map_err(StoreError::from)?;

    step.tx()
        .execute(
            "DELETE FROM artifact_diagnostics
             WHERE artifact_id = ?1
               AND seq NOT IN (
                   SELECT seq FROM artifact_diagnostics
                   WHERE artifact_id = ?1
                   ORDER BY seq DESC
                   LIMIT ?2
               )",
            params![artifact.to_string(), MAX_DIAGNOSTICS_PER_ARTIFACT as i64],
        )
        .map_err(StoreError::from)?;

    let diagnostic = ArtifactDiagnostic {
        version,
        message: truncated,
        source: clean_source,
        line,
        at_ms: now,
    };
    let updated = if !summary.has_errors {
        let updated = ArtifactSummary {
            has_errors: true,
            ..summary
        };
        publish_summary(step, &updated);
        updated
    } else {
        summary
    };
    emit_event(
        step,
        artifact,
        ArtifactEvent::Diagnostic {
            diagnostic: diagnostic.clone(),
        },
    );
    Ok(Some(RecordedDiagnostic {
        summary: updated,
        diagnostic,
        sandbox_tainted,
        target_thread,
    }))
}

pub fn list_versions(db: &Connection, artifact: ArtifactId) -> Result<Vec<ArtifactVersion>> {
    let _ = load_summary(db, artifact)?;
    let mut query = db
        .prepare(
            "SELECT version, files_manifest_json, state_schema_version,
                    state_checkpoint_hash, note, created_at_ms
             FROM artifact_versions
             WHERE artifact_id = ?1
             ORDER BY version DESC",
        )
        .map_err(StoreError::from)?;
    let mut rows = query
        .query([artifact.to_string()])
        .map_err(StoreError::from)?;
    let mut versions = Vec::new();
    while let Some(row) = rows.next().map_err(StoreError::from)? {
        let ver: i64 = row.get(0).map_err(StoreError::from)?;
        let manifest_json: String = row.get(1).map_err(StoreError::from)?;
        let schema: i64 = row.get(2).map_err(StoreError::from)?;
        let checkpoint_hash: Option<String> = row.get(3).map_err(StoreError::from)?;
        let note: Option<String> = row.get(4).map_err(StoreError::from)?;
        let created_at_ms: i64 = row.get(5).map_err(StoreError::from)?;
        let files: ArtifactManifest = parse(&manifest_json)?;
        versions.push(ArtifactVersion {
            version: ver.cast_unsigned(),
            files,
            state_schema_version: schema as u32,
            state_checkpoint_hash: checkpoint_hash,
            note,
            created_at_ms: created_at_ms.cast_unsigned(),
        });
    }
    Ok(versions)
}

pub fn read_for_client(
    db: &Connection,
    blobs: &BlobStore,
    artifact: ArtifactId,
    version: Option<u64>,
    known_state_rev: Option<u64>,
    known_hashes: &BTreeSet<String>,
) -> Result<ReadArtifactReply> {
    let summary = load_summary(db, artifact)?;
    let target_version = version.unwrap_or(summary.latest_version);
    let version_info = load_version(db, artifact, target_version)?;
    let is_historical = version.is_some() && target_version != summary.latest_version;
    let checkpoint_state = if is_historical {
        match version_info.state_checkpoint_hash.as_deref() {
            Some(hash) => match blobs.get(hash)? {
                Some(raw) => serde_json::from_slice::<Value>(&raw).ok(),
                None => None,
            },
            None => None,
        }
    } else {
        None
    };
    let (state_rev, _, state) = load_state(db, artifact)?;
    let state = (known_state_rev != Some(state_rev)).then_some(state);
    let diagnostics = load_diagnostics(db, artifact, target_version)?;
    let mut missing = BTreeMap::new();
    for (path, meta) in &version_info.files {
        if known_hashes.contains(&meta.hash) || missing.contains_key(&meta.hash) {
            continue;
        }
        let raw = blobs
            .get(&meta.hash)?
            .ok_or_else(|| bad(format!("artifact blob missing for {path}")))?;
        missing.insert(meta.hash.clone(), Bytes(raw));
    }
    Ok(ReadArtifactReply {
        summary,
        version: version_info,
        state,
        checkpoint_state,
        blobs: missing,
        diagnostics,
    })
}

pub fn referenced_blobs(db: &Connection) -> Stored<BTreeSet<String>> {
    let mut query =
        db.prepare("SELECT files_manifest_json, state_checkpoint_hash FROM artifact_versions")?;
    let mut rows = query.query([])?;
    let mut hashes = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let manifest_json = text(row, 0)?;
        let manifest: ArtifactManifest = parse(&manifest_json)?;
        for meta in manifest.values() {
            hashes.insert(meta.hash.clone());
        }
        let checkpoint: Option<String> = row.get(1)?;
        if let Some(hash) = checkpoint {
            hashes.insert(hash);
        }
    }
    Ok(hashes)
}

pub fn pack_transfer_blobs(db_path: &Path, blobs: &BlobStore) -> Result<()> {
    let _gc = blobs.hold_gc();
    let conn = Connection::open(db_path).map_err(StoreError::from)?;
    let hashes = referenced_blobs(&conn)?;
    if hashes.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction().map_err(StoreError::from)?;
    tx.execute(
        "CREATE TABLE IF NOT EXISTS artifact_transfer_blobs (
             hash TEXT PRIMARY KEY,
             gzip_bytes BLOB NOT NULL
         ) STRICT, WITHOUT ROWID",
        [],
    )
    .map_err(StoreError::from)?;
    {
        let mut insert = tx
            .prepare(
                "INSERT OR REPLACE INTO artifact_transfer_blobs (hash, gzip_bytes)
                 VALUES (?1, ?2)",
            )
            .map_err(StoreError::from)?;
        for hash in hashes {
            match blobs.get_compressed(&hash) {
                Ok(Some(compressed)) => {
                    insert
                        .execute(params![hash, compressed])
                        .map_err(StoreError::from)?;
                }
                Ok(None) => {
                    tracing::warn!(%hash, "skipping missing artifact blob during gateway transfer");
                }
                Err(error) => {
                    return Err(error.into());
                }
            }
        }
    }
    tx.commit().map_err(StoreError::from)?;
    meh_daemon_common::private::bring_to_disk(db_path).map_err(StoreError::from)?;
    Ok(())
}

pub fn unpack_transfer_blobs(tx: &Connection, blobs: &BlobStore) -> Result<()> {
    let mut held_gc = None;
    for table in ["artifact_transfer_blobs", "living_artifact_transfer_blobs"] {
        let has_table: bool = tx
            .query_row(
                "SELECT EXISTS (
                     SELECT 1 FROM sqlite_schema
                     WHERE type = 'table' AND name = ?1
                 )",
                [table],
                |row| row.get(0),
            )
            .map_err(StoreError::from)?;
        if !has_table {
            continue;
        }
        if held_gc.is_none() {
            held_gc = Some(blobs.hold_gc());
        }
        {
            let mut query = tx
                .prepare(&format!("SELECT hash, gzip_bytes FROM {table}"))
                .map_err(StoreError::from)?;
            let mut rows = query.query([]).map_err(StoreError::from)?;
            while let Some(row) = rows.next().map_err(StoreError::from)? {
                let hash: String = row.get(0).map_err(StoreError::from)?;
                let compressed: Vec<u8> = row.get(1).map_err(StoreError::from)?;
                blobs.put_compressed(&hash, &compressed)?;
            }
        }
        tx.execute(&format!("DROP TABLE {table}"), [])
            .map_err(StoreError::from)?;
    }
    Ok(())
}

fn ensure_live_state_checkpoint(
    db: &Connection,
    blobs: &BlobStore,
    artifact: ArtifactId,
    summary: &ArtifactSummary,
    current_manifest: &ArtifactManifest,
    backup_note: &str,
    now_ms: u64,
) -> Result<u64> {
    let row: Option<(i64, String)> = db
        .query_row(
            "SELECT state_schema_version, state_json
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(StoreError::from)?;
    let Some((live_schema, raw_json)) = row else {
        return Ok(summary.latest_version);
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_json) else {
        return Ok(summary.latest_version);
    };
    let Ok(canonical_bytes) = validate_state_json(&parsed) else {
        return Ok(summary.latest_version);
    };
    let hash = blobs.put(&canonical_bytes)?;
    let latest_ver = load_version(db, artifact, summary.latest_version)?;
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
        .map_err(StoreError::from)?;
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
            json(current_manifest),
            live_schema,
            hash,
            backup_note,
            now_ms.cast_signed(),
        ],
    )
    .map_err(StoreError::from)?;
    Ok(backup_version)
}

fn load_state_meta(db: &Connection, artifact: ArtifactId) -> Result<(u64, u32)> {
    let row = db
        .query_row(
            "SELECT state_rev, state_schema_version
             FROM artifact_state WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| {
                let rev: i64 = row.get(0)?;
                let schema: i64 = row.get(1)?;
                Ok((rev, schema))
            },
        )
        .optional()
        .map_err(StoreError::from)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    Ok((row.0.cast_unsigned(), row.1 as u32))
}

fn record_receipt(
    db: &Connection,
    artifact: ArtifactId,
    operation_id: &str,
    receipt: &AppliedReceipt,
) -> Result<()> {
    let next_seq: i64 = db
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM artifact_receipts WHERE artifact_id = ?1",
            [artifact.to_string()],
            |row| row.get(0),
        )
        .map_err(StoreError::from)?;
    db.execute(
        "INSERT OR REPLACE INTO artifact_receipts (artifact_id, operation_id, seq, outcome_json)
         VALUES (?1, ?2, ?3, ?4)",
        params![artifact.to_string(), operation_id, next_seq, json(receipt)],
    )
    .map_err(StoreError::from)?;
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
    .map_err(StoreError::from)?;
    Ok(())
}

fn prune_old_versions(db: &Connection, artifact: ArtifactId) -> Result<()> {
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
            RETAINED_CHECKPOINTS as i64
        ],
    )
    .map_err(StoreError::from)?;
    Ok(())
}

fn publish_summary(step: &mut Step, summary: &ArtifactSummary) {
    step.show(News::Artifact {
        artifact: summary.id,
        summary: Some(Box::new(summary.clone())),
    });
}

fn emit_event(step: &mut Step, artifact: ArtifactId, event: ArtifactEvent) {
    step.change(move |state: &mut State| {
        state.publish_event(artifact, event);
    });
}
