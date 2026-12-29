use super::{
    State, serving, skills,
    state::{couldnt_try, is_tried, isnt_tried, was_tried},
    was_removed, without_sign_in,
};
use crate::{
    Gateway, GatewayError, Result, View,
    base::work::{Asking, Did, Every, Failed, Job, Next, Then},
    now_ms,
    shared::{access::Caller, sign_ins},
};
use meh_daemon_common::secrets::connector_secrets;
use meh_link::{
    api::{
        Lent, Scope,
        background_jobs::{JobKey, JobKind},
        connectors::{ConnectorState, TryConnector},
        gateway_rpc::LookAtConnector,
    },
    placement,
    shared::ToolOwner,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::time::Duration;
use tokio::task::JoinSet;
use tracing::Instrument;

const ANSWERS_WITHIN: Duration = Duration::from_secs(15 * 60);
const LONGEST: Duration = Duration::from_secs(16 * 60);

fn key(whose: ToolOwner, by: DeviceId) -> JobKey {
    JobKey::new(JobKind::TriedConnectors, format!("{whose}/{by}"))
}

fn whose(which: &str) -> Option<(ToolOwner, DeviceId)> {
    let (whose, by) = which.split_once('/')?;
    Some((whose.parse().ok()?, by.parse().ok()?))
}

fn wanted(view: &mut View, by: DeviceId, whose: ToolOwner) -> JobKey {
    let key = key(whose, by);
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

pub(super) fn again(view: &mut View, caller: &Caller, whose: ToolOwner) {
    let settings = &view.index().state;
    if serving::of(settings, whose).is_some() {
        if serving::is_on(settings, whose) {
            looks_later(view, whose);
        }
        return;
    }
    let by = caller.device();
    let Some(connector) = whose.connector() else {
        return;
    };
    let key = wanted(view, by, whose);
    view.work(|work| work.again(&key));
    let _ = begins(view, connector, by);
}

pub(super) fn looks_later(view: &mut View, whose: ToolOwner) {
    let own = view.own();
    let key = wanted(view, own, whose);
    view.work(|work| work.again(&key));
    is_tried(view, whose, own, &[own]);
}

pub(super) fn whats_unknown(view: &mut View) {
    let turned_away = serving::turned_away(view);
    for whose in serving::unknown(view).into_iter().chain(turned_away) {
        looks_later(view, whose);
    }
    for whose in without_sign_in::all_lacking_sign_in(view) {
        schedule_sign_in_probe(view, whose);
    }
}

pub(super) fn schedule_sign_in_probe(view: &mut View, whose: ToolOwner) {
    if without_sign_in::lacks_sign_in(view, whose) {
        let own = view.own();
        let key = wanted(view, own, whose);
        view.work(|work| work.again(&key));
    }
}

pub(super) fn whats_new(view: &mut View) {
    let is_new = |whose: &ToolOwner| {
        let couldnt = &view.mine::<State>().couldnt_try;
        whose.extension().is_some() && !couldnt.contains_key(whose) && !is_under_way(view, *whose)
    };
    let new: Vec<_> = serving::unknown(view).into_iter().filter(is_new).collect();
    let untried = std::mem::take(&mut view.mine_mut::<State>().untried);
    let untried = untried.into_iter().map(ToolOwner::from);
    let untried = untried.filter(|whose| {
        serving::of(&view.index().state, *whose).is_some() && serving::can_be_asked(view, *whose)
    });
    let untried: Vec<_> = untried.collect();
    for whose in new.into_iter().chain(untried) {
        looks_later(view, whose);
    }
}

fn is_under_way(view: &View, whose: ToolOwner) -> bool {
    let mut trying = view.mine::<State>().trying.keys();
    trying.any(|(its, _)| *its == whose)
}

pub(super) fn now(view: &mut View, caller: &Caller, whose: ToolOwner) -> Asking {
    let by = match serving::of(&view.index().state, whose) {
        Some(_) => view.own(),
        None => caller.device(),
    };
    let key = wanted(view, by, whose);
    view.work(|work| work.now(&key, now_ms()))
}

pub fn looks_for_skills_now(view: &mut View, caller: &Caller) {
    for whose in skills::with_some(view) {
        let can_be_asked =
            serving::can_be_asked(view, whose) || without_sign_in::lacks_sign_in(view, whose);
        if can_be_asked && !is_under_way(view, whose) {
            again(view, caller, whose);
        }
    }
}

pub(super) fn who_can(view: &View, connector: ConnectorId, needs_a_secret: bool) -> Vec<DeviceId> {
    let online = view.linked();
    let may_try = |id: &DeviceId| placement::may_try_connector(view.index(), *id, connector);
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
        device.is_some_and(|device| placement::could_get_connector(device, its))
    };
    let own = view.own();
    let lists = view.mine::<State>().tools.get(&connector);
    let lists = lists.and_then(|its| its.by);
    let others = online.iter().filter(could_get_it);
    let others = others.filter(|id| **id == own || !needs_a_secret);
    let best = others.min_by_key(|id| (Some(**id) != lists, **id != own));
    best.copied().into_iter().collect()
}

pub(super) fn lent(view: &View, connector: ConnectorId) -> Result<Lent> {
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
    is_tried(view, connector.into(), by, &workers);
    Ok((workers, lent))
}

async fn tries(gateway: Gateway, which: String) -> Did {
    let Some((whose, by)) = whose(&which) else {
        return Ok(Next::Never);
    };
    let looked = look(&gateway, whose, by).await;
    gateway.with(|core| isnt_tried(&mut core.view(), whose, by));
    match looked {
        Ok(()) => Ok(Next::Never),
        Err(error) => Err(Failed {
            why: error.into(),
            then: Then::Next(Next::Never),
        }),
    }
}

async fn look(gateway: &Gateway, whose: ToolOwner, by: DeviceId) -> Result<()> {
    gateway.admits(by, &[Scope::Admin])?;
    let lacks_sign_in = gateway.with(|core| without_sign_in::lacks_sign_in(&core.view(), whose));
    if let Some(id) = whose.connector().filter(|_| lacks_sign_in) {
        return without_sign_in::try_without_sign_in(gateway, id).await;
    }
    let leads_to = |view: &View| {
        let settings = &view.index().state;
        match whose {
            ToolOwner::Connector(id) => settings.connectors.get(&id).map(|its| its.server.clone()),
            ToolOwner::Extension(_) => serving::of(settings, whose).map(|its| its.server),
        }
    };
    let looked_at = gateway.with(|core| leads_to(&core.view()));
    let is_service = gateway.with(|core| {
        let mut view = core.view();
        let its = serving::of(&view.index().state, whose);
        let own = view.own();
        its.map(|_| is_tried(&mut view, whose, by, &[own]))
    });
    let looked = match (is_service, whose) {
        (Some(()), _) => serving::look_again(gateway, whose).await,
        (None, ToolOwner::Connector(id)) => look_on_devices(gateway, by, id).await,
        (None, ToolOwner::Extension(_)) => Err(was_removed()),
    };
    if let Err(why) = &looked {
        gateway.with(|core| {
            let mut view = core.view();
            if leads_to(&view) == looked_at {
                couldnt_try(&mut view, whose, &why.to_string());
            }
        });
    }
    looked
}

async fn look_on_devices(gateway: &Gateway, by: DeviceId, connector: ConnectorId) -> Result<()> {
    let (workers, lent) = gateway.with(|core| begins(&mut core.view(), connector, by))?;
    let mut looking = JoinSet::new();
    for worker in workers {
        let (gateway, lent) = (gateway.clone(), lent.clone());
        let what = LookAtConnector { connector, lent };
        let looks = async move {
            let looked = gateway.ask_device(by, worker, None, what.into(), ANSWERS_WITHIN);
            let looked = looked.await;
            gateway.with(|core| was_tried(&mut core.view(), connector.into(), by, worker));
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
    let TryConnector { connector: whose } = asked;
    let shown = |view: &View| {
        let index = view.index();
        let state = match whose {
            ToolOwner::Connector(id) => index.connectors.get(&id),
            ToolOwner::Extension(id) => index.services.get(id.as_str()),
        };
        state.cloned().ok_or_else(was_removed)
    };
    let tried = gateway.with(|core| {
        let mut view = core.view();
        shown(&view)?;
        Result::Ok(now(&mut view, &caller, whose))
    })?;
    let _ = tried.ends().await;
    gateway.with(|core| shown(&core.view()))
}
