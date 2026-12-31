use meh_daemon_common::migrate::Failure;
use meh_link::api::artifacts::resolve_root;
use meh_proto::{
    id::{SpaceId, ThreadId},
    thread::ThreadTarget,
};
use rusqlite::{Transaction, params};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct StoredListed {
    #[serde(flatten)]
    target: ThreadTarget,
    summary: StoredSummary,
}

#[derive(Deserialize)]
struct StoredSummary {
    #[serde(default)]
    parent: Option<ThreadId>,
}

struct LegacyArtifactRow {
    id: String,
    kind: String,
    scope_kind: String,
    scope_id: String,
    name: String,
    icon: Option<String>,
    latest_version: i64,
    state_schema_version: i64,
    state_rev: i64,
    created_by: Option<String>,
    idempotency_key: Option<String>,
    created_at_ms: i64,
    updated_at_ms: i64,
    archived_at_ms: Option<i64>,
    sandbox_tainted: i64,
    last_editor_thread: Option<String>,
}

pub fn step(tx: &Transaction) -> Result<(), Failure> {
    let mut legacy_rows = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id, kind, scope_kind, scope_id, name, icon, latest_version,
                    state_schema_version, state_rev, created_by, idempotency_key,
                    created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted,
                    last_editor_thread
             FROM artifacts",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            legacy_rows.push(LegacyArtifactRow {
                id: row.get(0)?,
                kind: row.get(1)?,
                scope_kind: row.get(2)?,
                scope_id: row.get(3)?,
                name: row.get(4)?,
                icon: row.get(5)?,
                latest_version: row.get(6)?,
                state_schema_version: row.get(7)?,
                state_rev: row.get(8)?,
                created_by: row.get(9)?,
                idempotency_key: row.get(10)?,
                created_at_ms: row.get(11)?,
                updated_at_ms: row.get(12)?,
                archived_at_ms: row.get(13)?,
                sandbox_tainted: row.get(14)?,
                last_editor_thread: row.get(15)?,
            });
        }
    }

    let mut live_spaces: BTreeMap<SpaceId, ThreadId> = BTreeMap::new();
    let mut live_space_threads: BTreeSet<ThreadId> = BTreeSet::new();
    let mut deleting_space_threads: BTreeSet<ThreadId> = BTreeSet::new();
    let mut threads: BTreeMap<ThreadId, (Option<ThreadTarget>, Option<ThreadId>)> = BTreeMap::new();
    let mut unpromoted_space_runs: BTreeMap<ThreadId, ThreadId> = BTreeMap::new();

    if !legacy_rows.is_empty() {
        {
            let mut stmt = tx.prepare(
                "SELECT id, thread_id,
                        EXISTS (SELECT 1 FROM space_deletions WHERE space_id = spaces.id)
                 FROM spaces",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let sid_str: String = row.get(0)?;
                let tid_str: String = row.get(1)?;
                let deleting: bool = row.get(2)?;
                let sid: SpaceId = sid_str
                    .parse()
                    .map_err(|e| format!("malformed space id `{sid_str}`: {e}"))?;
                let tid: ThreadId = tid_str
                    .parse()
                    .map_err(|e| format!("malformed space thread_id `{tid_str}`: {e}"))?;
                if deleting {
                    deleting_space_threads.insert(tid);
                } else {
                    live_spaces.insert(sid, tid);
                    live_space_threads.insert(tid);
                }
            }
        }

        {
            let mut stmt = tx.prepare("SELECT id, listed FROM threads")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let tid_str: String = row.get(0)?;
                let listed_json: String = row.get(1)?;
                let Ok(tid) = tid_str.parse::<ThreadId>() else {
                    continue;
                };
                if let Ok(listed) = serde_json::from_str::<StoredListed>(&listed_json) {
                    threads.insert(tid, (Some(listed.target), listed.summary.parent));
                } else if let Ok(value) = serde_json::from_str::<serde_json::Value>(&listed_json) {
                    let parent = value
                        .get("summary")
                        .and_then(|s| s.get("parent"))
                        .and_then(|p| p.as_str())
                        .and_then(|s| s.parse::<ThreadId>().ok());
                    threads.insert(tid, (None, parent));
                }
            }
        }

        {
            let mut stmt = tx.prepare(
                "SELECT r.thread_id, a.owner_kind, a.owner_id, r.promoted_at_ms
                 FROM automation_runs r
                 JOIN automations a ON a.id = r.automation_id
                 WHERE r.thread_id IS NOT NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let tid_str: String = row.get(0)?;
                let owner_kind: String = row.get(1)?;
                let owner_id: String = row.get(2)?;
                let promoted_at_ms: Option<i64> = row.get(3)?;
                if promoted_at_ms.is_some() || owner_kind != "space" {
                    continue;
                }
                let Ok(tid) = tid_str.parse::<ThreadId>() else {
                    continue;
                };
                let Ok(sid) = owner_id.parse::<SpaceId>() else {
                    continue;
                };
                if let Some(&space_thread) = live_spaces.get(&sid) {
                    unpromoted_space_runs.insert(tid, space_thread);
                }
            }
        }
    }

    tx.execute_batch(
        "CREATE TABLE artifacts_v2 (
             id TEXT PRIMARY KEY,
             kind TEXT NOT NULL,
             owner_thread_id TEXT NOT NULL,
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
             sandbox_tainted INTEGER NOT NULL DEFAULT 1,
             last_editor_thread TEXT
         ) STRICT, WITHOUT ROWID;",
    )?;

    let is_live_owner = |owner: ThreadId| -> bool {
        if deleting_space_threads.contains(&owner) {
            return false;
        }
        if live_space_threads.contains(&owner) {
            return true;
        }
        match threads.get(&owner) {
            Some((Some(ThreadTarget::Space(sid)), _)) => live_spaces.contains_key(sid),
            Some(_) => true,
            None => false,
        }
    };

    let mut dropped_ids: Vec<String> = Vec::new();
    {
        let mut insert = tx.prepare(
            "INSERT INTO artifacts_v2 (
                 id, kind, owner_thread_id, ownership_generation, name, icon, latest_version,
                 state_schema_version, state_rev, created_by, idempotency_key,
                 created_at_ms, updated_at_ms, archived_at_ms, sandbox_tainted, last_editor_thread
             ) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        )?;

        for row in legacy_rows {
            let resolved: Option<(ThreadId, bool)> = match row.scope_kind.as_str() {
                "space" => {
                    let sid: SpaceId = row.scope_id.parse().map_err(|e| {
                        format!(
                            "malformed space scope_id `{}` on artifact `{}`: {e}",
                            row.scope_id, row.id
                        )
                    })?;
                    live_spaces
                        .get(&sid)
                        .map(|&space_thread| (space_thread, true))
                }
                "thread" => {
                    let tid: ThreadId = row.scope_id.parse().map_err(|e| {
                        format!(
                            "malformed thread scope_id `{}` on artifact `{}`: {e}",
                            row.scope_id, row.id
                        )
                    })?;
                    let root = resolve_root(
                        tid,
                        |id| {
                            let parent = threads.get(&id).and_then(|(_, parent)| *parent)?;
                            let parent_is_live = threads.contains_key(&parent)
                                || live_space_threads.contains(&parent);
                            parent_is_live.then_some(parent)
                        },
                        |id| unpromoted_space_runs.get(&id).copied(),
                    );
                    is_live_owner(root).then_some((root, root != tid))
                }
                "global" | "project" => None,
                other => {
                    return Err(format!(
                        "unknown artifact scope_kind `{other}` on artifact `{}`",
                        row.id
                    )
                    .into());
                }
            };

            if let Some((owner, ownership_changed)) = resolved {
                let idempotency_key = if ownership_changed {
                    None
                } else {
                    row.idempotency_key
                };
                insert.execute(params![
                    row.id,
                    row.kind,
                    owner.to_string(),
                    row.name,
                    row.icon,
                    row.latest_version,
                    row.state_schema_version,
                    row.state_rev,
                    row.created_by,
                    idempotency_key,
                    row.created_at_ms,
                    row.updated_at_ms,
                    row.archived_at_ms,
                    row.sandbox_tainted,
                    row.last_editor_thread,
                ])?;
            } else {
                dropped_ids.push(row.id);
            }
        }
    }

    for artifact_id in &dropped_ids {
        for sql in [
            "DELETE FROM artifact_versions WHERE artifact_id = ?1",
            "DELETE FROM artifact_state WHERE artifact_id = ?1",
            "DELETE FROM artifact_receipts WHERE artifact_id = ?1",
            "DELETE FROM artifact_diagnostics WHERE artifact_id = ?1",
            "DELETE FROM artifact_extension_notes WHERE artifact_id = ?1",
        ] {
            tx.execute(sql, [artifact_id])?;
        }
        tx.execute(
            "DELETE FROM settings WHERE kind = 'artifact_pinned' AND id = ?1",
            [artifact_id],
        )?;
    }

    tx.execute_batch(
        "DROP TABLE artifacts;
         ALTER TABLE artifacts_v2 RENAME TO artifacts;
         CREATE INDEX artifacts_by_owner ON artifacts (owner_thread_id);
         CREATE UNIQUE INDEX artifacts_idempotency
             ON artifacts (created_by, owner_thread_id, idempotency_key)
             WHERE idempotency_key IS NOT NULL;",
    )?;

    tx.execute(
        "DELETE FROM settings
         WHERE kind = 'artifact_pinned'
           AND id NOT IN (SELECT id FROM artifacts)",
        [],
    )?;

    Ok(())
}
