#[cfg(test)]
mod tests;

use crate::{
    gateway::{
        Gateway,
        shared::sign_ins::{self, Access, ConnectorClient},
    },
    mcp::{Address, Client, Era, Hidden, Place, Refusal},
};
use meh_link::{address, shared::Whose};
use url::Url;

const MOVED: &str = "If you moved it there, remove this connector and add it again";

pub(super) async fn connect(
    gateway: &Gateway,
    whose: Whose,
    mut address: Address,
    hidden: Hidden,
    era: Option<Era>,
) -> Result<Client, Refusal> {
    let url = address::read(&address.url)?;
    let (clients, mut network) =
        gateway.with(|core| sign_ins::connector_clients(&core.view(), whose, &address.url));
    let not_ready = |error: reqwest::Error| Refusal::from(error.without_url().to_string());
    loop {
        let access = clients.access(&url, network);
        let client = match access {
            Access::Open => clients.open(&url),
            Access::Guarded | Access::Undecided => clients.guarded(&url),
        };
        let mut client = client.map_err(not_ready)?;
        let mut connected = connect_with(&client, &url, &mut address, &hidden, era).await;
        if access == Access::Undecided && is_kept_from_nearby(&connected) {
            client = clients.open(&url).map_err(not_ready)?;
            connected = connect_with(&client, &url, &mut address, &hidden, era).await;
        }
        let connected = connected?;
        if access != Access::Undecided {
            return Ok(connected);
        }
        let learned = clients.learned(&url, &client);
        let decided = sign_ins::has_learned_network(gateway, whose, &address.url, learned);
        if decided.is_none() || decided == learned {
            return Ok(connected);
        }
        connected.end().await;
        network = decided;
    }
}

fn is_kept_from_nearby(connected: &Result<Client, Refusal>) -> bool {
    connected
        .as_ref()
        .is_err_and(|why| why.was_kept_from_nearby)
}

async fn connect_with(
    client: &ConnectorClient,
    url: &Url,
    address: &mut Address,
    hidden: &Hidden,
    era: Option<Era>,
) -> Result<Client, Refusal> {
    if let Err(why) = client.check(url).await {
        let host = url.host_str().unwrap_or("it");
        return Err(Refusal::not_connected(host, &*why));
    }
    address.through = Some(client.http.clone());
    let place = Place::Web(address.clone());
    Client::connect(&place, hidden.clone(), era).await
}

pub(super) fn with_what_to_do(mut why: Refusal) -> Refusal {
    if why.was_kept_from_nearby {
        why.message = format!("{}. {MOVED}", why.message);
    }
    why
}
