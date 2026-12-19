#[cfg(test)]
mod tests;

use super::{
    State,
    offers::{self, Taken},
    servers::{as_listed, as_sent, free_name, read},
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View,
        base::{
            db,
            secrets::{Given, SecretId},
        },
        shared::access::Caller,
    },
    now_ms,
};
use meh_link::{
    api::{
        ConnectorKey, Scope,
        connectors::{AddConnector, AddFrom, Added, NewConnector, NewKey, Next},
    },
    servers::{AUTHORIZATION, secrets},
    shared::{McpServer, State as Settings},
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeSet;

pub(in crate::gateway) const KEY: &str = "connector_key";
const LONGEST_NAME_OF_A_KEY: usize = 200;

struct New {
    name: String,
    server: McpServer,
    group: Option<String>,
    is_offered: bool,
    keys: Vec<NewSecret>,
}

struct NewSecret {
    name: String,
    value: String,
    is: ConnectorKey,
    given: Given,
}

pub async fn add_connector(gateway: Gateway, caller: Caller, asked: AddConnector) -> Result<Added> {
    let id = asked.connector;
    if let Some(next) = gateway.with(|core| next_of(&core.view(), id)) {
        return Ok(Added { next });
    }
    let new = what_is_new(&gateway, &caller, &asked).await?;
    let caller = gateway.lets_in(caller.device(), &[Scope::Admin])?;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let next = add(step, &asked, new)?;
            Ok(Added { next })
        })
    })
}

fn next_of(view: &View, connector: ConnectorId) -> Option<Next> {
    let index = view.index();
    let its = index.state.connectors.get(&connector)?;
    let keys = index.keys.get(&connector);
    let has = |name: &str| keys.is_some_and(|keys| keys.contains_key(name));
    Some(next(&its.server, has))
}

async fn what_is_new(gateway: &Gateway, caller: &Caller, asked: &AddConnector) -> Result<New> {
    match &asked.from {
        AddFrom::Typed { words } => {
            let (name, server) = read(words)
                .ok_or_else(|| GatewayError::Worker("that isn't a command or an address".into()))?;
            let (name, server) = match as_listed(&server) {
                Some((it, its)) => (it.name.to_owned(), its),
                None => (name, server),
            };
            Ok(New {
                name,
                server,
                group: None,
                is_offered: false,
                keys: vec![],
            })
        }
        AddFrom::Offer { offer, place } => {
            if let Some((name, server)) = offers::known(offer, place.as_deref())? {
                return Ok(New {
                    name: name.to_owned(),
                    server,
                    group: None,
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
        group: found.offer.group,
        is_offered: true,
        keys: keys.collect(),
    }
}

fn can_be_a_header(name: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    name.chars().all(is_fine)
}

fn can_be_a_variable(name: &str) -> bool {
    !name.contains('=') && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(super) fn with_key(
    connector: &str,
    mut server: McpServer,
    typed: Option<&str>,
) -> Result<(McpServer, String)> {
    let refused = |why: &str| Err(GatewayError::Worker(why.into()));
    let is_short = |name: &str| !name.is_empty() && name.len() <= LONGEST_NAME_OF_A_KEY;
    let secret = match &mut server {
        McpServer::Command { secrets, .. } => {
            let Some(name) = typed.map(str::trim).filter(|name| !name.is_empty()) else {
                return refused("say which variable the key goes in");
            };
            if !is_short(name) || !can_be_a_variable(name) {
                return refused("that can't be the name of a variable");
            }
            if !secrets.iter().any(|its| its == name) {
                secrets.push(name.to_owned());
            }
            name.to_owned()
        }
        McpServer::Http {
            secrets, sign_in, ..
        } => {
            let name = typed.map_or(AUTHORIZATION, str::trim);
            if !is_short(name) || !can_be_a_header(name) {
                return refused("that can't be the name of a header");
            }
            *sign_in = false;
            let its = secrets
                .iter()
                .find(|(its, _)| its.eq_ignore_ascii_case(name));
            match its {
                Some((_, held)) => held.clone(),
                None => {
                    let held = format!("{connector} {name}");
                    secrets.insert(name.to_owned(), held.clone());
                    held
                }
            }
        }
    };
    Ok((server, secret))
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
    keys.push(NewSecret {
        name: secret,
        value,
        is: ConnectorKey {
            since_ms: Some(now_ms()),
            ..ConnectorKey::default()
        },
        given: Given::ByYou,
    });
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
    match super::servers::takes_a_token(server) && secrets(server).is_empty() {
        true => Next::SetKey {
            name: AUTHORIZATION.to_owned(),
        },
        false => Next::Nothing,
    }
}

pub(super) fn a_free_name(settings: &Settings, name: &str) -> String {
    let taken = settings.connectors.values();
    let taken: BTreeSet<_> = taken.map(|it| it.name.to_lowercase()).collect();
    free_name(name, |name| taken.contains(&name.to_lowercase()))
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
    if new.is_offered && offers::is_yours(step.settings(), &new.server) {
        return Err(GatewayError::Worker("you have that one already".into()));
    }
    let new = New {
        name: a_free_name(step.settings(), &new.name),
        ..new
    };
    let New {
        name,
        server,
        group,
        keys,
        ..
    } = with_what_was_given(new, asked.key.as_ref())?;
    let has: BTreeSet<_> = keys.iter().map(|key| key.name.clone()).collect();
    let next = next(&server, |name| has.contains(name));
    step.set(&NewConnector {
        connector,
        name,
        server,
        group: group.or_else(|| asked.group.clone()),
    })?;
    for key in keys {
        keep_key(step, connector, key)?;
    }
    Ok(next)
}

fn keep_key(step: &mut Step, connector: ConnectorId, key: NewSecret) -> Result<()> {
    let NewSecret {
        name,
        value,
        is,
        given,
    } = key;
    let id = SecretId::Connector { connector, name };
    step.secrets().set(&id, value, Some(given))?;
    db::keep(step.tx(), KEY, &id, Some(&is))?;
    step.change(move |state: &mut State| drop(state.keys.insert(id.to_string(), is)));
    Ok(())
}
