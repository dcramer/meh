use crate::gateway::{
    Gateway, Result,
    shared::{access::Caller, api::where_it_runs, streams::comes},
};
use axum::body::Body;
use meh_link::api::{order, screen::FollowScreen};

pub(super) async fn follow(gateway: Gateway, caller: Caller, screen: FollowScreen) -> Result<Body> {
    let device = gateway.with(|core| where_it_runs(&core.view(), screen.thread))?;
    let shows = |to| order::ShowScreen { screen, to };
    Ok(comes(&gateway, Some(&caller), device, shows).await?.1)
}
