mod add_server;
mod adding;
mod connecting;
mod conversation;
mod discovery;
pub mod icons;
mod keys;
mod presets;
mod probe;
mod public_address;
mod requested;
mod requests;
mod servers;
mod service_proxy;
mod serving;
mod skills;
mod state;
mod store;
#[cfg(test)]
mod tests;
mod tools;
mod without_sign_in;

use crate::{GatewayError, Result, Step, View, base::Tx, shared::sign_ins};
use meh_daemon_common::internet::Internet;
use meh_link::{
    api::{ConnectorsThere, Heard, News, tools::ConnectorTools},
    shared::ToolOwner,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::collections::{BTreeMap, BTreeSet};

pub use add_server::AddServer;
#[cfg(test)]
pub use discovery::get_offers;
pub use icons::icon_png;
#[cfg(test)]
pub(crate) use keys::set_connector_key;
pub use probe::looks_for_skills_now;
pub use requested::{add, listed_for_agents, names_a_known_one};
pub use requests::routes;
pub use service_proxy::proxy_request;
pub use serving::{
    ListedEvent, ask, called, event_account, event_of, events_in, is_signed_out, list_events_again,
    looks_up_a_skill, poll_event, read_resource, runs_there, serves_in, subscribe_to_event,
    unsubscribe_from_event, until_its_listed, without_events_listed,
};
pub use skills::{HasSkills, copy_of_a_skill, everyone, has_skills, secrets};
pub use state::{cleaned, show_each};
pub use store::{
    FROM_SETTINGS, LEARNED, SERVICES, TOOLS, WHO_LISTED_THEM, WITHOUT_CALLS,
    own_servers_are_connectors_for_one_project,
};
pub use tools::{ask_for_new_tools, nobody_looked_in_the_future};

const MOST_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    tools: BTreeMap<ConnectorId, Described>,
    trying: BTreeMap<(ToolOwner, DeviceId), BTreeSet<DeviceId>>,
    couldnt_try: BTreeMap<ToolOwner, String>,
    found: discovery::FoundThere,
    pub(crate) keys: keys::Keys,
    icons: icons::Icons,
    services: serving::Services,
    skills: skills::AllListed,
    asking: tools::Asking,
    heard: BTreeMap<DeviceId, BTreeMap<ConnectorId, Heard>>,
    untried: BTreeSet<ConnectorId>,
}

#[derive(Clone, Debug, PartialEq)]
struct Described {
    server: String,
    sum: String,
    by: Option<DeviceId>,
}

fn whose_is(name: &str) -> Option<ToolOwner> {
    name.split('/').nth(1)?.parse().ok()
}

fn was_removed() -> GatewayError {
    GatewayError::Worker("that connector was removed".into())
}

pub fn load(tx: &Tx, internet: Internet) -> Result<State> {
    let tools = store::described(tx)?;
    Ok(State {
        tools,
        keys: keys::load(tx)?,
        icons: icons::Icons::load(tx, icons::Web::on(internet.clone()))?,
        services: serving::Services::load(tx)?,
        ..State::default()
    })
}

pub fn show(view: &mut View) {
    let all = view.mine::<State>().tools.iter();
    let all: Vec<_> = all.map(|(id, its)| (*id, its.sum.clone())).collect();
    for (connector, sum) in all {
        let sum = Some(sum);
        view.show(News::ConnectorTools { connector, sum });
    }
    skills::learned_before(view);
    follow(view);
    probe::whats_unknown(view);
}

pub fn follow(view: &mut View) {
    let index = view.index();
    let sign_ins = sign_ins::all(view).into_iter();
    let sign_ins = sign_ins.filter_map(|(whose, its)| Some((whose.connector()?, its)));
    let sign_ins = sign_ins.collect();
    if sign_ins != index.sign_ins {
        view.show(News::SignIns { sign_ins });
    }
    serving::ends_whats_over(view);
    probe::whats_new(view);
    state::show_each(view);
    icons::follow(view);
}

pub fn tools_described(
    step: &mut Step,
    connector: ConnectorId,
    server: String,
    by: Option<DeviceId>,
    tools: &ConnectorTools,
) -> Result<()> {
    let is_of = step.settings().connectors.get(&connector);
    if is_of.is_none_or(|its| its.server.mark() != server) {
        return Err(GatewayError::Worker("that connector was changed".into()));
    }
    let sum = tools.sum.clone();
    let its = Described { server, sum, by };
    store::put_tools(step.tx(), connector, &its, tools)?;
    let sum = Some(its.sum.clone());
    step.show(News::ConnectorTools { connector, sum });
    step.change(move |state: &mut State| drop(state.tools.insert(connector, its)));
    skills::learn(step, connector.into(), tools);
    Ok(())
}

pub fn forget(step: &mut Step) -> Result<()> {
    let unread = step.unread();
    let is_there = |id: &ConnectorId, its: &Described| {
        let next = step.settings().connectors.get(id);
        unread.contains(&(*id).into()) || next.is_some_and(|next| next.server.mark() == its.server)
    };
    let tools = step.mine::<State>().tools.iter();
    let gone = tools.filter(|(id, its)| !is_there(id, its));
    for connector in gone.map(|(id, _)| *id).collect::<Vec<_>>() {
        store::forget_tools(step.tx(), connector)?;
        let sum = None;
        step.show(News::ConnectorTools { connector, sum });
        step.change(move |state: &mut State| {
            state.tools.remove(&connector);
            state.skills.remove(&connector.into());
        });
    }
    serving::forget(step)?;
    skills::forget(step);
    keys::forget(step)?;
    icons::forget(step)
}

pub fn hears(view: &mut View, worker: DeviceId, there: &mut ConnectorsThere) {
    let mut now = std::mem::take(&mut there.heard);
    let settings = &view.index().state;
    now.retain(|id, _| {
        let its = settings.connectors.get(id);
        its.is_some_and(|its| its.server.is_on_the_device())
    });
    let all = &mut view.mine_mut::<State>().heard;
    let before = all.remove(&worker).unwrap_or_default();
    if !now.is_empty() {
        all.insert(worker, now.clone());
    }
    for (id, said) in now {
        if before.get(&id) != Some(&said) {
            sign_ins::is_heard(view, id.into(), &said);
        }
    }
}

pub fn forget_device(step: &mut Step, gone: DeviceId) {
    step.change(move |state: &mut State| {
        state.found.remove(&gone);
        state.trying.retain(|(_, worker), by| {
            by.remove(&gone);
            *worker != gone && !by.is_empty()
        });
        state.asking.forget(gone);
        state.heard.remove(&gone);
    });
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    forget_device(step, old);
    keys::replace_device(step, old, new)
}

pub fn tools_of(view: &View, connector: ConnectorId) -> Result<ConnectorTools> {
    let its = view.read(|db| store::tools(db, connector))?;
    its.ok_or_else(|| GatewayError::Worker(serving::NOBODY_LOOKED.into()))
}
