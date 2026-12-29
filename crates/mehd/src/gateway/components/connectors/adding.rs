#[cfg(test)]
mod tests;

use super::{
    add_server::{AddServer, Prepared},
    keys::{self, ConnectorKey, NewSecret},
    offers::{self, Taken},
    servers::{as_listed, as_sent, free_name, read, starts_with_a_variable},
    was_removed,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Result, Step, View,
        base::secrets::Given,
        shared::{
            access::Caller,
            permissions::Outcome,
            servers::with_key,
            sign_ins::{self, Network},
        },
    },
    now_ms,
};
use meh_daemon_common::secrets::connector_secret;
use meh_link::{
    api::connectors::{AddConnector, AddFrom, NewConnector, NewKey, Next},
    servers::secrets,
    shared::{For, McpServer, State as Settings, UsedIn},
};
use meh_proto::id::ConnectorId;

struct New {
    name: String,
    server: McpServer,
    is_for: Option<For>,
    keys: Vec<NewSecret>,
    network: Option<Network>,
}

pub struct ByHand {
    connector: ConnectorId,
    name: String,
    server: McpServer,
    used_in: UsedIn,
    is_offered: bool,
    network: Option<Network>,
}

pub(super) async fn to_add(
    gateway: &Gateway,
    caller: &Caller,
    asked: AddConnector,
) -> Result<(AddServer, Prepared)> {
    let mut new = what_is_new(gateway, caller, &asked).await?;
    if asked.key.is_none() {
        (new.server, new.network) = sign_ins::with_its_sign_in(gateway, None, new.server).await;
    }
    let New {
        name,
        server,
        is_for,
        keys,
        network,
    } = new;
    let its = ByHand {
        connector: asked.connector,
        name,
        server,
        used_in: is_for.map_or(asked.used_in, UsedIn::from),
        is_offered: matches!(asked.from, AddFrom::Offer { .. }),
        network,
    };
    let key = asked.key;
    Ok((
        AddServer::Hand(Box::new(its)),
        Prepared::ByHand { keys, key },
    ))
}

pub(super) fn next_of(view: &View, connector: ConnectorId) -> Option<Next> {
    let its = view.index().state.connectors.get(&connector)?;
    let secrets = view.secrets();
    let has = |name: &str| secrets.called(&connector_secret(connector, name)).is_some();
    Some(next(&its.server, has))
}

async fn what_is_new(gateway: &Gateway, caller: &Caller, asked: &AddConnector) -> Result<New> {
    match &asked.from {
        AddFrom::Typed { words } => {
            let unreadable = || {
                let why = match starts_with_a_variable(words) {
                    true => "leave out the variable, and set it as a key",
                    false => "that isn't a command or an address",
                };
                GatewayError::Worker(why.into())
            };
            let (name, server) = read(words).ok_or_else(unreadable)?;
            let (name, server) = match as_listed(&server) {
                Some((it, its)) => (it.name.to_owned(), its),
                None => (name, server),
            };
            Ok(New {
                name,
                server,
                is_for: None,
                keys: vec![],
                network: None,
            })
        }
        AddFrom::Offer { offer, place } => {
            if let Some((name, server)) = offers::known(offer, place.as_deref())? {
                return Ok(New {
                    name: name.to_owned(),
                    server,
                    is_for: None,
                    keys: vec![],
                    network: None,
                });
            }
            let taken = offers::take(gateway, caller, offer, asked.agreed).await?;
            Ok(from_a_device(taken))
        }
    }
}

fn from_a_device(taken: Taken) -> New {
    let Taken {
        found,
        worker,
        keys,
    } = taken;
    let is = ConnectorKey {
        since_ms: Some(now_ms()),
        from: Some(found.from),
        on: Some(worker),
    };
    let keys = keys.into_iter().map(|(name, value)| NewSecret {
        name,
        value,
        is: is.clone(),
        given: Given::From(worker),
    });
    New {
        name: found.offer.name,
        server: found.server,
        is_for: found.offer.is_for,
        keys: keys.collect(),
        network: None,
    }
}

fn with_what_was_given(
    called: &str,
    server: McpServer,
    mut keys: Vec<NewSecret>,
    key: Option<&NewKey>,
) -> Result<(McpServer, Vec<NewSecret>)> {
    let Some(NewKey { name, value }) = key else {
        return Ok((server, keys));
    };
    let value = value.0.trim();
    if value.is_empty() {
        return Err(GatewayError::Worker("that key is empty".into()));
    }
    let (server, secret) = with_key(called, server, name.as_deref())?;
    let value = as_sent(&server, &secret, value.to_owned());
    keys.retain(|its| its.name != secret);
    keys.push(NewSecret::by_you(secret, value, now_ms()));
    Ok((server, keys))
}

fn next(server: &McpServer, has: impl Fn(&str) -> bool) -> Next {
    if matches!(server, McpServer::Http { sign_in: true, .. }) {
        return Next::SignIn;
    }
    let mut keys = secrets(server).into_iter();
    if let Some(name) = keys.find(|name| !has(name)) {
        return Next::SetKey { name };
    }
    Next::Nothing
}

pub(super) fn a_free_name(settings: &Settings, name: &str, used_in: &UsedIn) -> String {
    free_name(name, |name| settings.is_called(name, used_in))
}

pub(super) fn save(
    step: &mut Step,
    its: ByHand,
    keys: Vec<NewSecret>,
    key: Option<&NewKey>,
) -> Result<Outcome> {
    let ByHand {
        connector,
        name,
        server,
        used_in,
        is_offered,
        network,
    } = its;
    if let Some(its) = step.settings().connectors.get(&connector) {
        return Ok(is_there(&its.name));
    }
    if step.is_gone(connector) {
        return Err(was_removed());
    }
    if is_offered && offers::is_yours(step.settings(), &server, &used_in) {
        return Err(GatewayError::Worker("you have that one already".into()));
    }
    let name = a_free_name(step.settings(), &name, &used_in);
    let (server, keys) = with_what_was_given(&name, server, keys, key)?;
    let outcome = is_there(&name);
    let url = match &server {
        McpServer::Http { url, .. } => url.clone(),
        McpServer::Command { .. } => String::new(),
    };
    step.set(&NewConnector {
        connector,
        name,
        server,
        used_in,
    })?;
    sign_ins::decides_network(step, connector, &url, network)?;
    for key in keys {
        keys::keep(step, connector, key)?;
    }
    Ok(outcome)
}

fn is_there(name: &str) -> Outcome {
    Outcome {
        says: format!("{name} is there"),
        renews_agent: false,
        awaits: None,
    }
}
