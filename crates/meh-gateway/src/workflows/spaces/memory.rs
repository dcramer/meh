use super::{ANSWERS_WITHIN, reachable};
use crate::{
    Gateway, GatewayError, Keep, Result, View, While,
    components::spaces,
    now_ms,
    shared::{
        access::{Caller, RequestedBy},
        api::asks,
    },
};
use meh_link::{
    api::{
        spaces::{
            GetSpaceMemory, PutSpaceMemory, SPACE_IS_RUNNING, SpaceMemory, SpaceMemorySnapshot,
        },
        worker_commands::{ReadSpaceMemory, WriteSpaceMemory},
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{DeviceId, SpaceId};
use std::time::Duration;

const READS_WITHIN: Duration = Duration::from_secs(10);

pub fn takes_snapshot(
    gateway: &Gateway,
    worker: DeviceId,
    space: SpaceId,
    snapshot: SpaceMemorySnapshot,
) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            spaces::take_snapshot(step, worker, space, snapshot)
        })
    })
}

fn seen_now(memory: SpaceMemory) -> SpaceMemory {
    SpaceMemory {
        is_live: true,
        as_of_ms: Some(now_ms()),
        ..memory
    }
}

fn last_known(view: &View, space: SpaceId, is_missing: bool) -> Result<SpaceMemory> {
    let its = spaces::find(view, space)?;
    let latest = view.read(|db| spaces::latest_snapshot(db, space))?;
    let unavailable = its.unavailable || is_missing;
    Ok(match latest {
        Some(latest) => SpaceMemory {
            text: latest.text,
            content_hash: latest.content_hash,
            is_live: false,
            as_of_ms: Some(latest.observed_at_ms),
            oversized: latest.oversized,
            unavailable,
        },
        None => SpaceMemory {
            unavailable,
            ..SpaceMemory::default()
        },
    })
}

pub(super) async fn read_space_memory(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    space: SpaceId,
) -> Result<SpaceMemory> {
    let owner = gateway.with(|core| {
        let view = core.view();
        spaces::find(&view, space)?;
        Ok::<_, GatewayError>(reachable(&view, space).ok().map(|its| its.owner_device_id))
    })?;
    let read = match owner {
        Some(owner) => {
            let request = ReadSpaceMemory { space };
            Some(asks(gateway, caller, owner, request, READS_WITHIN).await)
        }
        None => None,
    };
    let is_missing = match read {
        Some(Ok(live)) => return Ok(seen_now(live)),
        Some(Err(GatewayError::Worker(why))) if why.kind == RpcErrorKind::Gone => true,
        Some(Err(error @ GatewayError::Worker(_))) => return Err(error),
        Some(Err(_)) | None => false,
    };
    gateway.with(|core| last_known(&core.view(), space, is_missing))
}

pub(super) async fn get_space_memory(
    gateway: Gateway,
    caller: Caller,
    asked: GetSpaceMemory,
) -> Result<SpaceMemory> {
    read_space_memory(&gateway, &caller, asked.space).await
}

pub(super) async fn put_space_memory(
    gateway: Gateway,
    caller: Caller,
    asked: PutSpaceMemory,
) -> Result<SpaceMemory> {
    let PutSpaceMemory {
        space,
        text,
        expected_hash,
    } = asked;
    let (owner, seq_before) = gateway.with(|core| {
        let view = core.view();
        let its = reachable(&view, space)?;
        let listed = view.index().threads.get(&its.thread_id);
        if listed.is_some_and(|listed| listed.status.is_in_a_turn()) {
            let why = RpcError::new(RpcErrorKind::NotYet, SPACE_IS_RUNNING);
            return Err(GatewayError::from(why));
        }
        Ok((its.owner_device_id, spaces::memory_seq(&view, space)))
    })?;
    let request = WriteSpaceMemory {
        space,
        text,
        expected_hash,
    };
    let written = asks(&gateway, &caller, owner, request, ANSWERS_WITHIN).await?;
    let written = seen_now(written);
    gateway.with(|core| {
        spaces::note_memory_hash(
            &mut core.view(),
            space,
            seq_before,
            written.content_hash.clone(),
        );
    });
    Ok(written)
}
