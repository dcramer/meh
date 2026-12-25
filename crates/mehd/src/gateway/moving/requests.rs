use crate::{
    database_copy::DatabaseCopy,
    gateway::{
        Gateway, Result,
        moving::Arrival,
        shared::{access::Caller, api::Routes},
    },
    moving::{
        self,
        moving_out::{self, Incoming},
        stepping_in,
    },
    operation_lock::OperationLock,
};
use axum::body::Body;
use meh_link::api::{
    Hidden, Moved,
    moving::{
        CancelMove, CheckGateway, CouldBeAt, ExpectGateway, Expected, JoinGateway, MoveGateway,
        MoveOut, SendGateway, SettleMove,
    },
};
use meh_proto::id::DeviceId;

pub fn routes() -> Routes {
    Routes::default()
        .on(check_gateway)
        .on(move_gateway)
        .on(cancel_move)
        .on(expect_gateway)
        .on(move_out)
        .takes_file(send_gateway)
        .on(join_gateway)
        .on(settle_move)
}

async fn check_gateway(
    gateway: Gateway,
    caller: Caller,
    CheckGateway { device }: CheckGateway,
) -> Result<CouldBeAt> {
    let (_, there) = moving::could_move(&gateway, caller.device(), device).await?;
    let addresses = there.addresses;
    Ok(CouldBeAt { addresses })
}

pub async fn move_gateway(
    gateway: Gateway,
    caller: Caller,
    MoveGateway { to }: MoveGateway,
) -> Result<Moved> {
    moving::hand_over(gateway, caller.device(), to).await
}

async fn cancel_move(gateway: Gateway, caller: Caller, CancelMove {}: CancelMove) -> Result<()> {
    gateway.cancels_move(caller.device())
}

pub async fn expect_gateway(
    gateway: Gateway,
    caller: Caller,
    ExpectGateway { from }: ExpectGateway,
) -> Result<Expected> {
    gateway.expect(caller.device(), from)
}

pub async fn move_out(
    gateway: Gateway,
    caller: Caller,
    MoveOut { expected }: MoveOut,
) -> Result<Moved> {
    moving_out::move_out(gateway, caller.device(), expected).await
}

async fn send_gateway(
    gateway: Gateway,
    ticket: Hidden,
    SendGateway { from, name, size }: SendGateway,
    database: Body,
) -> Result<()> {
    let arrival = Arrival::begins(&gateway, from, ticket)?;
    let turn = OperationLock::try_transfer(&name).map_err(moving::refuse)?;
    let database = DatabaseCopy::receive(gateway.folder(), size, database).await;
    let incoming = Incoming {
        arrival,
        name,
        database: database.map_err(moving::not_kept)?,
    };
    moving_out::take_in(gateway, incoming, turn).await
}

pub async fn join_gateway(
    gateway: Gateway,
    caller: Caller,
    asked: JoinGateway,
) -> Result<DeviceId> {
    stepping_in::become_worker(gateway, caller.device(), asked).await
}

pub async fn settle_move(
    gateway: Gateway,
    caller: Caller,
    SettleMove { stays }: SettleMove,
) -> Result<()> {
    moving_out::settle(&gateway, caller.device(), stays)
}
