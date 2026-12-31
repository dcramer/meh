use crate::{Result, Step, StoreError};
use meh_proto::id::{ArtifactId, PermissionId};
use rusqlite::{Connection, OptionalExtension, params};

pub const TOOL_RECEIPTS: &str = "
    CREATE TABLE extension_tool_receipts (
        idempotency_key TEXT PRIMARY KEY,
        permission_id TEXT NOT NULL,
        extension_id TEXT NOT NULL,
        tool TEXT NOT NULL,
        artifact_id TEXT,
        host TEXT,
        status TEXT NOT NULL,
        result_text TEXT,
        started_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX extension_tool_receipts_by_permission ON extension_tool_receipts (permission_id);
    CREATE TABLE extension_tool_hosts (
        host TEXT PRIMARY KEY,
        idempotent_confirmed INTEGER NOT NULL,
        confirmed_at_ms INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolReceiptStatus {
    Started,
    Done,
    MayHaveWorked,
}

impl ToolReceiptStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Done => "done",
            Self::MayHaveWorked => "may_have_worked",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "started" => Some(Self::Started),
            "done" => Some(Self::Done),
            "may_have_worked" => Some(Self::MayHaveWorked),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolReceipt {
    pub idempotency_key: String,
    pub permission_id: String,
    pub extension_id: String,
    pub tool: String,
    pub artifact_id: Option<String>,
    pub host: Option<String>,
    pub status: ToolReceiptStatus,
    pub result_text: Option<String>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
}

pub fn load_tool_receipt(
    db: &Connection,
    idempotency_key: &str,
) -> std::result::Result<Option<ToolReceipt>, StoreError> {
    let row = db
        .query_row(
            "SELECT idempotency_key, permission_id, extension_id, tool, artifact_id, host,
                    status, result_text, started_at_ms, updated_at_ms
             FROM extension_tool_receipts
             WHERE idempotency_key = ?1",
            [idempotency_key],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, i64>(8)?,
                    row.get::<_, i64>(9)?,
                ))
            },
        )
        .optional()?;
    let Some((
        idempotency_key,
        permission_id,
        extension_id,
        tool,
        artifact_id,
        host,
        status,
        result_text,
        started_at_ms,
        updated_at_ms,
    )) = row
    else {
        return Ok(None);
    };
    let status = ToolReceiptStatus::parse(&status).unwrap_or(ToolReceiptStatus::MayHaveWorked);
    Ok(Some(ToolReceipt {
        idempotency_key,
        permission_id,
        extension_id,
        tool,
        artifact_id,
        host,
        status,
        result_text,
        started_at_ms: started_at_ms.max(0) as u64,
        updated_at_ms: updated_at_ms.max(0) as u64,
    }))
}

pub fn save_tool_receipt_started(
    step: &mut Step,
    idempotency_key: &str,
    permission_id: Option<PermissionId>,
    extension_id: &str,
    tool: &str,
    artifact_id: Option<ArtifactId>,
    host: Option<&str>,
) -> Result<()> {
    let now = step.now_ms() as i64;
    let perm = permission_id.map(|id| id.to_string()).unwrap_or_default();
    let art = artifact_id.map(|id| id.to_string());
    step.tx()
        .execute(
            "INSERT INTO extension_tool_receipts (
                 idempotency_key, permission_id, extension_id, tool, artifact_id, host,
                 status, result_text, started_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?8)
             ON CONFLICT (idempotency_key) DO UPDATE SET
                 host = COALESCE(excluded.host, extension_tool_receipts.host),
                 status = CASE
                     WHEN extension_tool_receipts.status = 'done' THEN 'done'
                     ELSE excluded.status
                 END,
                 updated_at_ms = excluded.updated_at_ms",
            params![
                idempotency_key,
                perm,
                extension_id,
                tool,
                art,
                host,
                ToolReceiptStatus::Started.as_str(),
                now,
            ],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "receipt columns map directly to extension_tool_receipts"
)]
pub fn save_tool_receipt_done(
    step: &mut Step,
    idempotency_key: &str,
    permission_id: Option<PermissionId>,
    extension_id: &str,
    tool: &str,
    artifact_id: Option<ArtifactId>,
    host: Option<&str>,
    result_text: &str,
) -> Result<()> {
    let now = step.now_ms() as i64;
    let perm = permission_id.map(|id| id.to_string()).unwrap_or_default();
    let art = artifact_id.map(|id| id.to_string());
    step.tx()
        .execute(
            "INSERT INTO extension_tool_receipts (
                 idempotency_key, permission_id, extension_id, tool, artifact_id, host,
                 status, result_text, started_at_ms, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
             ON CONFLICT (idempotency_key) DO UPDATE SET
                 host = COALESCE(excluded.host, extension_tool_receipts.host),
                 status = excluded.status,
                 result_text = excluded.result_text,
                 updated_at_ms = excluded.updated_at_ms",
            params![
                idempotency_key,
                perm,
                extension_id,
                tool,
                art,
                host,
                ToolReceiptStatus::Done.as_str(),
                result_text,
                now,
            ],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn save_tool_receipt_may_have_worked(
    step: &mut Step,
    idempotency_key: &str,
    why: &str,
) -> Result<()> {
    let now = step.now_ms() as i64;
    step.tx()
        .execute(
            "UPDATE extension_tool_receipts
             SET status = ?2, result_text = ?3, updated_at_ms = ?4
             WHERE idempotency_key = ?1 AND status != 'done'",
            params![
                idempotency_key,
                ToolReceiptStatus::MayHaveWorked.as_str(),
                why,
                now,
            ],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn delete_tool_receipt(step: &mut Step, idempotency_key: &str) -> Result<()> {
    step.tx()
        .execute(
            "DELETE FROM extension_tool_receipts WHERE idempotency_key = ?1 AND status != 'done'",
            [idempotency_key],
        )
        .map_err(StoreError::from)?;
    Ok(())
}

pub fn host_supports_idempotency(
    db: &Connection,
    host: &str,
) -> std::result::Result<bool, StoreError> {
    let found = db
        .query_row(
            "SELECT idempotent_confirmed FROM extension_tool_hosts WHERE host = ?1",
            [host],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    Ok(found == Some(1))
}

pub fn record_host_idempotent(step: &mut Step, host: &str) -> Result<()> {
    let now = step.now_ms() as i64;
    step.tx()
        .execute(
            "INSERT INTO extension_tool_hosts (host, idempotent_confirmed, confirmed_at_ms)
             VALUES (?1, 1, ?2)
             ON CONFLICT (host) DO UPDATE SET
                 idempotent_confirmed = 1,
                 confirmed_at_ms = excluded.confirmed_at_ms",
            params![host, now],
        )
        .map_err(StoreError::from)?;
    Ok(())
}
