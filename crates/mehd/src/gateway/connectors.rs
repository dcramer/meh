use super::{
    Core, Gateway, GatewayError, Result,
    sign_in::{self, Session},
};
use crate::secrets::{connector_secret, connector_secrets, connector_sign_in, is_sign_in};
use meh_link::{
    api::{
        ConnectorSignIn, FinishSignIn, Lent, News, SignInStarted, StartSignIn, TakeSecrets, What,
    },
    place,
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const NOT_OPEN: &str = "that sign-in isn't open any more. Start again";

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
                    who: session.who,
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
        let sign_ins = core.signed_in();
        if sign_ins != core.index.sign_ins {
            core.index.sign_ins.clone_from(&sign_ins);
            self.tell(News::SignIns { sign_ins });
        }
    }

    pub(super) fn end_sign_in(&self, session: Session) {
        let gateway = self.clone();
        tokio::spawn(async move {
            if let Err(error) = gateway.0.sign_ins.revoke(&session).await {
                tracing::warn!("exception.message" = %error, "couldn't end a connector's sign-in");
            }
        });
    }

    pub fn set_connector_secret(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        let own = connector_secret(connector, name);
        if value.is_empty() {
            core.new_secrets.remove(&own);
            core.secrets.set(&own, "")?;
        } else {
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
        TakeSecrets { worker, found }: TakeSecrets,
    ) -> Result<()> {
        let taken = self.order(worker, device, What::SecretsOfFound { found });
        let taken: BTreeMap<String, String> = serde_json::from_value(taken.await?)
            .map_err(|_| GatewayError::Worker("that device answered something else".into()))?;
        let mut core = self.changing()?;
        for (name, value) in taken {
            core.new_secrets
                .insert(connector_secret(connector, &name), value);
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
        let url = {
            let mut core = self.changing()?;
            let what = format!("started signing in to {}", core.connector_name(connector));
            self.audit(&mut core, device, &what, false);
            let found = core.index.state.connectors.get(&connector);
            match found.map(|connector| &connector.server) {
                Some(McpServer::Http { url, .. }) => url.clone(),
                _ => return Err(GatewayError::Worker("there's nothing to sign in to".into())),
            }
        };
        let (url, attempt) = self.0.sign_ins.begin(&url, start.redirect).await?;
        self.core().signing_in.insert((device, connector), attempt);
        Ok(SignInStarted { url })
    }

    pub async fn finish_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        finish: FinishSignIn,
    ) -> Result<()> {
        let attempt = self.core().signing_in.remove(&(device, connector));
        let attempt = attempt.ok_or_else(|| sign_in::Error::Refused(NOT_OPEN.into()))?;
        let session = self.0.sign_ins.finish(attempt, &finish.back).await?;
        let _one = self.0.renewing.lock().await;
        let mut core = self.changing()?;
        if !core.index.state.connectors.contains_key(&connector) {
            self.end_sign_in(session);
            return Err(sign_in::Error::Refused("that connector was removed".into()).into());
        }
        let before = core.secrets.get(&connector_sign_in(connector));
        core.secrets
            .set(&connector_sign_in(connector), &session.kept())?;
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
                GatewayError::Worker("none of your devices is online to try it".into())
            })?;
            (worker, lent)
        };
        let what = What::LookAtConnector { connector, lent };
        self.order(worker, device, what).await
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
                tracing::error!("exception.message" = %error, "couldn't save a connector's sign-in");
            }
            self.show_sign_ins(&mut core);
            core.lend();
        }
    }
}
