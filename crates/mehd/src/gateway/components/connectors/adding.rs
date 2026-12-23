#[cfg(test)]
mod tests;

use super::{
    keys::{self, ConnectorKey, NewSecret},
    offers::{self, Taken},
    servers::{as_listed, as_sent, free_name, read, starts_with_a_variable},
    trying,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View,
        base::secrets::{Given, SecretId},
        shared::{access::Caller, servers::with_key, sign_ins},
    },
    now_ms,
};
use meh_link::{
    api::{
        Scope,
        connectors::{AddConnector, AddFrom, Added, NewConnector, NewKey, Next},
    },
    servers::secrets,
    shared::{For, McpServer, State as Settings, UsedIn},
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeSet;

struct New {
    name: String,
    server: McpServer,
    is_for: Option<For>,
    is_offered: bool,
    keys: Vec<NewSecret>,
}

pub async fn add_connector(gateway: Gateway, caller: Caller, asked: AddConnector) -> Result<Added> {
    let id = asked.connector;
    if let Some(next) = gateway.with(|core| next_of(&core.view(), id)) {
        return Ok(Added { next });
    }
    let mut new = what_is_new(&gateway, &caller, &asked).await?;
    if asked.key.is_none() {
        new.server = sign_ins::with_its_sign_in(&gateway, new.server).await;
    }
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
    gateway.with(|core| {
        let next = core.act(&caller, Keep::ForSure, |step| add(step, &asked, new))?;
        if next != Next::SignIn {
            trying::again(&mut core.view(), &caller, id.into());
        }
        Ok(Added { next })
    })
}

fn next_of(view: &View, connector: ConnectorId) -> Option<Next> {
    let index = view.index();
    let its = index.state.connectors.get(&connector)?;
    let keys = keys::all(view);
    let keys = keys.get(&connector);
    let has = |name: &str| keys.is_some_and(|keys| keys.contains_key(name));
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
                is_offered: false,
                keys: vec![],
            })
        }
        AddFrom::Offer { offer, place } => {
            if let Some((name, server)) = offers::known(offer, place.as_deref())? {
                return Ok(New {
                    name: name.to_owned(),
                    server,
                    is_for: None,
                    is_offered: true,
                    keys: vec![],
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
        is_offered: true,
        keys: keys.collect(),
    }
}

fn with_what_was_given(new: New, key: Option<&NewKey>) -> Result<New> {
    let Some(NewKey { name, value }) = key else {
        return Ok(new);
    };
    let value = value.0.trim();
    if value.is_empty() {
        return Err(GatewayError::Worker("that key is empty".into()));
    }
    let (server, secret) = with_key(&new.name, new.server, name.as_deref())?;
    let value = as_sent(&server, &secret, value.to_owned());
    let mut keys = new.keys;
    keys.retain(|its| its.name != secret);
    keys.push(NewSecret::by_you(secret, value, now_ms()));
    Ok(New {
        server,
        keys,
        ..new
    })
}

fn next(server: &McpServer, mut has: impl FnMut(&str) -> bool) -> Next {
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

fn add(step: &mut Step, asked: &AddConnector, new: New) -> Result<Next> {
    let connector = asked.connector;
    if let Some(its) = step.settings().connectors.get(&connector) {
        let server = its.server.clone();
        return Ok(next(&server, |name| {
            let name = name.to_owned();
            let id = SecretId::Connector { connector, name };
            step.secrets().get(&id).is_some()
        }));
    }
    if step.is_gone(connector) {
        return Err(GatewayError::Worker("that connector was removed".into()));
    }
    let used_in = new.is_for.clone().map(UsedIn::from);
    let used_in = used_in.unwrap_or_else(|| asked.used_in.clone());
    if new.is_offered && offers::is_yours(step.settings(), &new.server, &used_in) {
        return Err(GatewayError::Worker("you have that one already".into()));
    }
    let new = New {
        name: a_free_name(step.settings(), &new.name, &used_in),
        ..new
    };
    let New {
        name, server, keys, ..
    } = with_what_was_given(new, asked.key.as_ref())?;
    let has: BTreeSet<_> = keys.iter().map(|key| key.name.clone()).collect();
    let next = next(&server, |name| has.contains(name));
    step.set(&NewConnector {
        connector,
        name,
        server,
        used_in,
    })?;
    for key in keys {
        keys::keep(step, connector, key)?;
    }
    Ok(next)
}
