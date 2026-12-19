pub(super) mod keys;
pub(super) mod tools;

use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::secrets::{Given, SecretId},
    components::{agents, connectors},
    shared::access::Caller,
};
use crate::{mcp::Answer, now_ms, secrets::connector_secrets};
use meh_link::{
    api::{
        ConnectorKey, ConnectorUse, FinishSignIn, Hidden, Scope, SignInStarted, SignedOut,
        StartSignIn, TakeSecrets, connectors as api, mcp::AskConnector, order,
    },
    place,
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde_json::Value;

impl Core {
    pub fn connectors_for(&self, worker: DeviceId) -> impl Iterator<Item = String> {
        let connectors = self.index.state.connectors.iter();
        connectors
            .filter(|(_, connector)| connector.server.is_on_the_device())
            .filter(move |(id, _)| place::gets_connector(&self.index, worker, **id))
            .flat_map(|(id, connector)| connector_secrets(*id, connector))
    }

    pub fn secret_to_lend(&self, name: &str) -> Option<String> {
        connectors::to_lend(&self.index, &self.secrets, name)
    }

    fn gives_connector_keys(
        &mut self,
        by: &Caller,
        new: Vec<(SecretId, String)>,
        key: ConnectorKey,
        given: Given,
        what: String,
    ) -> Result<()> {
        let before = self.new_keys.clone();
        let names = new.iter().map(|(id, _)| (id.to_string(), key.clone()));
        self.new_keys.extend(names);
        let done = self.act(by, Keep::ForSure, |step| {
            for (id, value) in new {
                let secrets = step.secrets();
                secrets.set_once_its_named(&id, value, Some(given))?;
            }
            step.log(what);
            Ok(())
        });
        if done.is_err() {
            self.new_keys = before;
        }
        done
    }

    fn connector_name(&self, id: ConnectorId) -> String {
        let connector = self.index.state.connectors.get(&id);
        connector.map_or_else(|| "a connector".into(), |connector| connector.name.clone())
    }
}

impl Gateway {
    fn may_set_up(&self, device: DeviceId) -> Result<Caller> {
        self.changing()?.may(device, Scope::Admin)
    }

    pub fn set_connector_secret(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Admin)?;
        let name = name.to_owned();
        let what = format!("set {name} for {}", core.connector_name(connector));
        let id = SecretId::Connector { connector, name };
        if value.is_empty() {
            return core.act(&caller, Keep::ForSure, |step| {
                step.secrets().remove(&id);
                step.log(what);
                Ok(())
            });
        }
        let key = ConnectorKey {
            since_ms: Some(now_ms()),
            ..ConnectorKey::default()
        };
        let its = core.index.state.connectors.get(&connector);
        let value = match (its, &id) {
            (Some(its), SecretId::Connector { name, .. }) => {
                connectors::as_sent(&its.server, name, value.to_owned())
            }
            _ => value.to_owned(),
        };
        let new = [(id, value)];
        core.gives_connector_keys(&caller, new.into(), key, Given::ByYou, what)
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
        let caller = self.may_set_up(device)?;
        let taken = self.order(worker, device, order::SecretsOfFound { found });
        let taken = taken.await?;
        let mut core = self.changing()?;
        let key = ConnectorKey {
            since_ms: Some(now_ms()),
            from: from.map(|from| from.chars().take(keys::LONGEST_FROM).collect()),
            on: Some(worker),
        };
        let of = |name| SecretId::Connector { connector, name };
        let new = taken.into_iter().map(|(name, value)| (of(name), value));
        let what = format!("imported a connector from {}", core.device_name(worker));
        let given = Given::From(worker);
        core.gives_connector_keys(&caller, new.collect(), key, given, what)
    }

    pub async fn begin_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        StartSignIn { redirect }: StartSignIn,
    ) -> Result<SignInStarted> {
        let caller = self.may_set_up(device)?;
        let asked = api::StartSignIn {
            connector,
            redirect,
        };
        let api::SignInStarted { url } = connectors::start(self.clone(), caller, asked).await?;
        Ok(SignInStarted { url })
    }

    pub async fn finish_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        FinishSignIn { back }: FinishSignIn,
    ) -> Result<()> {
        let caller = self.may_set_up(device)?;
        let asked = api::FinishSignIn {
            connector,
            back: Hidden(back),
        };
        connectors::finish(self.clone(), caller, asked).await
    }

    pub async fn sign_out_of_connector(
        &self,
        device: DeviceId,
        connector: ConnectorId,
    ) -> Result<SignedOut> {
        let caller = self.may_set_up(device)?;
        let asked = api::SignOut { connector };
        let out = connectors::sign_out(self.clone(), caller, asked).await?;
        Ok(SignedOut {
            may_still_be_let_in: out.may_still_be_live,
        })
    }

    pub async fn look_at_connector(
        &self,
        device: DeviceId,
        connector: ConnectorId,
    ) -> Result<ConnectorUse> {
        let caller = self.may_set_up(device)?;
        if !self.index().state.connectors.contains_key(&connector) {
            return Err(GatewayError::Worker("that connector was removed".into()));
        }
        connectors::try_now(self, &caller, connector).await?;
        Ok(self.with(|core| connectors::how_it_did(&core.view(), connector)))
    }

    pub async fn ask_connector(
        &self,
        worker: DeviceId,
        asked: AskConnector,
        method: &str,
        params: Value,
    ) -> Answer {
        connectors::ask(self, worker, asked, method, params).await
    }

    pub async fn renew_sign_ins(&self) {
        agents::renew_now(self).await;
        connectors::renew_now(self).await;
    }
}
