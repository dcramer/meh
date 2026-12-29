use super::State;
use crate::{Result, Step, StoreError, base::db::Stored};
use meh_link::{
    api::{
        News, SpaceSummary,
        spaces::{MAX_SNAPSHOT_BYTES, SpaceMemorySnapshot},
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{DeviceId, SpaceId};
use rusqlite::{Connection, OptionalExtension as _, params};

const KEPT_SNAPSHOTS: u32 = 5;
const NOT_THE_OWNER: &str = "that space is on another device";

pub fn latest_snapshot(db: &Connection, space: SpaceId) -> Stored<Option<SpaceMemorySnapshot>> {
    let found = db.query_row(
        "SELECT content_hash, observed_at_ms, oversized, text FROM space_memory_snapshots
         WHERE space_id = ?1 ORDER BY seq DESC LIMIT 1",
        [space.to_string()],
        |row| {
            Ok(SpaceMemorySnapshot {
                content_hash: row.get(0)?,
                observed_at_ms: row.get::<_, i64>(1)?.cast_unsigned(),
                oversized: row.get(2)?,
                text: row.get(3)?,
            })
        },
    );
    Ok(found.optional()?)
}

pub fn take_snapshot(
    step: &mut Step,
    from: DeviceId,
    space: SpaceId,
    mut its: SpaceMemorySnapshot,
) -> Result<()> {
    let Some(owned) = step.index().spaces.get(&space).cloned() else {
        return Err(RpcError::new(RpcErrorKind::Gone, NOT_THE_OWNER).into());
    };
    if owned.owner_device_id != from || owned.deleting {
        return Err(RpcError::new(RpcErrorKind::Gone, NOT_THE_OWNER).into());
    }
    if its.text.len() > MAX_SNAPSHOT_BYTES {
        its.text
            .truncate(its.text.floor_char_boundary(MAX_SNAPSHOT_BYTES));
        its.oversized = true;
    }
    let next_hash = Some(its.content_hash.clone());
    if owned.memory_hash != next_hash {
        let summary = SpaceSummary {
            memory_hash: next_hash,
            ..owned
        };
        step.change(move |state: &mut State| {
            let seq = state.memory_seq.entry(space).or_default();
            *seq = seq.wrapping_add(1);
        });
        step.show(News::Space {
            space,
            summary: Some(Box::new(summary)),
        });
    }
    let latest = latest_snapshot(step.tx(), space)?;
    let is_empty = |its: &SpaceMemorySnapshot| its.text.trim().is_empty() && !its.oversized;
    if latest.is_some_and(|latest| {
        latest.content_hash == its.content_hash || is_empty(&its) && !is_empty(&latest)
    }) {
        return Ok(());
    }
    let tx = step.tx();
    tx.execute(
        "INSERT INTO space_memory_snapshots
             (space_id, content_hash, owner_device_id, observed_at_ms, oversized, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            space.to_string(),
            its.content_hash,
            from.to_string(),
            its.observed_at_ms.cast_signed(),
            its.oversized,
            its.text,
        ],
    )
    .map_err(StoreError::from)?;
    tx.execute(
        "DELETE FROM space_memory_snapshots WHERE space_id = ?1 AND seq NOT IN (
             SELECT seq FROM space_memory_snapshots WHERE space_id = ?1
             ORDER BY seq DESC LIMIT ?2)",
        params![space.to_string(), KEPT_SNAPSHOTS],
    )
    .map_err(StoreError::from)?;
    Ok(())
}
