#[cfg(test)]
pub(super) mod tests;

use super::{State, servers::as_sent, trying, was_removed, whose_is};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View,
        base::{
            Tx,
            kept::{self, KeptKind},
            secrets::{Given, SecretId, Secrets},
        },
        shared::{access::Caller, servers::with_key},
    },
    secrets::{connector_secret, server_secrets},
};
use meh_link::{
    api::{
        Hidden, Index,
        connectors::{RemoveConnectorKey, SetConnectorKey},
    },
    servers::secrets,
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Keys = BTreeMap<String, ConnectorKey>;
pub(super) type ConnectorKeys = BTreeMap<ConnectorId, Keys>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::gateway) struct ConnectorKey {
    pub(super) since_ms: Option<u64>,
    pub(super) from: Option<String>,
    pub(super) on: Option<DeviceId>,
}

pub(super) struct NewSecret {
    pub(super) name: String,
    pub(super) value: String,
    pub(super) is: ConnectorKey,
    pub(super) given: Given,
}

impl NewSecret {
    pub(super) fn by_you(name: String, value: String, now_ms: u64) -> Self {
        let is = ConnectorKey {
            since_ms: Some(now_ms),
            ..ConnectorKey::default()
        };
        let given = Given::ByYou;
        Self {
            name,
            value,
            is,
            given,
        }
    }
}

pub(super) fn load(tx: &Tx) -> Result<Keys> {
    Ok(kept::kept(tx, KeptKind::ConnectorKey)?)
}

pub(super) fn shown(index: &Index, secrets: &Secrets, keys: &Keys) -> ConnectorKeys {
    let connectors = index.state.connectors.iter();
    let connectors = connectors.filter_map(|(id, connector)| {
        let wanted = server_secrets(&connector.server);
        let held = wanted.values().filter_map(|secret| {
            let own = connector_secret(*id, secret);
            secrets.called(&own)?;
            let key = keys.get(&own).cloned().unwrap_or_default();
            Some((secret.clone(), key))
        });
        (!wanted.is_empty()).then(|| (*id, held.collect()))
    });
    connectors.collect()
}

pub(super) fn keep(step: &mut Step, connector: ConnectorId, key: NewSecret) -> Result<()> {
    let NewSecret {
        name,
        value,
        is,
        given,
    } = key;
    let id = SecretId::Connector { connector, name };
    step.secrets().set(&id, value, Some(given))?;
    kept::keep(step.tx(), KeptKind::ConnectorKey, &id, Some(&is))?;
    step.change(move |state: &mut State| drop(state.keys.insert(id.to_string(), is)));
    Ok(())
}

fn leave_behind(step: &mut Step) {
    let before = &step.index().state.connectors;
    let now = &step.settings().connectors;
    let leads_elsewhere = before.iter().filter(|(id, was)| {
        let is = now.get(id);
        is.is_some_and(|is| is.server.mark() != was.server.mark())
    });
    let keys = leads_elsewhere.flat_map(|(id, was)| {
        let connector = *id;
        let all = server_secrets(&was.server).into_values();
        all.map(move |name| SecretId::Connector { connector, name })
    });
    for key in keys.collect::<Vec<_>>() {
        step.secrets().remove(&key);
    }
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    leave_behind(step);
    let connectors = step.settings().connectors.iter();
    let named = connectors.flat_map(|(id, connector)| {
        let all = server_secrets(&connector.server).into_values();
        all.map(|secret| connector_secret(*id, &secret))
    });
    let named: BTreeSet<_> = named.collect();
    let unread = step.unread();
    let keys = &step.mine::<State>().keys;
    let gone = keys.keys().filter(|name| {
        let is_held = step.has_secret(name);
        let of_unread = whose_is(name).is_some_and(|whose| unread.contains(&whose));
        !of_unread && (!named.contains(*name) || !is_held)
    });
    for name in gone.cloned().collect::<Vec<_>>() {
        kept::keep(
            step.tx(),
            KeptKind::ConnectorKey,
            &name,
            None::<&ConnectorKey>,
        )?;
        step.change(move |state: &mut State| drop(state.keys.remove(&name)));
    }
    Ok(())
}

pub(super) fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let keys = step.mine::<State>().keys.iter();
    let from_it: Vec<_> = keys
        .filter(|(_, key)| key.on == Some(old))
        .map(|(name, key)| (name.clone(), key.clone()))
        .collect();
    for (name, key) in from_it {
        let on = Some(new);
        let key = ConnectorKey { on, ..key };
        kept::keep(step.tx(), KeptKind::ConnectorKey, &name, Some(&key))?;
        step.change(move |state: &mut State| drop(state.keys.insert(name, key)));
    }
    Ok(())
}

fn there(step: &Step, connector: ConnectorId) -> Result<(String, McpServer)> {
    let its = step.settings().connectors.get(&connector);
    let its = its.ok_or_else(was_removed)?;
    Ok((its.name.clone(), its.server.clone()))
}

pub(super) fn set(step: &mut Step, connector: ConnectorId, name: &str, value: &str) -> Result<()> {
    let value = value.trim();
    if value.is_empty() {
        return Err(GatewayError::Worker("that key is empty".into()));
    }
    let (called, before) = there(step, connector)?;
    let (server, secret) = match secrets(&before).iter().any(|its| its == name) {
        true => (before.clone(), name.to_owned()),
        false => with_key(&called, before.clone(), Some(name))?,
    };
    let value = as_sent(&server, &secret, value.to_owned());
    if server != before {
        step.edit(|state| {
            if let Some(its) = state.connectors.get_mut(&connector) {
                its.server = server;
            }
            Ok(())
        })?;
    }
    step.log(format!("set {secret} for {called}"));
    let key = NewSecret::by_you(secret, value, step.now_ms());
    keep(step, connector, key)
}

pub(super) async fn set_connector_key(
    gateway: Gateway,
    caller: Caller,
    asked: SetConnectorKey,
) -> Result<()> {
    let SetConnectorKey {
        connector,
        name,
        value: Hidden(value),
    } = asked;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            set(step, connector, &name, &value)?;
            step.edit(|state| {
                state.brings_back_skills(connector.into());
                Ok(())
            })
        })?;
        trying::again(&mut core.view(), &caller, connector.into());
        Ok(())
    })
}

pub(super) async fn remove_connector_key(
    gateway: Gateway,
    caller: Caller,
    asked: RemoveConnectorKey,
) -> Result<()> {
    let RemoveConnectorKey { connector, name } = asked;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let (called, server) = there(step, connector)?;
            if !secrets(&server).contains(&name) {
                return Err(GatewayError::Worker("it has no key called that".into()));
            }
            step.log(format!("removed {name} from {called}"));
            step.secrets()
                .remove(&SecretId::Connector { connector, name });
            Ok(())
        })
    })
}

pub(super) fn all(view: &View) -> ConnectorKeys {
    shown(view.index(), view.secrets(), &view.mine::<State>().keys)
}
