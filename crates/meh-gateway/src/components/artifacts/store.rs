use super::State;
use crate::{
    Result, Step, StoreError,
    base::db::{Stored, id, json, parse, text},
    shared::devices::took_the_place_of,
};
use meh_link::{
    api::{
        Artifacts, Index, News, WorkerInfo,
        artifacts::{ArtifactEvent, owner_target, root_of, space_for_owner},
    },
    placement,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactKind, ArtifactSummary, MAX_DIAGNOSTIC_MESSAGE_BYTES,
        MAX_DIAGNOSTIC_SOURCE_BYTES, MAX_DIAGNOSTICS_PER_ARTIFACT, sanitize_diagnostic_text,
    },
    id::{ArtifactId, DeviceId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::BTreeSet;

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

const NOT_FOUND: &str = "artifact not found";

pub(super) fn bad(msg: impl Into<String>) -> crate::GatewayError {
    RpcError::from(msg.into()).into()
}

pub(super) fn gone(msg: impl Into<String>) -> crate::GatewayError {
    RpcError::new(RpcErrorKind::Gone, msg).into()
}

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

pub fn all(db: &Connection) -> Stored<Artifacts> {
    let mut query = db.prepare(
        "SELECT id, kind, owner_thread_id, owner_device_id, ownership_generation, name, icon,
                latest_version, state_schema_version, state_rev, created_at_ms, updated_at_ms,
                archived_at_ms,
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
            let owner_device: DeviceId = id(&text(row, 3)?)?;
            let ownership_generation = row.get::<_, i64>(4)?.cast_unsigned();
            let archived: Option<i64> = row.get(12)?;
            let is_sandboxed: i64 = row.get(14)?;
            let summary = ArtifactSummary {
                id: artifact_id,
                kind,
                owner,
                owner_device: Some(owner_device),
                ownership_generation,
                name: text(row, 5)?,
                icon: row.get(6)?,
                latest_version: row.get::<_, i64>(7)?.cast_unsigned(),
                state_schema_version: row.get::<_, i64>(8)? as u32,
                state_rev: row.get::<_, i64>(9)?.cast_unsigned(),
                has_errors: row.get(13)?,
                is_sandboxed: is_sandboxed != 0,
                created_at_ms: row.get::<_, i64>(10)?.cast_unsigned(),
                updated_at_ms: row.get::<_, i64>(11)?.cast_unsigned(),
                archived_at_ms: archived.map(i64::cast_unsigned),
            };
            Ok((artifact_id, summary))
        };
        match read() {
            Ok((artifact_id, summary)) => drop(found.insert(artifact_id, summary)),
            Err(error) => {
                meh_telemetry::report!(error, "left an artifact alone that can't be read")
            }
        }
    }
    Ok(found)
}

pub fn load_summary_with_device(
    db: &Connection,
    artifact: ArtifactId,
) -> Result<(ArtifactSummary, DeviceId)> {
    let mut query = db
        .prepare(
            "SELECT id, kind, owner_thread_id, owner_device_id, ownership_generation, name, icon,
                    latest_version, state_schema_version, state_rev, created_at_ms, updated_at_ms,
                    archived_at_ms,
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
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
                row.get::<_, i64>(10)?,
                row.get::<_, i64>(11)?,
                row.get::<_, Option<i64>>(12)?,
                row.get::<_, bool>(13)?,
                row.get::<_, i64>(14)? != 0,
            ))
        })
        .optional()
        .map_err(StoreError::from)?
        .ok_or_else(|| gone(NOT_FOUND))?;
    let artifact_id: ArtifactId = id(&row.0)?;
    let kind: ArtifactKind = parse(&format!("\"{}\"", row.1))?;
    let owner: ThreadId = id(&row.2)?;
    let owner_device: DeviceId = id(&row.3)?;
    let summary = ArtifactSummary {
        id: artifact_id,
        kind,
        owner,
        owner_device: Some(owner_device),
        ownership_generation: row.4.cast_unsigned(),
        name: row.5,
        icon: row.6,
        latest_version: row.7.cast_unsigned(),
        state_schema_version: row.8 as u32,
        state_rev: row.9.cast_unsigned(),
        has_errors: row.13,
        is_sandboxed: row.14,
        created_at_ms: row.10.cast_unsigned(),
        updated_at_ms: row.11.cast_unsigned(),
        archived_at_ms: row.12.map(i64::cast_unsigned),
    };
    Ok((summary, owner_device))
}

