pub(super) mod keys;
pub(super) mod signed_out;
pub(super) mod still_open;
pub(super) mod tools;

use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::secrets::{Given, SecretId},
    components::connectors,
    shared::access::Caller,
    sign_in::{self, Attempt, Ended, NOT_OPEN, Session},
};
use crate::{
    now_ms,
    secrets::{connector_secrets, connector_sign_in, is_sign_in},
};
use meh_link::{
    api::{
        ConnectorKey, ConnectorSignIn, FinishSignIn, Lent, News, Scope, SignInStarted, SignedOut,
        StartSignIn, TakeSecrets, order,
    },
    place,
    shared::McpServer,
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use still_open::Left;
use tokio::task::{JoinError, JoinHandle, JoinSet};
use tracing::Instrument;

#[derive(Default)]
pub(super) struct SigningIn {
    open: HashMap<(DeviceId, ConnectorId), Attempt>,
    sign_outs: HashMap<ConnectorId, u64>,
    exchanges: HashMap<u64, Exchange>,
    last_exchange: u64,
}

struct Exchange {
    connector: ConnectorId,
    left: Option<Left>,
}

impl SigningIn {
    fn sign_outs(&self, connector: ConnectorId) -> u64 {
        self.sign_outs.get(&connector).copied().unwrap_or_default()
    }

    fn sign_out(&mut self, connector: ConnectorId) {
        self.open.retain(|(_, its), _| *its != connector);
        *self.sign_outs.entry(connector).or_default() += 1;
    }

    pub(super) fn went(&mut self, device: DeviceId) {
        self.open.retain(|(by, _), _| *by != device);
    }

    fn exchanges(&mut self, connector: ConnectorId) -> u64 {
        self.last_exchange += 1;
        let left = None;
        let exchange = Exchange { connector, left };
        self.exchanges.insert(self.last_exchange, exchange);
        self.last_exchange
    }

    fn has_exchanged(&mut self, exchange: u64) -> Option<Left> {
        self.exchanges.remove(&exchange)?.left
    }
}

fn is_stopping(_: JoinError) -> GatewayError {
    GatewayError::Worker("your gateway is stopping".into())
}

fn signed_out_meanwhile() -> GatewayError {
    sign_in::Error::Refused("you signed out meanwhile. Start again".into()).into()
}

impl Core {
    pub fn connectors_for(&self, worker: DeviceId) -> impl Iterator<Item = String> {
        let connectors = self.index.state.connectors.iter();
        connectors
            .filter(move |(id, _)| place::gets_connector(&self.index, worker, **id))
            .flat_map(|(id, connector)| connector_secrets(*id, connector))
    }

    fn who_can_try(
        &self,
        connector: ConnectorId,
        own: DeviceId,
        needs_a_secret: bool,
    ) -> Vec<DeviceId> {
        let online: Vec<_> = self.links.keys().copied().collect();
        let gets_it = |id: &DeviceId| place::gets_connector(&self.index, *id, connector);
        let all: Vec<_> = online.iter().copied().filter(gets_it).collect();
        if !all.is_empty() {
            return all;
        }
        let own = online.iter().find(|id| **id == own);
        let other = || online.first().filter(|_| !needs_a_secret);
        own.or_else(other).copied().into_iter().collect()
    }

    pub fn secret_to_lend(&self, name: &str) -> Option<String> {
        let kept = self.secrets.called(name)?.reveal();
        if !is_sign_in(name) {
            return Some(kept.to_owned());
        }
        let session = Session::read(kept)?;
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
                let kept = self.secrets.called(&connector_sign_in(*id))?;
                let session = Session::read(kept.reveal())?;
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

    fn leave_open_what_is_under_way(&mut self, connector: ConnectorId) {
        let all = self.signing_in.exchanges.iter();
        let its = all.filter(|(_, it)| it.connector == connector && it.left.is_none());
        for exchange in its.map(|(id, _)| *id).collect::<Vec<_>>() {
            let left = self.leave_open_until(connector, None);
            if let Some(it) = self.signing_in.exchanges.get_mut(&exchange) {
                it.left = left;
            }
        }
    }

    fn got_nothing(&mut self, left: Option<Left>, why: &sign_in::Error) {
        let nobody_knows = matches!(why, sign_in::Error::Unreachable(_));
        if let Some(left) = left.filter(|_| !nobody_knows) {
            self.is_ended(left);
        }
    }

    fn got_too_late(
        &mut self,
        connector: Option<ConnectorId>,
        left: Option<Left>,
        session: &Session,
    ) -> Option<Left> {
        let now_known = self.leave_open(connector, session);
        if let Some(left) = left {
            self.is_ended(left);
        }
        now_known
    }

    fn keep_sign_in(
        &mut self,
        device: DeviceId,
        connector: ConnectorId,
        sign_outs: u64,
        session: &Session,
    ) -> Result<()> {
        self.access.is_the_gateway()?;
        let caller = self.may(device, Scope::Admin)?;
        if !self.index.state.connectors.contains_key(&connector) {
            return Err(sign_in::Error::Refused("that connector was removed".into()).into());
        }
        if self.signing_in.sign_outs(connector) != sign_outs {
            return Err(signed_out_meanwhile());
        }
        let what = format!("signed in to {}", self.connector_name(connector));
        self.sign_in(&caller, connector, session.kept(), what)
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
    pub(super) fn show_sign_ins(&self, core: &mut Core) {
        let (sign_ins, keys) = (core.signed_in(), core.connector_keys());
        let signed_out: BTreeSet<_> = core.signed_out.keys().copied().collect();
        let may_still_be_let_in = core.may_still_be_let_in();
        let index = &core.index;
        let new = (&sign_ins, &keys, &signed_out, &may_still_be_let_in);
        let old = (
            &index.sign_ins,
            &index.keys,
            &index.signed_out,
            &index.may_still_be_let_in,
        );
        if new != old {
            let news = News::SignIns {
                sign_ins,
                keys,
                signed_out,
                may_still_be_let_in,
            };
            core.index.show(news);
        }
        connectors::follow(&mut core.view());
    }

    pub(super) fn end_sign_in(&self, session: Session, left: Option<Left>) -> JoinHandle<()> {
        let gateway = self.clone();
        tokio::spawn(async move {
            if session.still_open(now_ms()).is_none() {
                return;
            }
            match gateway.0.sign_ins.revoke(&session).await {
                Ok(Ended::There) => {
                    let mut core = gateway.core();
                    left.into_iter().for_each(|left| core.is_ended(left));
                    gateway.show_sign_ins(&mut core);
                }
                Ok(Ended::OnlyHere) => {}
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't end a connector's sign-in");
                }
            }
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
        let caller = self.changing()?.may(device, Scope::Admin)?;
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
        start: StartSignIn,
    ) -> Result<SignInStarted> {
        let (url, sign_outs) = {
            let mut core = self.changing()?;
            core.may(device, Scope::Admin)?;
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
            let caller = core.may(device, Scope::Admin)?;
            let id = SecretId::SignIn { connector };
            let kept = core.secrets.get(&id);
            let session = kept.and_then(|kept| Session::read(kept.reveal()));
            let left = session
                .as_ref()
                .and_then(|session| core.leave_open(Some(connector), session));
            let what = format!("signed out of {}", core.connector_name(connector));
            if let Err(error) = core.sign_out(&caller, connector, what) {
                left.into_iter().for_each(|left| core.is_ended(left));
                return Err(error);
            }
            core.leave_open_what_is_under_way(connector);
            core.signing_in.sign_out(connector);
            self.show_sign_ins(&mut core);
            session.map(|session| self.end_sign_in(session, left))
        };
        if let Some(ending) = ending {
            let _ = ending.await;
        }
        let open = self.core().may_still_be_let_in();
        Ok(SignedOut {
            may_still_be_let_in: open.contains(&connector),
        })
    }

    pub async fn finish_sign_in(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        finish: FinishSignIn,
    ) -> Result<()> {
        let gateway = self.clone();
        let finishing = async move { gateway.finish_or_end_it(device, connector, finish).await };
        let outlasts_who_asked = tokio::spawn(finishing.in_current_span());
        outlasts_who_asked.await.map_err(is_stopping)?
    }

    async fn finish_or_end_it(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        finish: FinishSignIn,
    ) -> Result<()> {
        let (attempt, sign_outs, exchange) = {
            let mut core = self.core();
            let attempt = core.signing_in.open.remove(&(device, connector));
            let attempt = attempt.ok_or_else(|| sign_in::Error::Refused(NOT_OPEN.into()))?;
            let sign_outs = core.signing_in.sign_outs(connector);
            (attempt, sign_outs, core.signing_in.exchanges(connector))
        };
        let finished = self.0.sign_ins.finish(attempt, &finish.back).await;
        let _one = self.0.renewing.lock().await;
        let mut core = self.core();
        let left = core.signing_in.has_exchanged(exchange);
        let session = match finished {
            Ok(session) => session,
            Err(why) => {
                core.got_nothing(left, &why);
                self.show_sign_ins(&mut core);
                return Err(why.into());
            }
        };
        let before = core.secrets.get(&SecretId::SignIn { connector });
        let before = before.and_then(|kept| Session::read(kept.reveal()));
        if let Err(why) = core.keep_sign_in(device, connector, sign_outs, &session) {
            let left = core.got_too_late(Some(connector), left, &session);
            self.show_sign_ins(&mut core);
            self.end_sign_in(session, left);
            return Err(why);
        }
        if let Some(before) = before {
            let left = core.leave_open(Some(connector), &before);
            self.end_sign_in(before, left);
        }
        self.show_sign_ins(&mut core);
        Ok(())
    }

    pub async fn look_at_connector(
        &self,
        device: DeviceId,
        connector: ConnectorId,
    ) -> Result<Value> {
        let (workers, lent) = {
            let core = self.core();
            core.may(device, Scope::Admin)?;
            let found = core.index.state.connectors.get(&connector);
            let found =
                found.ok_or_else(|| GatewayError::Worker("that connector was removed".into()))?;
            let names = connector_secrets(connector, found);
            let lent = names.filter_map(|name| {
                let value = core.secret_to_lend(&name)?;
                Some((name, value))
            });
            let lent = Lent(lent.collect());
            let workers = core.who_can_try(connector, self.0.own, !lent.0.is_empty());
            (workers, lent)
        };
        let gateway = self.clone();
        let looks = async move { gateway.look_on(device, connector, workers, lent).await };
        let outlasts_who_asked = tokio::spawn(looks.in_current_span());
        outlasts_who_asked.await.map_err(is_stopping)?
    }

    async fn look_on(
        &self,
        device: DeviceId,
        connector: ConnectorId,
        workers: Vec<DeviceId>,
        lent: Lent,
    ) -> Result<Value> {
        connectors::is_tried(&mut self.core().view(), connector, &workers);
        let mut looking = JoinSet::new();
        for worker in workers {
            let (gateway, lent) = (self.clone(), lent.clone());
            let what = order::LookAtConnector { connector, lent };
            let looks = async move {
                let looked = gateway.relay(worker, device, what).await;
                connectors::was_tried(&mut gateway.core().view(), connector, worker);
                looked
            };
            looking.spawn(looks.in_current_span());
        }
        let looked = looking.join_all().await;
        let nobody = GatewayError::Worker("none of your devices are online to try it".into());
        let looked = looked.into_iter().reduce(|first, other| first.or(other));
        let looked = looked.unwrap_or(Err(nobody));
        if let Err(why) = &looked {
            connectors::couldnt_try(&mut self.core().view(), connector, &why.to_string());
        }
        looked
    }

    pub async fn renew_sign_ins(&self) {
        let _one = self.0.renewing.lock().await;
        let Ok(kept) = self.changing().map(|core| core.secrets.sign_ins()) else {
            return;
        };
        for (name, kept) in kept {
            let Some(mut session) = Session::read(kept.reveal()).filter(Session::needs_renewing)
            else {
                continue;
            };
            let (connector, exchange) = {
                let mut core = self.core();
                let connector = core.connector_signed_in_as(&name);
                let exchange = connector.map(|id| core.signing_in.exchanges(id));
                (connector, exchange)
            };
            let renewed = self.0.sign_ins.renew(&mut session).await;
            let mut core = self.core();
            let left = exchange.and_then(|it| core.signing_in.has_exchanged(it));
            match renewed {
                Ok(()) => {}
                Err(sign_in::Error::Over) => session.end(),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't renew a connector's sign-in");
                    core.got_nothing(left, &error);
                    self.show_sign_ins(&mut core);
                    continue;
                }
            }
            if core.secrets.called(&name).is_none() {
                let left = core.got_too_late(connector, left, &session);
                self.show_sign_ins(&mut core);
                self.end_sign_in(session, left);
                continue;
            }
            if let Err(error) = core.renewed(&name, session.kept()) {
                meh_telemetry::report!(error, "couldn't save a connector's sign-in");
            }
            self.show_sign_ins(&mut core);
        }
        self.show_sign_ins(&mut self.core());
    }
}
