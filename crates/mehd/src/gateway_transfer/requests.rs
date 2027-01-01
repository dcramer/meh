use crate::{
    gateway_transfer::{
        self, join,
        move_out::{self, ReceivedGateway},
    },
    worker::Worker,
};
use axum::body::Body;
use meh_daemon_common::{database_copy::DatabaseCopy, operation_lock::OperationLock};
use meh_gateway::{Caller, Gateway, GatewayError, IncomingTransfer, Routes};
use meh_link::api::{
    Hidden, Moved,
    gateway_migration::{
        BlockingThreads, CancelMove, CheckGateway, CouldBeAt, ExpectGateway, Expected, JoinGateway,
        MoveBlockers, MoveGateway, MoveOut, SendGateway, SettleMove,
    },
};
use meh_proto::id::DeviceId;

type Result<T> = std::result::Result<T, GatewayError>;

pub fn routes(worker: Option<Worker>) -> Routes {
    let [for_transfer, for_move, for_receive, for_join] = std::array::from_fn(|_| worker.clone());
    Routes::default()
        .on(check_gateway)
        .on(move_blockers)
        .on(move |gateway, caller, asked| {
            move_gateway(gateway, for_transfer.clone(), caller, asked)
        })
        .on(cancel_move)
        .on(expect_gateway)
        .on(move |gateway, caller, asked| move_out(gateway, for_move.clone(), caller, asked))
        .takes_file(move |gateway, ticket, asked, database| {
            send_gateway(gateway, for_receive.clone(), ticket, asked, database)
        })
        .on(move |gateway: Gateway, caller, asked| {
            let hiding = gateway.clone();
            let for_join = for_join.clone();
            async move {
                join_gateway(gateway, for_join, caller, asked)
                    .await
                    .map_err(|error| hiding.hide_unlisted_blocker_titles(error))
            }
        })
        .on(settle_move)
}

async fn check_gateway(
    gateway: Gateway,
    caller: Caller,
    CheckGateway { device }: CheckGateway,
) -> Result<CouldBeAt> {
    let (_, there) = gateway_transfer::check(&gateway, caller.device(), device).await?;
    let addresses = there.addresses;
    Ok(CouldBeAt { addresses })
}

async fn move_blockers(
    gateway: Gateway,
    caller: Caller,
    MoveBlockers { to }: MoveBlockers,
) -> Result<BlockingThreads> {
    gateway.move_blockers(caller.device(), to)
}

async fn move_gateway(
    gateway: Gateway,
    worker: Option<Worker>,
    caller: Caller,
    MoveGateway { to }: MoveGateway,
) -> Result<Moved> {
    let hiding = gateway.clone();
    gateway_transfer::transfer(gateway, worker, caller.device(), to)
        .await
        .map_err(|error| hiding.hide_unlisted_blocker_titles(error))
}

async fn cancel_move(gateway: Gateway, caller: Caller, CancelMove {}: CancelMove) -> Result<()> {
    gateway.cancel_transfer(caller.device())
}

async fn expect_gateway(
    gateway: Gateway,
    caller: Caller,
    ExpectGateway { from }: ExpectGateway,
) -> Result<Expected> {
    gateway.issue_ticket(caller.device(), from)
}

async fn move_out(
    gateway: Gateway,
    worker: Option<Worker>,
    caller: Caller,
    MoveOut { expected }: MoveOut,
) -> Result<Moved> {
    let hiding = gateway.clone();
    move_out::move_out(gateway, worker, caller.device(), expected)
        .await
        .map_err(|error| hiding.hide_unlisted_blocker_titles(error))
}

async fn send_gateway(
    gateway: Gateway,
    worker: Option<Worker>,
    ticket: Hidden,
    SendGateway { from, name, size }: SendGateway,
    database: Body,
) -> Result<()> {
    let transfer = IncomingTransfer::begin(&gateway, from, ticket)?;
    let lock = OperationLock::try_transfer(&name).map_err(gateway_transfer::refusal)?;
    let database = DatabaseCopy::receive(gateway.folder(), size, database).await;
    let incoming = ReceivedGateway {
        transfer,
        name,
        database: database.map_err(gateway_transfer::save_error)?,
    };
    move_out::receive(gateway, worker, incoming, lock).await
}

async fn join_gateway(
    gateway: Gateway,
    worker: Option<Worker>,
    caller: Caller,
    asked: JoinGateway,
) -> Result<DeviceId> {
    join::join_gateway(gateway, worker, caller.device(), asked).await
}

async fn settle_move(
    gateway: Gateway,
    caller: Caller,
    SettleMove { stays }: SettleMove,
) -> Result<()> {
    move_out::settle(&gateway, caller.device(), stays)
}
