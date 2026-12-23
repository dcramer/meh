#[cfg(test)]
mod tests;

use super::{State, keys, serving, trying, was_removed};
use crate::{
    gateway::{Gateway, GatewayError, Result, Step, View, shared::sign_ins},
    mcp::skills::NotWhole,
    packs::{
        copy::{Copy, Sum, sum_of_all},
        is_a_name,
        listed::{Listed, Version},
    },
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    answer::{FailureKind, read},
    api::{connector_skills::ListedSkill, order::CopyOfSkill, tools::ConnectorTools},
    icons::sum_of,
    place,
    shared::{SkillsFrom, State as Settings, Whose},
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

const NOT_LET_IN: &str = "its connector isn't signed in, or lacks a key";
const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);
pub(super) const NOBODY_ONLINE: &str = "no device that could use it is online";

pub(super) type AllListed = BTreeMap<Whose, Arc<Listed>>;

pub struct HasSkills {
    pub mark: Option<String>,
    pub leads_to: String,
    pub cant_send: Option<&'static str>,
    pub listed: Option<Arc<Listed>>,
}

fn version(its: &ListedSkill) -> Option<Version> {
    let Some(sum) = its.sum.clone() else {
        return Some(Version {
            name: its.name.clone(),
            about: its.about.clone(),
            ..Version::default()
        });
    };
    let files = its.files.iter().map(|(path, sum)| {
        let its = Sum {
            sum: sum.clone(),
            is_program: false,
        };
        (path.clone(), its)
    });
    let files = files.collect();
    (sum_of_all(&files) == sum).then(|| Version {
        name: its.name.clone(),
        about: its.about.clone(),
        sum,
        files,
        commit: None,
    })
}

fn listed(tools: &ConnectorTools) -> Option<Listed> {
    let mut names = BTreeSet::new();
    let fit = tools.skills.iter();
    let fit = fit.filter(|its| is_a_name(&its.name) && names.insert(&its.name));
    let fit: Vec<_> = fit.collect();
    let left_some_out = fit.len() < tools.skills.len();
    let all = fit.into_iter();
    let all = all.map(|its| Some((its.uri.clone(), version(its)?)));
    Some(Listed {
        skills: all.collect::<Option<_>>()?,
        gone: tools.gone_skills.clone(),
        has_more: tools.has_more_skills || left_some_out,
    })
}

pub(super) fn learned_before(view: &mut View) {
    let settings = &view.index().state;
    let all = serving::everyone(settings).filter_map(|whose| {
        let again = serving::described(view, whose);
        let its = again.or_else(|_| super::requests::tools_there(view, whose));
        let its = listed(&its.ok()?)?;
        Some((whose, Arc::new(its)))
    });
    let all: AllListed = all.collect();
    view.mine_mut::<State>().skills = all;
}

pub(super) fn learn(step: &mut Step, whose: Whose, tools: &ConnectorTools) {
    let now = listed(tools).map(Arc::new);
    if step.mine::<State>().skills.get(&whose) == now.as_ref() {
        return;
    }
    step.is_followed_anyway();
    step.change(move |state: &mut State| {
        match now {
            Some(now) => state.skills.insert(whose, now),
            None => state.skills.remove(&whose),
        };
    });
}

pub(super) fn forget(step: &mut Step) {
    let there: BTreeSet<_> = serving::everyone(step.settings())
        .chain(step.unread())
        .collect();
    step.change(move |state: &mut State| {
        state.skills.retain(|whose, _| there.contains(whose));
    });
}

pub(super) fn addresses(view: &View, whose: Whose) -> BTreeSet<String> {
    let asked = view.index().state.addresses_of(whose);
    let from = SkillsFrom::Connector(whose);
    let known = view
        .index()
        .skill_source(&from)
        .into_iter()
        .flat_map(|its| &its.skills);
    let known = known.filter(|its| its.was_ever_approved());
    asked
        .into_iter()
        .chain(known.map(|its| its.id.clone()))
        .collect()
}

pub(super) fn with_some(view: &View) -> BTreeSet<Whose> {
    let listed = view.mine::<State>().skills.iter();
    let have_some = listed.filter(|(_, its)| !its.skills.is_empty() || its.has_more);
    let sources = view.index().skill_sources.iter();
    let known = sources.filter_map(|its| match its.from {
        SkillsFrom::Connector(whose) => Some(whose),
        SkillsFrom::Repository(_) => None,
    });
    have_some.map(|(whose, _)| *whose).chain(known).collect()
}

fn address(settings: &Settings, whose: Whose) -> Option<String> {
    match whose {
        Whose::Connector(id) => Some(settings.connectors.get(&id)?.server.mark()),
        Whose::Extension(_) => Some(serving::of(settings, whose)?.server.mark()),
    }
}

fn who_lists(view: &View, whose: Whose) -> Option<DeviceId> {
    view.mine::<State>().tools.get(&whose.connector()?)?.by
}

