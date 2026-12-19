use super::State;
use crate::gateway::{Result, Step, base::db};
use meh_proto::id::ConnectorId;
use std::collections::BTreeMap;

pub(super) const KIND: &str = "still_open_connector";
const MOST_OF_ONE: usize = 16;

type Until = Option<u64>;
pub(super) type StillOpen = BTreeMap<ConnectorId, BTreeMap<u64, Until>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Exchanges {
    under_way: BTreeMap<u64, Exchange>,
    last: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Exchange {
    connector: ConnectorId,
    left: Option<u64>,
}

impl Exchanges {
    pub(super) fn begins(&mut self, connector: ConnectorId) -> u64 {
        self.last += 1;
        let left = None;
        self.under_way
            .insert(self.last, Exchange { connector, left });
        self.last
    }
}

pub(super) fn connectors(all: &StillOpen, now: u64) -> impl Iterator<Item = ConnectorId> {
    let is_open = move |until: &Until| until.is_none_or(|until| until > now);
    let open = all.iter().filter(move |(_, all)| all.values().any(is_open));
    open.map(|(id, _)| *id)
}

pub(super) fn changes<T>(
    step: &mut Step,
    connector: ConnectorId,
    change: impl FnOnce(&mut BTreeMap<u64, Until>) -> T,
) -> Result<T> {
    let all = &step.mine::<State>().sign_ins.still_open;
    let mut its = all.get(&connector).cloned().unwrap_or_default();
    let changed = change(&mut its);
    while its.len() > MOST_OF_ONE {
        its.pop_first();
    }
    let held = Some(&its).filter(|its| !its.is_empty());
    db::keep(step.tx(), KIND, &connector, held)?;
    step.change(move |state: &mut State| {
        let all = &mut state.sign_ins.still_open;
        match its.is_empty() {
            true => drop(all.remove(&connector)),
            false => drop(all.insert(connector, its)),
        }
    });
    Ok(changed)
}

fn leaves(all: &mut BTreeMap<u64, Until>, until: Until) -> u64 {
    let number = all.last_key_value().map_or(1, |(last, _)| last + 1);
    all.insert(number, until);
    number
}

pub(super) fn is_left(step: &mut Step, connector: ConnectorId, until: Until) -> Result<()> {
    if step.settings().connectors.contains_key(&connector) {
        changes(step, connector, |all| leaves(all, until))?;
    }
    Ok(())
}

pub(super) fn is_left_under_way(step: &mut Step, connector: ConnectorId) -> Result<()> {
    let under_way = &step.mine::<State>().sign_ins.exchanges.under_way;
    let its = under_way.iter();
    let its = its.filter(|(_, its)| its.connector == connector && its.left.is_none());
    let its: Vec<_> = its.map(|(id, _)| *id).collect();
    if its.is_empty() {
        return Ok(());
    }
    let left = changes(step, connector, |all| {
        let left = its.into_iter().map(|id| (id, leaves(all, None)));
        left.collect::<Vec<_>>()
    })?;
    step.change(move |state: &mut State| {
        for (id, number) in left {
            if let Some(its) = state.sign_ins.exchanges.under_way.get_mut(&id) {
                its.left = Some(number);
            }
        }
    });
    Ok(())
}

pub(super) fn has_exchanged(step: &mut Step, exchange: u64, is_known: bool) -> Result<()> {
    let mine = &step.mine::<State>().sign_ins;
    let its = mine.exchanges.under_way.get(&exchange);
    if let Some((connector, left)) = its.and_then(|its| Some((its.connector, its.left?)))
        && is_known
    {
        changes(step, connector, |all| all.remove(&left))?;
    }
    step.change(move |state: &mut State| {
        state.sign_ins.exchanges.under_way.remove(&exchange);
    });
    Ok(())
}