pub fn load_summary(db: &Connection, artifact: ArtifactId) -> Result<ArtifactSummary> {
    load_summary_with_device(db, artifact).map(|(summary, _)| summary)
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

pub fn has_diagnostics_for_version(
    db: &Connection,
    artifact: ArtifactId,
    version: u64,
) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM artifact_diagnostics
             WHERE artifact_id = ?1 AND version = ?2
         )",
        params![artifact.to_string(), version.cast_signed()],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
    .map_err(Into::into)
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

fn is_deletion_queued(db: &Connection, artifact: ArtifactId) -> Result<bool> {
    let exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM artifact_deletions WHERE artifact_id = ?1)",
            [artifact.to_string()],
            |row| row.get(0),
        )
        .map_err(StoreError::from)?;
    Ok(exists)
}

fn is_stale_update(current: &ArtifactSummary, incoming: &ArtifactSummary) -> bool {
    if incoming.ownership_generation < current.ownership_generation {
        return true;
    }
    if incoming.ownership_generation > current.ownership_generation {
        return false;
    }
    if incoming.latest_version < current.latest_version {
        return true;
    }
    if incoming.latest_version > current.latest_version {
        return false;
    }
    if incoming.state_rev < current.state_rev {
        return true;
    }
    if incoming.state_rev > current.state_rev {
        return false;
    }
    incoming.updated_at_ms < current.updated_at_ms
}

pub fn with_indexed_owner(current: &ArtifactSummary, reported: ArtifactSummary) -> ArtifactSummary {
    if reported.ownership_generation > current.ownership_generation {
        return reported;
    }
    ArtifactSummary {
        owner: current.owner,
        is_sandboxed: current.is_sandboxed || reported.is_sandboxed,
        ..reported
    }
}

pub fn insert_new_index(
    step: &mut Step,
    summary: &ArtifactSummary,
    owner_device: DeviceId,
    created_by: Option<ThreadId>,
    last_editor_thread: Option<ThreadId>,
) -> Result<Option<ArtifactSummary>> {
    if is_deletion_queued(step.tx(), summary.id)? {
        return Ok(None);
    }
    let owner_alive = step.index().threads.contains_key(&summary.owner)
        || space_for_owner(step.index(), summary.owner)
            .and_then(|sid| step.index().spaces.get(&sid))
            .is_some_and(|s| !s.deleting);
    if !owner_alive {
        return Ok(None);
    }
    let summary = match load_summary_with_device(step.tx(), summary.id) {
        Ok((current, existing_device))
            if existing_device != owner_device || is_stale_update(&current, summary) =>
        {
            return Ok(Some(current));
        }
        Ok((current, _)) => with_indexed_owner(&current, summary.clone()),
        Err(_) => summary.clone(),
    };
    let saved = write_index_row(step, summary, owner_device, created_by, last_editor_thread)?;
    Ok(Some(saved))
}

pub fn update_existing_index(
    step: &mut Step,
    summary: &ArtifactSummary,
    owner_device: DeviceId,
    last_editor_thread: Option<ThreadId>,
) -> Result<Option<ArtifactSummary>> {
    if is_deletion_queued(step.tx(), summary.id)? {
        return Ok(None);
    }
    let Ok((current, existing_device)) = load_summary_with_device(step.tx(), summary.id) else {
        return Ok(None);
    };
    if existing_device != owner_device || is_stale_update(&current, summary) {
        return Ok(None);
    }
    let summary = with_indexed_owner(&current, summary.clone());
    let saved = write_index_row(step, summary, owner_device, None, last_editor_thread)?;
    Ok(Some(saved))
}

