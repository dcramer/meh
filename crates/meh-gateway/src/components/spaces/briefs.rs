use super::put;
use crate::{Result, Step, StoreError, base::db::Stored};
use meh_link::{
    api::{SpaceSummary, spaces::MAX_BRIEF_BYTES},
    icons::sum_of,
    rpc::RpcError,
};
use meh_proto::id::SpaceId;
use rusqlite::{Connection, OptionalExtension as _, params};

pub const BRIEF_TOO_LARGE: &str = "a brief can have 64 KB at most";
const _: () = assert!(MAX_BRIEF_BYTES == 64 * 1024);

pub fn brief(db: &Connection, space: SpaceId) -> Stored<String> {
    let found = db.query_row(
        "SELECT text FROM space_briefs WHERE space_id = ?1",
        [space.to_string()],
        |row| row.get(0),
    );
    Ok(found.optional()?.unwrap_or_default())
}

pub fn store_brief(step: &Step, space: SpaceId, text: &str) -> Result<bool> {
    if text.len() > MAX_BRIEF_BYTES {
        return Err(RpcError::from(BRIEF_TOO_LARGE).into());
    }
    let written = step.tx().execute(
        "INSERT INTO space_briefs (space_id, content_hash, text) VALUES (?1, ?2, ?3)
         ON CONFLICT (space_id) DO UPDATE SET content_hash = excluded.content_hash,
             text = excluded.text
         WHERE text != excluded.text",
        params![space.to_string(), sum_of(text.as_bytes()), text],
    );
    Ok(written.map_err(StoreError::from)? > 0)
}

pub fn set_brief(step: &mut Step, space: SpaceId, its: &SpaceSummary, text: &str) -> Result<()> {
    if !store_brief(step, space, text)? {
        return Ok(());
    }
    let next = SpaceSummary {
        inputs_rev: its.inputs_rev + 1,
        ..its.clone()
    };
    put(step, space, &next)
}
