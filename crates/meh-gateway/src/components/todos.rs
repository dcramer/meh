mod collect;
mod requests;

pub use requests::routes;

use crate::{
    Result, Step, View,
    base::{
        Tx,
        stored_values::{self, ValueKind},
    },
    shared::sign_ins,
};
use collect::{Asks, cant_tell_yet, found, shows_meanwhile, waits_ms, was_just_asked};
use meh_link::api::{
    News,
    sign_ins::SignInTo,
    todos::{Todo, What},
};
use meh_proto::id::{DeviceId, ProfileId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const GATHER_MS: u64 = 30 * 1000;
const ALL: &str = "all";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Told {
    since_ms: u64,
    rang: bool,
    put_off_ms: Option<u64>,
}

type Known = BTreeMap<What, Told>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    known: Known,
    kept: Known,
    is_failing: bool,
}

pub fn load(tx: &Tx) -> Result<State> {
    let mut rows = stored_values::load_all::<String, Vec<(Value, Told)>>(tx, ValueKind::Todos)?;
    let rows = rows.remove(ALL).into_iter().flatten();
    let known = rows.filter_map(|(what, told)| Some((serde_json::from_value(what).ok()?, told)));
    let known: Known = known.collect();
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
        .is_some_and(|put_off_ms| asks.newest_ms.is_some_and(|newest| newest > put_off_ms));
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
    let unsure =
        unsure.filter(|(what, _)| !found.contains_key(*what) && cant_tell_yet(index, **what));
    let unsure = unsure.map(|(what, told)| {
        let put_off_ms = told.put_off_ms.filter(|_| !was_just_asked(index, *what));
        let told = Told {
            put_off_ms,
            ..*told
        };
        (*what, told)
    });
    let now = found
        .iter()
        .map(|(what, asks)| (*what, is_told(before.get(what), asks, now_ms)));
    let known: Known = unsure.chain(now).collect();
    let shown = known
        .iter()
        .filter(|(what, _)| found.contains_key(*what) || shows_meanwhile(index, **what));
    let todos = shown.map(|(what, told)| Todo {
        what: *what,
        since_ms: told.since_ms + waits_ms(index, *what),
        is_put_off: told.put_off_ms.is_some(),
        runs_nothing: found.get(what).is_some_and(|asks| asks.runs_nothing),
        isnt_installed: found.get(what).is_some_and(|asks| asks.isnt_installed),
    });
    let todos: Vec<_> = todos.filter(|its| its.since_ms <= now_ms).collect();
    let is_news = index.todos != todos;
    view.mine_mut::<State>().known = known;
    if is_news {
        view.show(News::Todos { todos });
    }
}

fn rings(view: &View, what: What, now_ms: u64) -> bool {
    match what {
        What::SignIn(SignInTo::Connector { connector }) => {
            !sign_ins::is_your_doing(view, connector, now_ms)
        }
        What::SignIn(_) | What::Device { .. } => true,
        _ => false,
    }
}

pub fn to_ring(view: &View, now_ms: u64) -> Vec<What> {
    let known = &view.mine::<State>().known;
    let shown = view.index().todos.iter();
    let due = shown.filter(|its| {
        let has_rung = known.get(&its.what).is_none_or(|told| told.rang);
        rings(view, its.what, now_ms)
            && !its.is_put_off
            && !has_rung
            && now_ms.saturating_sub(its.since_ms) >= GATHER_MS
    });
    due.map(|its| its.what).collect()
}

pub fn has_unsaved(view: &View) -> bool {
    let mine = view.mine::<State>();
    mine.known != mine.kept
}

pub fn keep(step: &mut Step, rang: &[What]) -> Result<()> {
    let mut known = step.mine::<State>().known.clone();
    for what in rang {
        if let Some(told) = known.get_mut(what) {
            told.rang = true;
        }
    }
    write(step, known)
}

fn write(step: &mut Step, known: Known) -> Result<()> {
    let rows: Vec<_> = known.iter().collect();
    let held = (!rows.is_empty()).then_some(&rows);
    stored_values::set(step.tx(), ValueKind::Todos, &ALL, held)?;
    step.change(move |state: &mut State| {
        state.kept.clone_from(&known);
        state.known = known;
    });
    Ok(())
}

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let before = &step.mine::<State>().known;
    let goes = |what: &What| match what {
        What::SignIn(SignInTo::Profile { profile, on }) => {
            profiles.contains(profile) || on.is_some_and(|on| devices.contains(&on))
        }
        What::Device { device, .. }
        | What::FailedUpdate {
            failed_update: device,
        }
        | What::FailedAgent {
            failed_on: device, ..
        } => devices.contains(device),
        What::SignIn(SignInTo::Connector { .. }) | What::Extension { .. } | What::Skills { .. } => {
            false
        }
    };
    let stays = before.iter().filter(|(what, _)| !goes(what));
    let stays: Known = stays.map(|(what, told)| (*what, *told)).collect();
    match stays.len() == before.len() {
        true => Ok(()),
        false => write(step, stays),
    }
}

fn put_off(step: &mut Step, what: What) -> Result<()> {
    if let What::Skills { skills_from } = what {
        step.edit(|state| {
            state.stops_wanting_skills(skills_from);
            Ok(())
        })?;
    }
    let mut known = step.mine::<State>().known.clone();
    let Some(told) = known.get_mut(&what).filter(|_| what.can_wait()) else {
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
