use crate::{
    Gateway, Result,
    shared::{access::Caller, api::where_it_runs, streams::comes},
};
use axum::body::Body;
use meh_link::api::{gateway_rpc, screen::FollowScreen};

pub(super) async fn follow(gateway: Gateway, caller: Caller, screen: FollowScreen) -> Result<Body> {
    let device = gateway.with(|core| where_it_runs(&core.view(), screen.thread))?;
    let shows = |to| gateway_rpc::ShowScreen { screen, to };
    Ok(comes(&gateway, Some(&caller), device, shows).await?.1)
}
