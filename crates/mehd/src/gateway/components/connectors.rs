mod adding;
mod known;
mod offers;
mod requests;
mod servers;
mod state;
mod store;
#[cfg(test)]
mod tests;

use crate::gateway::{GatewayError, Result, Step, View, base::Tx};
use meh_link::api::{ConnectorKey, News, tools::ConnectorTools};
use meh_proto::id::{ConnectorId, DeviceId};
use std::collections::BTreeMap;

pub(in crate::gateway) use adding::KEY;
pub use known::{popular_sites, site_of, whose};
pub use requests::routes;
pub use servers::as_sent;
pub use state::{cleaned, couldnt_try, follow, is_tried, was_tried};
pub use store::TOOLS;

const MOST_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    tools: BTreeMap<ConnectorId, Described>,
    trying: BTreeMap<(ConnectorId, DeviceId), u32>,
    couldnt_try: BTreeMap<ConnectorId, String>,
    found: offers::FoundThere,
    pub(in crate::gateway) keys: BTreeMap<String, ConnectorKey>,
}

#[derive(Clone, Debug, PartialEq)]
struct Described {
    server: String,
    sum: String,
}

pub fn load(tx: &Tx) -> Result<State> {
    let tools = store::described(tx)?;
    Ok(State {
        tools,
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
}

pub fn tools_described(
    step: &mut Step,
    connector: ConnectorId,
    server: String,
    tools: &ConnectorTools,
) -> Result<()> {
    let is_of = step.settings().connectors.get(&connector);
    if is_of.is_none_or(|its| its.server.mark() != server) {
        return Err(GatewayError::Worker("that connector was changed".into()));
    }
    let sum = tools.sum.clone();
    let its = Described { server, sum };
    store::put_tools(step.tx(), connector, &its, tools)?;
    let sum = Some(its.sum.clone());
    step.show(News::ConnectorTools { connector, sum });
    step.change(move |state: &mut State| drop(state.tools.insert(connector, its)));
    Ok(())
}

pub fn forget(step: &mut Step) -> Result<()> {
    let is_there = |id: &ConnectorId, its: &Described| {
        let next = step.settings().connectors.get(id);
        next.is_some_and(|next| next.server.mark() == its.server)
    };
    let tools = step.mine::<State>().tools.iter();
    let gone = tools.filter(|(id, its)| !is_there(id, its));
    for connector in gone.map(|(id, _)| *id).collect::<Vec<_>>() {
        store::forget_tools(step.tx(), connector)?;
        let sum = None;
        step.show(News::ConnectorTools { connector, sum });
        step.change(move |state: &mut State| drop(state.tools.remove(&connector)));
    }
    Ok(())
}

pub fn tools_of(tx: &Tx, connector: ConnectorId) -> Result<ConnectorTools> {
    let its = store::tools(tx, connector)?;
    its.ok_or_else(|| GatewayError::Worker("nobody has looked at its tools yet".into()))
}