fn write_index_row(
    step: &mut Step,
    summary: ArtifactSummary,
    owner_device: DeviceId,
    created_by: Option<ThreadId>,
    last_editor_thread: Option<ThreadId>,
) -> Result<ArtifactSummary> {
    let kind_str = match summary.kind {
        ArtifactKind::Widget => "widget",
    };
    let has_errors = has_diagnostics_for_version(step.tx(), summary.id, summary.latest_version)?;
    let normalized = ArtifactSummary {
        owner_device: Some(owner_device),
        has_errors,
        ..summary
    };
    step.tx()
        .execute(
            "INSERT INTO artifacts (
                 id, kind, owner_thread_id, owner_device_id, ownership_generation, name, icon,
                 latest_version, state_schema_version, state_rev, created_by,
                 created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT (id) DO UPDATE SET
                 owner_thread_id = excluded.owner_thread_id,
                 owner_device_id = excluded.owner_device_id,
                 ownership_generation = excluded.ownership_generation,
                 name = excluded.name,
                 icon = excluded.icon,
                 latest_version = excluded.latest_version,
                 state_schema_version = excluded.state_schema_version,
                 state_rev = excluded.state_rev,
                 updated_at_ms = excluded.updated_at_ms,
                 archived_at_ms = excluded.archived_at_ms,
                 sandbox_tainted = MAX(artifacts.sandbox_tainted, excluded.sandbox_tainted),
                 last_editor_thread = COALESCE(excluded.last_editor_thread, artifacts.last_editor_thread)",
            params![
                normalized.id.to_string(),
                kind_str,
                normalized.owner.to_string(),
                owner_device.to_string(),
                normalized.ownership_generation.cast_signed(),
                normalized.name,
                normalized.icon,
                normalized.latest_version.cast_signed(),
                i64::from(normalized.state_schema_version),
                normalized.state_rev.cast_signed(),
                created_by.map(|t| t.to_string()),
                normalized.created_at_ms.cast_signed(),
                normalized.updated_at_ms.cast_signed(),
                normalized.archived_at_ms.map(u64::cast_signed),
                i64::from(normalized.is_sandboxed),
                last_editor_thread.map(|t| t.to_string()),
            ],
        )
        .map_err(StoreError::from)?;
    let saved = load_summary(step.tx(), normalized.id)?;
    publish_summary(step, &saved);
    Ok(saved)
}

pub fn delete(step: &mut Step, artifact: ArtifactId) -> Result<Option<DeviceId>> {
    let (_summary, owner_device) = load_summary_with_device(step.tx(), artifact)?;
    let key = artifact.to_string();
    step.tx()
        .execute("DELETE FROM artifacts WHERE id = ?1", [&key])
        .map_err(StoreError::from)?;
    for sql in [
        "DELETE FROM artifact_diagnostics WHERE artifact_id = ?1",
        "DELETE FROM artifact_extension_notes WHERE artifact_id = ?1",
    ] {
        step.tx().execute(sql, [&key]).map_err(StoreError::from)?;
    }
    let queued_device = queue_deletion(step, artifact, owner_device)?;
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
        state.publish_local_event(artifact, ArtifactEvent::Deleted);
    });
    Ok(queued_device)
}

pub fn queue_deletion(
    step: &mut Step,
    artifact: ArtifactId,
    owner_device: DeviceId,
) -> Result<Option<DeviceId>> {
    if !step.settings().devices.contains_key(&owner_device) {
        return Ok(None);
    }
    step.tx()
        .execute(
            "INSERT INTO artifact_deletions (artifact_id, owner_device_id)
             VALUES (?1, ?2)
             ON CONFLICT (artifact_id) DO UPDATE SET owner_device_id = excluded.owner_device_id",
            params![artifact.to_string(), owner_device.to_string()],
        )
        .map_err(StoreError::from)?;
    Ok(Some(owner_device))
}

