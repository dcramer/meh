use super::{
    serving, sign_ins,
    state::{couldnt_try, is_tried, isnt_tried, was_tried},
    was_removed,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Result, View,
        base::work::{Asking, Did, Every, Failed, Job, Next},
        shared::access::Caller,
    },
    now_ms,
    secrets::connector_secrets,
};
use meh_link::{
    api::{
        Lent, Scope,
        connectors::{ConnectorState, TryConnector},
        order::LookAtConnector,
        work::{Key, Kind},
    },
    place,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::time::Duration;
use tokio::task::JoinSet;
use tracing::Instrument;

const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);
const LONGEST: Duration = Duration::from_secs(16 * 60);

fn key(connector: ConnectorId, by: DeviceId) -> Key {
    Key::new(Kind::TriedConnectors, format!("{connector}/{by}"))
}

fn whose(which: &str) -> Option<(ConnectorId, DeviceId)> {
    let (connector, by) = which.split_once('/')?;
    Some((connector.parse().ok()?, by.parse().ok()?))
}

fn wanted(view: &mut View, by: DeviceId, connector: ConnectorId) -> Key {
    let key = key(connector, by);
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, tries));
    key
}

pub(super) fn again(view: &mut View, caller: &Caller, connector: ConnectorId) {
    let by = caller.device();
    if serving::of(&view.index().state, connector).is_some() {
        return looks_soon(view, by, connector);
    }
    let key = wanted(view, by, connector);
    view.work(|work| work.again(&key));
    let _ = begins(view, connector, by);
}

fn looks_soon(view: &mut View, by: DeviceId, connector: ConnectorId) {
    let key = wanted(view, by, connector);
    view.work(|work| work.again(&key));
    let own = view.own();
    is_tried(view, connector, by, &[own]);
}

pub(super) fn looks_later(view: &mut View, connector: ConnectorId) {
    let own = view.own();
    looks_soon(view, own, connector);
}

pub(super) fn whats_unknown(view: &mut View) {
    for connector in serving::unknown(view) {
        looks_later(view, connector);
    }
}

pub(super) fn now(view: &mut View, caller: &Caller, connector: ConnectorId) -> Asking {
    let key = wanted(view, caller.device(), connector);
    view.work(|work| work.now(&key, now_ms()))
}

fn who_can(view: &View, connector: ConnectorId, needs_a_secret: bool) -> Vec<DeviceId> {
    let online = view.linked();
    let may_try = |id: &DeviceId| place::may_try_connector(view.index(), *id, connector);
    let all: Vec<_> = online.iter().copied().filter(may_try).collect();
    if !all.is_empty() {
        return all;
    }
    let state = &view.index().state;
    let Some(its) = state.connectors.get(&connector) else {
        return vec![];
    };
    let could_get_it = |id: &&DeviceId| {
        let device = state.devices.get(*id);
        device.is_some_and(|device| place::could_get_connector(device, its))
    };
    let mut others = online.iter().filter(could_get_it);
    let own = others.clone().find(|id| **id == view.own());
    let other = || others.next().filter(|_| !needs_a_secret);
    own.or_else(other).copied().into_iter().collect()
}

fn lent(view: &View, connector: ConnectorId) -> Result<Lent> {
    let its = view.index().state.connectors.get(&connector);
    let its = its.ok_or_else(was_removed)?;
    if !its.server.is_on_the_device() {
        return Err(GatewayError::Worker("it changed. Check again".into()));
    }
    let lent = connector_secrets(connector, its).filter_map(|name| {
        let value = sign_ins::to_lend(view.index(), view.secrets(), &name)?;
        Some((name, value))
    });
    Ok(Lent(lent.collect()))
}

fn begins(view: &mut View, connector: ConnectorId, by: DeviceId) -> Result<(Vec<DeviceId>, Lent)> {
    let lent = lent(view, connector)?;
    let workers = who_can(view, connector, !lent.0.is_empty());
    is_tried(view, connector, by, &workers);
    Ok((workers, lent))
}

async fn tries(gateway: Gateway, which: String) -> Did {
    let Some((connector, by)) = whose(&which) else {
        return Ok(Next::Never);
    };
    let looked = look(&gateway, connector, by).await;
    gateway.with(|core| isnt_tried(&mut core.view(), connector, by));
    match looked {
        Ok(()) => Ok(Next::Never),
        Err(error) => Err(Failed {
            why: error.into(),
            next: Some(Next::Never),
        }),
    }
}

async fn look(gateway: &Gateway, connector: ConnectorId, by: DeviceId) -> Result<()> {
    let caller = gateway.lets_in(by, &[Scope::Admin])?;
    let leads_to = |view: &View| {
        let its = view.index().state.connectors.get(&connector);
        its.map(|its| its.server.clone())
    };
    let looked_at = gateway.with(|core| leads_to(&core.view()));
    let is_a_service = gateway.with(|core| {
        let mut view = core.view();
        let its = serving::of(&view.index().state, connector);
        let own = view.own();
        its.map(|_| is_tried(&mut view, connector, by, &[own]))
    });
    let looked = match is_a_service {
        Some(()) => serving::look_again(gateway, connector).await,
        None => look_on_devices(gateway, &caller, connector).await,
    };
    if let Err(why) = &looked {
        gateway.with(|core| {
            let mut view = core.view();
            if leads_to(&view) == looked_at {
                couldnt_try(&mut view, connector, &why.to_string());
            }
        });
    }
    looked
}

async fn look_on_devices(gateway: &Gateway, caller: &Caller, connector: ConnectorId) -> Result<()> {
    let by = caller.device();
    let (workers, lent) = gateway.with(|core| begins(&mut core.view(), connector, by))?;
    let mut looking = JoinSet::new();
    for worker in workers {
        let (gateway, caller, lent) = (gateway.clone(), caller.clone(), lent.clone());
        let what = LookAtConnector { connector, lent };
        let looks = async move {
            let looked = gateway.ask_device(&caller, worker, None, what.into(), ANSWERS_WITHIN);
            let looked = looked.await;
            gateway.with(|core| was_tried(&mut core.view(), connector, by, worker));
            looked.map(drop)
        };
        looking.spawn(looks.in_current_span());
    }
    let looked = looking.join_all().await;
    let nobody = GatewayError::Worker("no device that could use it is online".into());
    let looked = looked.into_iter().reduce(|first, other| first.or(other));
    looked.unwrap_or(Err(nobody))
}

pub async fn try_connector(
    gateway: Gateway,
    caller: Caller,
    asked: TryConnector,
) -> Result<ConnectorState> {
    let TryConnector { connector } = asked;
    let tried = gateway.with(|core| {
        let mut view = core.view();
        let connectors = &view.index().state.connectors;
        match connectors.contains_key(&connector) {
            true => Ok(now(&mut view, &caller, connector)),
            false => Err(was_removed()),
        }
    })?;
    let _ = tried.ends().await;
    gateway.with(|core| {
        let shown = core.view().index().connectors.get(&connector).cloned();
        shown.ok_or_else(was_removed)
    })
}

pub async fn try_now(gateway: &Gateway, caller: &Caller, connector: ConnectorId) -> Result<()> {
    let tried = gateway.with(|core| now(&mut core.view(), caller, connector));
    Ok(tried.ends().await?)
}