fn mark(view: &View, whose: Whose, address: &str) -> String {
    let sign_in = sign_ins::of(view, whose);
    let signed_in = (sign_in.is_some(), sign_in.and_then(|its| its.since_ms));
    let keys = whose
        .connector()
        .and_then(|id| keys::all(view).remove(&id))
        .unwrap_or_default();
    let keys: Vec<_> = keys
        .iter()
        .map(|(name, key)| (name, key.since_ms))
        .collect();
    let what = (whose.to_string(), address, signed_in, keys);
    sum_of(&serde_json::to_vec(&what).unwrap_or_default())
}

pub fn everyone(view: &View) -> Vec<Whose> {
    serving::everyone(&view.index().state).collect()
}

pub fn has_skills(view: &View, whose: Whose) -> Option<HasSkills> {
    let address = address(&view.index().state, whose)?;
    let is_let_in = serving::gives_skills(view, whose);
    let cant_send = match is_let_in {
        true => (!can_send(view, whose)).then_some(NOBODY_ONLINE),
        false => Some(NOT_LET_IN),
    };
    Some(HasSkills {
        mark: is_let_in.then(|| mark(view, whose, &address)),
        cant_send,
        listed: view.mine::<State>().skills.get(&whose).cloned(),
        leads_to: match who_lists(view, whose) {
            Some(worker) => format!("{address}/{worker}"),
            None => address,
        },
    })
}

pub fn without_secrets(view: &View, whose: Whose, text: &str) -> String {
    serving::hidden(view, whose).out_of(text)
}

fn that_have_it(view: &View, connector: ConnectorId) -> Vec<DeviceId> {
    let looked = place::looked_at_its_tools(view.index(), connector);
    let looked = looked.into_iter().map(|(worker, _)| worker);
    let needs_a_secret = trying::lent(view, connector).is_ok_and(|lent| !lent.0.is_empty());
    let may_have_it = trying::who_can(view, connector, needs_a_secret);
    looked
        .filter(|worker| may_have_it.contains(worker))
        .collect()
}

fn can_send(view: &View, whose: Whose) -> bool {
    let is_a_service = serving::of(&view.index().state, whose).is_some();
    let on_a_device = |id| !that_have_it(view, id).is_empty();
    is_a_service || whose.connector().is_some_and(on_a_device)
}

pub async fn copy_of_a_skill(
    gateway: &Gateway,
    whose: Whose,
    uri: &str,
    sum: &str,
) -> std::result::Result<Copy, NotWhole> {
    let is_a_service =
        gateway.with(|core| serving::of(&core.view().index().state, whose).is_some());
    match whose {
        Whose::Connector(id) if !is_a_service => {
            let copy = from_a_device(gateway, id, uri, sum).await;
            copy.map_err(|why| match why {
                NotWhole::Because(why)
                    if gateway.with(|core| serving::is_gone(&core.view(), whose, uri)) =>
                {
                    NotWhole::IsAnother(why.message)
                }
                why => why,
            })
        }
        _ => serving::copy_of_a_skill(gateway, whose, uri, sum).await,
    }
}

async fn from_a_device(
    gateway: &Gateway,
    connector: ConnectorId,
    uri: &str,
    sum: &str,
) -> std::result::Result<Copy, NotWhole> {
    let for_now = |why: GatewayError| NotWhole::Because(why.to_string().into());
    let isnt_it = |why: std::io::Error| GatewayError::Worker(why.to_string().into());
    let reads = |said| {
        let written = STANDARD.decode(read::<CopyOfSkill>(said)?);
        let written = written.map_err(std::io::Error::other).map_err(isnt_it)?;
        Copy::read(&written, sum).map_err(isnt_it)
    };
    let (workers, lists) = gateway.with(|core| {
        let view = core.view();
        (
            that_have_it(&view, connector),
            who_lists(&view, connector.into()),
        )
    });
    let (mut is_another, mut because) = (None, None);
    for worker in workers {
        let lent = gateway.with(|core| {
            let view = core.view();
            let still_has_it = that_have_it(&view, connector).contains(&worker);
            still_has_it.then(|| trying::lent(&view, connector))
        });
        let Some(lent) = lent.transpose().map_err(for_now)? else {
            continue;
        };
        let asks = CopyOfSkill {
            connector,
            uri: uri.to_owned(),
            sum: sum.to_owned(),
            lent,
        };
        let said = gateway.ask_device(None, worker, None, asks.into(), ANSWERS_WITHIN);
        match said.await.and_then(reads) {
            Ok(its) => return Ok(its),
            Err(GatewayError::Worker(why))
                if why.kind == FailureKind::Gone && lists == Some(worker) =>
            {
                is_another = Some(why.words);
            }
            Err(why) => because = Some(why.to_string()),
        }
    }
    Err(match is_another {
        Some(why) => NotWhole::IsAnother(why),
        None => NotWhole::Because(because.unwrap_or_else(|| NOBODY_ONLINE.to_owned()).into()),
    })
}

pub(super) fn is_there(settings: &Settings, whose: Whose) -> Result<()> {
    let is_there = match whose {
        Whose::Connector(id) => settings.connectors.contains_key(&id),
        Whose::Extension(_) => serving::of(settings, whose).is_some(),
    };
    is_there.then_some(()).ok_or_else(was_removed)
}
