use meh_daemon_common::migrate::Failure;
use rusqlite::Transaction;

pub fn step(tx: &Transaction) -> Result<(), Failure> {
    tx.execute_batch(
        "DROP TABLE IF EXISTS artifact_versions;
         DROP TABLE IF EXISTS artifact_state;
         DROP TABLE IF EXISTS artifact_receipts;
         DROP TABLE IF EXISTS artifact_transfer_blobs;
         DROP TABLE IF EXISTS living_artifact_transfer_blobs;
         DELETE FROM artifact_diagnostics;
         DELETE FROM artifact_extension_notes;
         DELETE FROM settings WHERE kind = 'artifact_pinned';
         DROP TABLE IF EXISTS artifacts;

         CREATE TABLE artifacts (
             id TEXT PRIMARY KEY,
             kind TEXT NOT NULL,
             owner_thread_id TEXT NOT NULL,
             owner_device_id TEXT NOT NULL,
             ownership_generation INTEGER NOT NULL DEFAULT 0,
             name TEXT NOT NULL,
             icon TEXT,
             latest_version INTEGER NOT NULL,
             state_schema_version INTEGER NOT NULL,
             state_rev INTEGER NOT NULL,
             created_by TEXT,
             created_at_ms INTEGER NOT NULL,
             updated_at_ms INTEGER NOT NULL,
             archived_at_ms INTEGER,
             sandbox_tainted INTEGER NOT NULL DEFAULT 1,
             last_editor_thread TEXT
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX artifacts_by_owner ON artifacts (owner_thread_id);
         CREATE INDEX artifacts_by_device ON artifacts (owner_device_id);

         CREATE TABLE artifact_deletions (
             artifact_id TEXT PRIMARY KEY,
             owner_device_id TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}
