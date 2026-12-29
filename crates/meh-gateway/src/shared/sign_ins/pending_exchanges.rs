use super::{Kinds, State, is_there};
use crate::{
    Result, Step,
    base::{
        Tx,
        stored_values::{self, ValueKind},
    },
};
use meh_link::shared::ToolOwner;
use std::collections::BTreeMap;

const STILL_OPEN: Kinds = Kinds {
    connectors: ValueKind::StillOpen,
    accounts: ValueKind::StillOpenAccount,
};
const MOST_OF_ONE: usize = 16;

type Until = Option<u64>;
pub(super) type StillOpen = BTreeMap<ToolOwner, BTreeMap<u64, Until>>;

pub(super) fn load(tx: &Tx) -> Result<StillOpen> {
    STILL_OPEN.load(tx)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Exchanges {
    under_way: BTreeMap<u64, Exchange>,
    last: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Exchange {
    whose: ToolOwner,
    left: Option<u64>,
}

impl Exchanges {
    pub(super) fn begins(&mut self, whose: ToolOwner) -> u64 {
        self.last += 1;
        let left = None;
        self.under_way.insert(self.last, Exchange { whose, left });
        self.last
    }

    pub(super) fn is_under_way(&self, whose: ToolOwner) -> bool {
        self.under_way.values().any(|its| its.whose == whose)
    }
}

pub(super) fn whose(all: &StillOpen, now: u64) -> impl Iterator<Item = ToolOwner> {
    let is_open = move |until: &Until| until.is_none_or(|until| until > now);
    let open = all.iter().filter(move |(_, all)| all.values().any(is_open));
    open.map(|(id, _)| *id)
}

pub(super) fn changes<T>(
    step: &mut Step,
    whose: ToolOwner,
    change: impl FnOnce(&mut BTreeMap<u64, Until>) -> T,
) -> Result<T> {
    let all = &step.mine::<State>().still_open;
    let mut its = all.get(&whose).cloned().unwrap_or_default();
    let changed = change(&mut its);
    while its.len() > MOST_OF_ONE {
        its.pop_first();
    }
    let held = Some(&its).filter(|its| !its.is_empty());
    stored_values::set(step.tx(), STILL_OPEN.of(whose), &whose, held)?;
    step.change(move |state: &mut State| {
        let all = &mut state.still_open;
        match its.is_empty() {
            true => drop(all.remove(&whose)),
            false => drop(all.insert(whose, its)),
        }
    });
    step.is_followed_anyway();
    Ok(changed)
}

fn leaves(all: &mut BTreeMap<u64, Until>, until: Until) -> u64 {
    let number = all.last_key_value().map_or(1, |(last, _)| last + 1);
    all.insert(number, until);
    number
}

pub(super) fn is_left(step: &mut Step, whose: ToolOwner, until: Until) -> Result<()> {
    if is_there(step.settings(), whose) {
        changes(step, whose, |all| leaves(all, until))?;
    }
    Ok(())
}

pub(super) fn is_left_under_way(step: &mut Step, whose: ToolOwner) -> Result<()> {
    let under_way = &step.mine::<State>().exchanges.under_way;
    let its = under_way.iter();
    let its = its.filter(|(_, its)| its.whose == whose && its.left.is_none());
    let its: Vec<_> = its.map(|(id, _)| *id).collect();
    if its.is_empty() {
        return Ok(());
    }
    let left = changes(step, whose, |all| {
        let left = its.into_iter().map(|id| (id, leaves(all, None)));
        left.collect::<Vec<_>>()
    })?;
    step.change(move |state: &mut State| {
        for (id, number) in left {
            if let Some(its) = state.exchanges.under_way.get_mut(&id) {
                its.left = Some(number);
            }
        }
    });
    Ok(())
}

pub(super) fn has_exchanged(step: &mut Step, exchange: u64, is_known: bool) -> Result<()> {
    let mine = &step.mine::<State>();
    let its = mine.exchanges.under_way.get(&exchange);
    if let Some((whose, left)) = its.and_then(|its| Some((its.whose, its.left?)))
        && is_known
    {
        changes(step, whose, |all| all.remove(&left))?;
    }
    step.change(move |state: &mut State| {
        state.exchanges.under_way.remove(&exchange);
    });
    Ok(())
}
