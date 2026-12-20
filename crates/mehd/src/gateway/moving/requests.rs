use crate::{
    gateway::{
        Gateway, Result,
        shared::{access::Caller, api::Routes},
    },
    moving::{
        self,
        moving_out::{self, Incoming},
        stepping_in,
    },
};
use meh_link::{
    api::{
        Hidden, Lent, Moved,
        moving::{
            CheckGateway, CouldBeAt, ExpectGateway, Expected, JoinGateway, MoveGateway, MoveOut,
            SendGateway, SettleMove,
        },
    },
    pairing::Bytes,
};
use meh_proto::id::DeviceId;

pub fn routes() -> Routes {
    Routes::default()
        .on(check_gateway)
        .on(move_gateway)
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
    SendGateway { from, name }: SendGateway,
    database: Bytes,
) -> Result<()> {
    let incoming = Incoming {
        from,
        name,
        database,
        secrets: Lent::default(),
    };
    moving_out::take_in(gateway, ticket, incoming).await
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
