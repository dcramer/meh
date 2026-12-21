mod found;
mod requests;

pub use requests::routes;

use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        kept::{self, KeptKind},
    },
};
use found::{Asks, cant_tell_yet, found};
use meh_link::api::{
    News,
    sign_ins::{SignInTo, WantedSignIn},
};
use meh_proto::id::{DeviceId, ProfileId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const GATHER_MS: u64 = 30 * 1000;
const ALL: &str = "all";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Told {
    since_ms: u64,
    rang: bool,
    put_off_ms: Option<u64>,
}

type Known = BTreeMap<SignInTo, Told>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    known: Known,
    kept: Known,
    is_failing: bool,
}

pub fn load(tx: &Tx) -> Result<State> {
    let mut rows = kept::kept::<String, Vec<(SignInTo, Told)>>(tx, KeptKind::WantedSignIns)?;
    let known: Known = rows.remove(ALL).into_iter().flatten().collect();
    Ok(State {
        kept: known.clone(),
        known,
        is_failing: false,
    })
}

fn is_told(before: Option<&Told>, asks: &Asks, now_ms: u64) -> Told {
    let Some(before) = before else {
        return Told {
            since_ms: now_ms,
            ..Told::default()
        };
    };
    let asked_again = before
        .put_off_ms
        .is_some_and(|put_off_ms| asks.thread_ms.is_some_and(|asked| asked > put_off_ms));
    match asked_again {
        true => Told {
            since_ms: now_ms,
            ..Told::default()
        },
        false => *before,
    }
}

pub fn follow(view: &mut View, now_ms: u64) {
    let index = view.index();
    let found = found(index);
    let before = &view.mine::<State>().known;
    let unsure = before.iter();
    let unsure = unsure.filter(|(to, _)| !found.contains_key(*to) && cant_tell_yet(index, **to));
    let unsure = unsure.map(|(to, told)| (*to, *told));
    let now = found
        .iter()
        .map(|(to, asks)| (*to, is_told(before.get(to), asks, now_ms)));
    let known: Known = unsure.chain(now).collect();
    let wanted = found.iter().map(|(to, asks)| {
        let told = known[to];
        WantedSignIn {
            to: *to,
            since_ms: told.since_ms,
            is_put_off: told.put_off_ms.is_some(),
            runs_nothing: asks.runs_nothing,
        }
    });
    let wanted: Vec<_> = wanted.collect();
    let is_news = index.wanted_sign_ins != wanted;
    view.mine_mut::<State>().known = known;
    if is_news {
        view.show(News::WantedSignIns { wanted });
    }
}

pub fn to_ring(view: &View, now_ms: u64) -> Vec<SignInTo> {
    let known = &view.mine::<State>().known;
    let shown = view.index().wanted_sign_ins.iter();
    let due = shown.filter(|its| {
        let has_rung = known.get(&its.to).is_none_or(|told| told.rang);
        !its.is_put_off && !has_rung && now_ms.saturating_sub(its.since_ms) >= GATHER_MS
    });
    due.map(|its| its.to).collect()
}

pub fn has_unsaved(view: &View) -> bool {
    let mine = view.mine::<State>();
    mine.known != mine.kept
}

pub fn keep(step: &mut Step, rang: &[SignInTo]) -> Result<()> {
    let mut known = step.mine::<State>().known.clone();
    for (_, told) in known.iter_mut().filter(|(to, _)| rang.contains(to)) {
        told.rang = true;
    }
    write(step, known)
}

fn write(step: &mut Step, known: Known) -> Result<()> {
    let rows: Vec<_> = known.iter().collect();
    let held = (!rows.is_empty()).then_some(&rows);
    kept::keep(step.tx(), KeptKind::WantedSignIns, &ALL, held)?;
    step.change(move |state: &mut State| {
        state.kept.clone_from(&known);
        state.known = known;
    });
    Ok(())
}

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let before = &step.mine::<State>().known;
    let goes = |to: &SignInTo| match to {
        SignInTo::Profile { profile, on } => {
            profiles.contains(profile) || on.is_some_and(|on| devices.contains(&on))
        }
        SignInTo::Connector { .. } => false,
    };
    let stays = before.iter().filter(|(to, _)| !goes(to));
    let stays: Known = stays.map(|(to, told)| (*to, *told)).collect();
    match stays.len() == before.len() {
        true => Ok(()),
        false => write(step, stays),
    }
}

fn put_off(step: &mut Step, to: SignInTo) -> Result<()> {
    let mut known = step.mine::<State>().known.clone();
    let Some(told) = known.get_mut(&to) else {
        return Ok(());
    };
    told.put_off_ms.get_or_insert(step.now_ms());
    write(step, known)
}

pub fn starts_to_fail(view: &mut View, is_failing: bool) -> bool {
    let was_failing = std::mem::replace(&mut view.mine_mut::<State>().is_failing, is_failing);
    is_failing && !was_failing
}

#[cfg(test)]
mod tests;
