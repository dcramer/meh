pub(super) mod keys;
pub(super) mod signed_out;

use super::{
    Core, Gateway, GatewayError, Result,
    sign_in::{self, Attempt, Ended, NOT_OPEN, Session},
};
use crate::{
    now_ms,
    secrets::{connector_secret, connector_secrets, connector_sign_in, is_sign_in},
};
use meh_link::{
    api::{
        ConnectorKey, ConnectorSignIn, FinishSignIn, Lent, News, SignInStarted, SignedOut,
        StartSignIn, TakeSecrets, order,
    },
    place,
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use tokio::task::JoinHandle;

const SET_UP: &str = "set up a connector";

#[derive(Default)]
pub(super) struct SigningIn {
    open: HashMap<(DeviceId, ConnectorId), Attempt>,
    sign_outs: HashMap<ConnectorId, u64>,
}

impl SigningIn {
    fn sign_outs(&self, connector: ConnectorId) -> u64 {
        self.sign_outs.get(&connector).copied().unwrap_or_default()
    }

    fn sign_out(&mut self, connector: ConnectorId) {
        self.open.retain(|(_, its), _| *its != connector);
        *self.sign_outs.entry(connector).or_default() += 1;
    }
}

fn signed_out_meanwhile() -> GatewayError {
    sign_in::Error::Refused("you signed out meanwhile. Start again".into()).into()
}

impl Core {
    pub fn connectors_for(&self, worker: DeviceId) -> impl Iterator<Item = String> {
        let state = &self.index.state;
        let projects = state.projects.iter();
        let used: BTreeSet<ConnectorId> = projects
            .filter(|(id, _)| place::runs(&self.index, worker, **id).is_ok())
            .filter(|(id, _)| place::can_have(&self.index, worker, **id).is_ok())
            .flat_map(|(_, project)| project.connectors.iter().copied())
            .collect();
        used.into_iter()
            .filter_map(|id| Some((id, state.connectors.get(&id)?)))
            .flat_map(|(id, connector)| connector_secrets(id, connector))
    }

    pub fn secret_to_lend(&self, name: &str) -> Option<String> {
        let kept = self.secrets.get(name)?;
        if !is_sign_in(name) {
            return Some(kept);
        }
        let session = Session::read(&kept)?;
        let connectors = self.index.state.connectors.iter();
        let mut its = connectors.filter(|(id, _)| connector_sign_in(**id) == name);
        let is_for_this_server = its.any(|(_, connector)| {
            matches!(&connector.server, McpServer::Http { url, .. } if *url == session.server)
        });
        session
            .access()
            .filter(|_| is_for_this_server)
            .map(str::to_owned)
    }

    fn signed_in(&self) -> BTreeMap<ConnectorId, ConnectorSignIn> {
        let connectors = self.index.state.connectors.keys();
        connectors
            .filter_map(|id| {
                let session = Session::read(&self.secrets.get(&connector_sign_in(*id))?)?;
                let sign_in = ConnectorSignIn {
                    is_over: session.is_over(),
                    since_ms: session.since_ms,
                    scopes: session.scopes(),
                    who: session.who,
                    can_sign_out: true,
                };
                Some((*id, sign_in))
            })
            .collect()
    }

    fn connector_name(&self, id: ConnectorId) -> String {
        let connector = self.index.state.connectors.get(&id);
        connector.map_or_else(|| "a connector".into(), |connector| connector.name.clone())
    }
}

impl Gateway {
    pub(super) fn show_sign_ins(&self, core: &mut Core) {
        let (sign_ins, keys) = (core.signed_in(), core.connector_keys());
        let signed_out: BTreeSet<_> = core.signed_out.keys().copied().collect();
        let index = &mut core.index;
        if (&sign_ins, &keys, &signed_out) != (&index.sign_ins, &index.keys, &index.signed_out) {
            index.sign_ins.clone_from(&sign_ins);
            index.keys.clone_from(&keys);
            index.signed_out.clone_from(&signed_out);
            self.tell(News::SignIns {
                sign_ins,
                keys,
                signed_out,
            });
        }
    }

    pub(super) fn end_sign_in(&self, session: Session) -> JoinHandle<Option<Ended>> {
        let gateway = self.clone();
        tokio::spawn(async move {
            let ended = gateway.0.sign_ins.revoke(&session).await;
            let ended = ended.inspect_err(|error| {
                tracing::warn!("exception.message" = %error, "couldn't end a connector's sign-in");
            });
            ended.ok()
        })
    }

    pub fn set_connector_secret(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        core.only_clients(device, SET_UP)?;
        let own = connector_secret(connector, name);
        if value.is_empty() {
            core.new_secrets.remove(&own);
            core.secrets.set(&own, "")?;
        } else {
            let since_ms = Some(now_ms());
            core.new_keys.insert(
                own.clone(),
                ConnectorKey {
                    since_ms,
                    ..ConnectorKey::default()
                },
            );
            core.new_secrets.insert(own, value.to_owned());
        }
        let what = format!("set {name} for {}", core.connector_name(connector));
        self.audit(&mut core, device, &what, false);
        self.settle(&mut core)
    }

    pub async fn take_secrets(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        TakeSecrets {
            worker,
            found,
            from,
        }: TakeSecrets,
    ) -> Result<()> {
        self.changing()?.only_clients(device, SET_UP)?;
        let taken = self.order(worker, device, order::SecretsOfFound { found });
        let taken = taken.await?;
        let mut core = self.changing()?;
        let key = ConnectorKey {
            since_ms: Some(now_ms()),
            from: from.map(|from| from.chars().take(keys::LONGEST_FROM).collect()),
            on: Some(worker),
        };
        for (name, value) in taken {
            let own = connector_secret(connector, &name);
            core.new_keys.insert(own.clone(), key.clone());
            core.new_secrets.insert(own, value);
        }
        let from = core.device_name(worker);
        self.audit(
            &mut core,
            device,
            &format!("imported a connector from {from}"),
            false,
        );
        self.settle(&mut core)
    }

    pub async fn begin_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        start: StartSignIn,
    ) -> Result<SignInStarted> {
        let (url, sign_outs) = {
            let mut core = self.changing()?;
            core.only_clients(device, SET_UP)?;
            let sign_outs = core.signing_in.sign_outs(connector);
            let what = format!("started signing in to {}", core.connector_name(connector));
            self.audit(&mut core, device, &what, false);
            let found = core.index.state.connectors.get(&connector);
            match found.map(|connector| &connector.server) {
                Some(McpServer::Http { url, .. }) => (url.clone(), sign_outs),
                _ => return Err(GatewayError::Worker("there's nothing to sign in to".into())),
            }
        };
        let (url, attempt) = self.0.sign_ins.begin(&url, start.redirect).await?;
        let mut core = self.core();
        if core.signing_in.sign_outs(connector) != sign_outs {
            return Err(signed_out_meanwhile());
        }
        core.signing_in.open.insert((device, connector), attempt);
        Ok(SignInStarted { url })
    }

    pub async fn sign_out_of_connector(
        &self,
        device: DeviceId,
        connector: ConnectorId,
    ) -> Result<SignedOut> {
        let ending = {
            let mut core = self.changing()?;
            core.only_clients(device, SET_UP)?;
            let kept = core.secrets.get(&connector_sign_in(connector));
            core.secrets.set(&connector_sign_in(connector), "")?;
            core.signing_in.sign_out(connector);
            core.remember_signing_out(connector);
            let what = format!("signed out of {}", core.connector_name(connector));
            self.audit(&mut core, device, &what, false);
            self.tidy(&mut core);
            let session = kept.and_then(|kept| Session::read(&kept));
            session.map(|session| self.end_sign_in(session))
        };
        let ended = match ending {
            Some(ending) => ending.await.ok().flatten(),
            None => Some(Ended::There),
        };
        Ok(SignedOut {
            may_still_be_let_in: ended != Some(Ended::There),
        })
    }

    pub async fn finish_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        finish: FinishSignIn,
    ) -> Result<()> {
        let (attempt, sign_outs) = {
            let mut core = self.core();
            let attempt = core.signing_in.open.remove(&(device, connector));
            (attempt, core.signing_in.sign_outs(connector))
        };
        let attempt = attempt.ok_or_else(|| sign_in::Error::Refused(NOT_OPEN.into()))?;
        let session = self.0.sign_ins.finish(attempt, &finish.back).await?;
        let _one = self.0.renewing.lock().await;
        let mut core = self.changing()?;
        if !core.index.state.connectors.contains_key(&connector) {
            self.end_sign_in(session);
            return Err(sign_in::Error::Refused("that connector was removed".into()).into());
        }
        if core.signing_in.sign_outs(connector) != sign_outs {
            self.end_sign_in(session);
            return Err(signed_out_meanwhile());
        }
        let before = core.secrets.get(&connector_sign_in(connector));
        core.secrets
            .set(&connector_sign_in(connector), &session.kept())?;
        core.forget_signing_out(connector);
        if let Some(before) = before.and_then(|kept| Session::read(&kept)) {
            self.end_sign_in(before);
        }
        let what = format!("signed in to {}", core.connector_name(connector));
        self.audit(&mut core, device, &what, false);
        self.settle(&mut core)
    }

    pub async fn look_at_connector(
        &self,
        device: DeviceId,
        connector: ConnectorId,
    ) -> Result<Value> {
        let (worker, lent) = {
            let core = self.core();
            let found = core.index.state.connectors.get(&connector);
            let found =
                found.ok_or_else(|| GatewayError::Worker("that connector was removed".into()))?;
            let names = connector_secrets(connector, found);
            let lent = names.filter_map(|name| {
                let value = core.secret_to_lend(&name)?;
                Some((name, value))
            });
            let lent = Lent(lent.collect());
            let own = core.links.contains_key(&self.0.own).then_some(self.0.own);
            let other = || {
                let mut online = core.links.keys().copied();
                online.find(|worker| {
                    let mut all = core.connectors_for(*worker);
                    lent.0.is_empty() || all.any(|name| lent.0.contains_key(&name))
                })
            };
            let worker = own.or_else(other).ok_or_else(|| {
                GatewayError::Worker("none of your devices are online to try it".into())
            })?;
            (worker, lent)
        };
        let what = order::LookAtConnector { connector, lent };
        self.relay(worker, device, what).await
    }

    pub async fn renew_sign_ins(&self) {
        let _one = self.0.renewing.lock().await;
        let Ok(kept) = self.changing().map(|core| core.secrets.sign_ins()) else {
            return;
        };
        for (name, kept) in kept {
            let Some(mut session) = Session::read(&kept).filter(Session::needs_renewing) else {
                continue;
            };
            match self.0.sign_ins.renew(&mut session).await {
                Ok(()) => {}
                Err(sign_in::Error::Over) => session.end(),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't renew a connector's sign-in");
                    continue;
                }
            }
            let mut core = self.core();
            if core.secrets.get(&name).is_none() {
                self.end_sign_in(session);
                continue;
            }
            if let Err(error) = core.secrets.set(&name, &session.kept()) {
                meh_telemetry::report!(error, "couldn't save a connector's sign-in");
            }
            self.show_sign_ins(&mut core);
            core.lend();
        }
    }
}
