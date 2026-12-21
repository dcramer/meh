use super::state;
use crate::{Named, limits::capital, servers, words};
use meh_link::{
    api::{
        Index,
        calls::{ConnectorCalls, OnADevice},
    },
    seen,
    shared::Whose,
};
use meh_proto::id::{DeviceId, ThreadId};
use serde::Serialize;

pub const FEW: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub thread: ThreadId,
    pub at_ms: u64,
    pub tool: String,
    pub title: String,
    pub took: String,
    pub when: String,
    pub why_it_failed: Option<String>,
}

impl Call {
    pub fn is_same_as(&self, other: &Self) -> bool {
        (self.thread, self.at_ms, &self.tool) == (other.thread, other.at_ms, &other.tool)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Called {
    by_the_gateway: Option<u64>,
    on: Vec<(DeviceId, Option<u64>, bool)>,
}

impl Called {
    pub fn so_far(index: &Index, whose: Whose) -> Self {
        let id = whose.connector();
        let all = index.workers.iter().filter_map(|(worker, info)| {
            let its = info.connectors.used.get(&id?)?;
            its.called_ms.is_some().then_some((
                *worker,
                its.called_ms,
                index.device(*worker).is_online(),
            ))
        });
        let kept = state(index, whose);
        Self {
            by_the_gateway: kept.and_then(|its| its.called_ms),
            on: all.collect(),
        }
    }

    pub fn is_nothing(&self) -> bool {
        self.by_the_gateway.is_none() && self.on.is_empty()
    }
}

pub fn are_known(index: &Index, whose: Whose) -> bool {
    let id = whose.connector();
    let mut uses = index.workers.values();
    let mut uses = uses
        .by_ref()
        .filter_map(|info| info.connectors.used.get(&id?));
    !Called::so_far(index, whose).is_nothing() || uses.all(|its| its.calls_this_week == 0)
}

pub fn calls(index: &Index, its: &ConnectorCalls, now: u64) -> Vec<Call> {
    let named = Named::new(index, &its.not_on_the_list);
    let shown = its.calls.iter().filter_map(|OnADevice { call, .. }| {
        let title = named.get(call.thread)?.summary.title.clone();
        let why = call.error.as_deref().map(seen::on_one_line);
        Some(Call {
            thread: call.thread,
            at_ms: call.at_ms,
            tool: seen::on_one_line(&call.tool),
            title,
            took: took(call.took_ms),
            when: words::ago(call.at_ms, now),
            why_it_failed: why.map(|why| match why.trim() {
                "" => "It didn't say why".to_owned(),
                why => capital(why),
            }),
        })
    });
    shown.collect()
}

pub fn whose_are_missing(index: &Index, its: &ConnectorCalls) -> Option<String> {
    let name = |worker: &DeviceId| {
        let device = index.state.devices.get(worker)?;
        Some(servers::readable(&device.name))
    };
    let silent = |are_there: bool, one: &str, several: &str| {
        let silent = its.silent.iter();
        let silent = silent.filter(|worker| index.device(**worker).is_there() == are_there);
        let names: Vec<_> = silent.filter_map(name).collect();
        let (did, whose) = match names.len() {
            0 => return None,
            1 => (one, "its"),
            _ => (several, "their"),
        };
        Some(format!(
            "{} {did}, so {whose} calls aren't here",
            words::all(&names)
        ))
    };
    let offline = silent(false, "is offline", "are offline");
    let slow = silent(true, "didn't answer", "didn't answer");
    let all: Vec<_> = [offline, slow].into_iter().flatten().collect();
    (!all.is_empty()).then(|| all.join(". "))
}

fn took(ms: u64) -> String {
    const SECOND: u64 = 1000;
    const MINUTE: u64 = 60 * SECOND;
    match ms {
        _ if ms < SECOND => format!("{ms} ms"),
        _ if ms < 10 * SECOND => format!("{}.{} s", ms / SECOND, ms % SECOND / 100),
        _ if ms < 2 * MINUTE => format!("{} s", ms / SECOND),
        _ => format!("{} min", ms / MINUTE),
    }
}

#[cfg(test)]
mod tests;
