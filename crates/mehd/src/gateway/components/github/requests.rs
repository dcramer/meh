use super::{finish, get, get_repositories, sign_out, start};
use crate::gateway::{
    Gateway, GatewayError, Result,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::github::GetPullRequest;
use meh_proto::{cached::Cached, pr::PrDetail};
use std::time::Duration;

pub fn routes() -> Routes {
    Routes::default()
        .on(start)
        .on(finish)
        .on(sign_out)
        .on(get_repositories)
        .on(get_pull_request)
}

async fn get_pull_request(
    gateway: Gateway,
    _: Caller,
    asked: GetPullRequest,
) -> Result<Cached<PrDetail>> {
    let id = asked.id();
    let id = id.map_err(|error| GatewayError::Worker(error.to_string().into()))?;
    get(&gateway, &id, Duration::from_secs(asked.at_most)).await
}