pub fn deletions_on(db: &Connection, owner: DeviceId) -> Stored<BTreeSet<ArtifactId>> {
    let mut query =
        db.prepare("SELECT artifact_id FROM artifact_deletions WHERE owner_device_id = ?1")?;
    let mut rows = query.query([owner.to_string()])?;
    let mut out = BTreeSet::new();
    while let Some(row) = rows.next()? {
        if let Ok(aid) = id::<ArtifactId>(&text(row, 0)?) {
            out.insert(aid);
        }
    }
    Ok(out)
}

pub fn finish_deletion(step: &mut Step, artifact: ArtifactId) -> Result<()> {
    step.tx()
        .execute(
            "DELETE FROM artifact_deletions WHERE artifact_id = ?1",
            [artifact.to_string()],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn forget_deletions(step: &mut Step, owner: DeviceId) -> Result<()> {
    step.tx()
        .execute(
            "DELETE FROM artifact_deletions WHERE owner_device_id = ?1",
            [owner.to_string()],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let live_space_threads: BTreeSet<ThreadId> = step
        .index()
        .spaces
        .values()
        .filter(|s| !s.deleting)
        .map(|s| s.thread_id)
        .collect();
    for device in gone {
        let mut query = step
            .tx()
            .prepare("SELECT id, owner_thread_id FROM artifacts WHERE owner_device_id = ?1")
            .map_err(StoreError::from)?;
        let orphans: Vec<ArtifactId> = query
            .query_map([device.to_string()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(StoreError::from)?
            .filter_map(|r| {
                let (aid, owner) = r.ok()?;
                let aid: ArtifactId = aid.parse().ok()?;
                let owner: ThreadId = owner.parse().ok()?;
                (!live_space_threads.contains(&owner)).then_some(aid)
            })
            .collect();
        drop(query);
        for aid in orphans {
            let _ = delete(step, aid)?;
        }
        forget_deletions(step, *device)?;
    }
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    step.tx()
        .execute(
            "UPDATE artifact_deletions SET owner_device_id = ?2 WHERE owner_device_id = ?1",
            params![old.to_string(), new.to_string()],
        )
        .map_err(StoreError::from)?;

    let new_has = step
        .index()
        .workers
        .get(&new)
        .filter(|info| info.artifacts.is_supported)
        .map(|info| info.artifacts.ids.clone())
        .unwrap_or_default();

    let mut query = step
        .tx()
        .prepare("SELECT id, owner_device_id FROM artifacts WHERE owner_device_id = ?1")
        .map_err(StoreError::from)?;
    let ids: Vec<ArtifactId> = query
        .query_map([old.to_string()], |row| row.get::<_, String>(0))
        .map_err(StoreError::from)?
        .filter_map(|r| r.ok().and_then(|s| s.parse().ok()))
        .collect();
    drop(query);

    for artifact in ids {
        if !new_has.contains(&artifact) {
            continue;
        }
        step.tx()
            .execute(
                "UPDATE artifacts SET owner_device_id = ?2 WHERE id = ?1",
                params![artifact.to_string(), new.to_string()],
            )
            .map_err(StoreError::from)?;
        let updated = load_summary(step.tx(), artifact)?;
        publish_summary(step, &updated);
        step.change(move |st: &mut State| {
            st.publish_resnapshot(artifact);
        });
    }
    Ok(())
}

pub fn heard(step: &mut Step, worker: DeviceId, info: &WorkerInfo) -> Result<()> {
    if !info.artifacts.is_supported || info.is_getting_ready {
        return Ok(());
    }
    if info.artifacts.ids.is_empty() && info.artifacts.summaries.is_empty() {
        return Ok(());
    }
    let mut query = step
        .tx()
        .prepare("SELECT id, owner_device_id FROM artifacts")
        .map_err(StoreError::from)?;
    let rows: Vec<(ArtifactId, DeviceId)> = query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(StoreError::from)?
        .filter_map(|r| {
            let (aid, dev) = r.ok()?;
            Some((aid.parse().ok()?, dev.parse().ok()?))
        })
        .collect();
    drop(query);

    for (artifact, current_owner) in rows {
        let mut effective_owner = current_owner;
        if current_owner != worker
            && info.artifacts.ids.contains(&artifact)
            && took_the_place_of(step, worker, current_owner)?
        {
            step.tx()
                .execute(
                    "UPDATE artifacts SET owner_device_id = ?2 WHERE id = ?1",
                    params![artifact.to_string(), worker.to_string()],
                )
                .map_err(StoreError::from)?;
            let updated = load_summary(step.tx(), artifact)?;
            publish_summary(step, &updated);
            step.change(move |st: &mut State| {
                st.publish_resnapshot(artifact);
            });
            effective_owner = worker;
        }
        if effective_owner == worker
            && let Some(reported) = info.artifacts.summaries.get(&artifact)
            && let Ok((existing, _)) = load_summary_with_device(step.tx(), artifact)
        {
            let advanced = reported.ownership_generation > existing.ownership_generation
                || (reported.ownership_generation == existing.ownership_generation
                    && (reported.latest_version > existing.latest_version
                        || (reported.latest_version == existing.latest_version
                            && (reported.state_rev > existing.state_rev
                                || (reported.state_rev == existing.state_rev
                                    && reported.updated_at_ms > existing.updated_at_ms)))));
            if advanced && update_existing_index(step, reported, worker, None)?.is_some() {
                step.change(move |st: &mut State| {
                    st.publish_resnapshot(artifact);
                });
            }
        }
    }
    Ok(())
}

pub fn owner_device_for_thread(index: &Index, owner: ThreadId) -> Option<DeviceId> {
    if let Some(space_id) = space_for_owner(index, owner) {
        return index
            .spaces
            .get(&space_id)
            .filter(|s| !s.deleting)
            .map(|s| s.owner_device_id);
    }
    index.threads.get(&owner).map(|listed| listed.worker)
}

pub(super) fn validate_eligible_move_root(index: &Index, target: ThreadId) -> Result<()> {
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

pub const CROSS_DEVICE_MOVE_UNSUPPORTED: &str = "Moving artifacts between different devices isn't supported yet; both threads must be on the same device.";

pub(super) fn validate_move_target(
    index: &Index,
    current_owner: ThreadId,
    current_device: DeviceId,
    target: ThreadId,
) -> Result<DeviceId> {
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
    let target_device = owner_device_for_thread(index, target)
        .ok_or_else(|| bad("target thread device is unavailable"))?;
    if target_device != current_device {
        return Err(bad(CROSS_DEVICE_MOVE_UNSUPPORTED));
    }
    Ok(target_device)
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
    let target_device = owner_device_for_thread(index, target)
        .ok_or_else(|| bad("target thread device is unavailable"))?;
    for summary in affected {
        let Some(from_target) = owner_target(index, summary.owner) else {
            return Err(bad("cannot verify group compatibility for artifact"));
        };
        if !placement::shares_a_group(&index.state, from_target, to_target) {
            return Err(bad("cannot move artifacts across groups"));
        }
        let source_device = summary
            .owner_device
            .or_else(|| owner_device_for_thread(index, summary.owner));
        if source_device != Some(target_device) {
            return Err(bad(CROSS_DEVICE_MOVE_UNSUPPORTED));
        }
    }
    Ok(())
}

pub fn delete_affected_in_tx(
    step: &mut Step,
    deleting_threads: &BTreeSet<ThreadId>,
    expected_artifacts: &BTreeSet<ArtifactId>,
) -> Result<BTreeSet<DeviceId>> {
    let affected = load_affected_in_tx(step, deleting_threads)?;
    if affected.iter().any(|a| !expected_artifacts.contains(&a.id)) {
        return Err(RpcError::new(
            RpcErrorKind::MovedOn,
            "another artifact was added since you looked",
        )
        .into());
    }
    let mut devices = BTreeSet::new();
    for summary in affected {
        if let Some(dev) = delete(step, summary.id)? {
            devices.insert(dev);
        }
    }
    Ok(devices)
}

pub fn load_affected_in_tx(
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

pub fn owners_to_correct(index: &Index, device: DeviceId) -> Vec<(ArtifactId, ThreadId, u64)> {
    let Some(info) = index.workers.get(&device) else {
        return Vec::new();
    };
    let reported = info.artifacts.summaries.iter();
    reported
        .filter_map(|(artifact, reported)| {
            let indexed = index.artifacts.get(artifact)?;
            let generation = indexed.ownership_generation;
            let is_outdated = indexed.owner_device == Some(device)
                && reported.ownership_generation == generation
                && reported.owner != indexed.owner
                && owner_device_for_thread(index, indexed.owner) == Some(device);
            is_outdated.then_some((*artifact, indexed.owner, generation))
        })
        .collect()
}

pub fn rehome_for_thread(
    step: &mut Step,
    from_thread: ThreadId,
    to_root: ThreadId,
) -> Result<BTreeSet<DeviceId>> {
    let mut devices = BTreeSet::new();
    if from_thread == to_root {
        return Ok(devices);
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
    let now = step.now_ms();
    let target_sandboxed = step
        .index()
        .threads
        .get(&to_root)
        .is_some_and(|t| t.summary.is_sandboxed);
    for aid in ids {
        let (summary, device) = load_summary_with_device(step.tx(), aid)?;
        devices.insert(device);
        step.tx()
            .execute(
                "UPDATE artifacts
                 SET owner_thread_id = ?2,
                     sandbox_tainted = sandbox_tainted | ?3,
                     updated_at_ms = ?4
                 WHERE id = ?1",
                params![
                    aid.to_string(),
                    to_root.to_string(),
                    i64::from(target_sandboxed),
                    now.cast_signed(),
                ],
            )
            .map_err(StoreError::from)?;
        let updated = ArtifactSummary {
            owner: to_root,
            is_sandboxed: summary.is_sandboxed || target_sandboxed,
            updated_at_ms: now,
            ..summary
        };
        publish_summary(step, &updated);
        step.change(move |state: &mut State| {
            state.invalidate_inspect(aid, "artifact moved");
            state.publish_local_event(
                aid,
                ArtifactEvent::VersionUpdated {
                    summary: updated.clone(),
                },
            );
        });
    }
    Ok(devices)
}

pub fn delete_for_thread(step: &mut Step, thread: ThreadId) -> Result<BTreeSet<DeviceId>> {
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
    let mut devices = BTreeSet::new();
    for artifact in ids {
        if let Some(dev) = delete(step, artifact)? {
            devices.insert(dev);
        }
    }
    Ok(devices)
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
    let diag_clone = diagnostic.clone();
    step.change(move |state: &mut State| {
        state.publish_local_event(
            artifact,
            ArtifactEvent::Diagnostic {
                diagnostic: diag_clone,
            },
        );
    });
    Ok(Some(RecordedDiagnostic {
        summary: updated,
        diagnostic,
        sandbox_tainted,
        target_thread,
    }))
}

pub(super) fn publish_summary(step: &mut Step, summary: &ArtifactSummary) {
    step.show(News::Artifact {
        artifact: summary.id,
        summary: Some(Box::new(summary.clone())),
    });
}
