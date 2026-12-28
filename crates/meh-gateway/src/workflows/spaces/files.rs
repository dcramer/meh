use super::{ANSWERS_WITHIN, reachable};
use crate::{
    Gateway, Result,
    shared::{access::Caller, api::asks},
};
use meh_link::{
    api::{
        spaces::{DeleteSpaceFile, GetSpaceFiles, PutSpaceFile, SpaceFiles},
        worker_commands::{ReadSpaceFiles, RemoveSpaceFile, WorkerCommand, WriteSpaceFile},
    },
    rpc::RpcRequest,
};
use meh_proto::id::SpaceId;

async fn asks_owner<R>(
    gateway: &Gateway,
    caller: &Caller,
    space: SpaceId,
    request: R,
) -> Result<R::Reply>
where
    R: RpcRequest + Into<WorkerCommand>,
{
    let its = gateway.with(|core| reachable(&core.view(), space))?;
    asks(
        gateway,
        caller,
        its.owner_device_id,
        request,
        ANSWERS_WITHIN,
    )
    .await
}

pub(super) async fn get_space_files(
    gateway: Gateway,
    caller: Caller,
    asked: GetSpaceFiles,
) -> Result<SpaceFiles> {
    let GetSpaceFiles { space, path } = asked;
    asks_owner(&gateway, &caller, space, ReadSpaceFiles { space, path }).await
}

pub(super) async fn put_space_file(
    gateway: Gateway,
    caller: Caller,
    asked: PutSpaceFile,
) -> Result<()> {
    let PutSpaceFile { space, path, bytes } = asked;
    let request = WriteSpaceFile { space, path, bytes };
    asks_owner(&gateway, &caller, space, request).await
}

pub(super) async fn delete_space_file(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteSpaceFile,
) -> Result<()> {
    let DeleteSpaceFile { space, path } = asked;
    asks_owner(&gateway, &caller, space, RemoveSpaceFile { space, path }).await
}
