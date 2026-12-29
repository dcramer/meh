use super::{ANSWERS_WITHIN, reachable};
use crate::{
    Gateway, Result,
    components::spaces,
    shared::{
        access::{Caller, RequestedBy},
        api::asks,
    },
};
use meh_link::{
    api::{
        spaces::{DeleteSpaceFile, GetSpaceFiles, PutSpaceFile, SpaceFiles},
        worker_commands::{ReadSpaceFiles, RemoveSpaceFile, WorkerCommand, WriteSpaceFile},
    },
    rpc::RpcRequest,
};
use meh_proto::id::SpaceId;
use std::time::Duration;

async fn asks_owner_within<R>(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    space: SpaceId,
    request: R,
    within: Duration,
) -> Result<R::Reply>
where
    R: RpcRequest + Into<WorkerCommand>,
{
    let its = gateway.with(|core| reachable(&core.view(), space))?;
    asks(gateway, caller, its.owner_device_id, request, within).await
}

async fn asks_owner<R>(
    gateway: &Gateway,
    caller: &Caller,
    space: SpaceId,
    request: R,
) -> Result<R::Reply>
where
    R: RpcRequest + Into<WorkerCommand>,
{
    asks_owner_within(gateway, caller, space, request, ANSWERS_WITHIN).await
}

pub(super) async fn read_space_files(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    space: SpaceId,
    path: String,
    within: Duration,
) -> Result<SpaceFiles> {
    asks_owner_within(
        gateway,
        caller,
        space,
        ReadSpaceFiles { space, path },
        within,
    )
    .await
}

pub(super) async fn get_space_files(
    gateway: Gateway,
    caller: Caller,
    asked: GetSpaceFiles,
) -> Result<SpaceFiles> {
    let GetSpaceFiles { space, path } = asked;
    read_space_files(&gateway, &caller, space, path, ANSWERS_WITHIN).await
}

pub(super) async fn put_space_file(
    gateway: Gateway,
    caller: Caller,
    asked: PutSpaceFile,
) -> Result<()> {
    let PutSpaceFile { space, path, bytes } = asked;
    let request = WriteSpaceFile { space, path, bytes };
    asks_owner(&gateway, &caller, space, request).await?;
    gateway.with(|core| spaces::note_files_changed(&mut core.view(), space));
    Ok(())
}

pub(super) async fn delete_space_file(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteSpaceFile,
) -> Result<()> {
    let DeleteSpaceFile { space, path } = asked;
    asks_owner(&gateway, &caller, space, RemoveSpaceFile { space, path }).await?;
    gateway.with(|core| spaces::note_files_changed(&mut core.view(), space));
    Ok(())
}
