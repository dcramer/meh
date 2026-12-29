#[cfg(test)]
mod tests;

use super::State;
use crate::{
    Result, Step, View,
    base::{
        Tx, log,
        stored_values::{self, ValueKind},
    },
    shared::devices::others_on_its_computer,
};
use meh_link::{
    api::{OwnSignIn, WorkerCommand, WorkerInfo, agents::Presence, gateway_rpc, worker_commands},
    shared::{self, Profile},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Notes = BTreeMap<Harness, Note>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Leftover {
    noted: BTreeMap<DeviceId, Notes>,
    told: BTreeMap<DeviceId, BTreeSet<Harness>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Note {
    was_signed_out: bool,
}

impl Note {
    fn follow(&mut self, own: Option<OwnSignIn>) {
        match own {
            Some(OwnSignIn::Nobody | OwnSignIn::Refused) => self.was_signed_out = true,
            Some(OwnSignIn::WithAProfile) => self.was_signed_out = false,
            Some(OwnSignIn::WithoutAProfile | OwnSignIn::Unknown) | None => {}
        }
    }

    fn since(own: Option<OwnSignIn>) -> Self {
        let mut note = Self::default();
        note.follow(own);
        note
    }
}

impl Leftover {
    pub(super) fn load(tx: &Tx) -> Result<Self> {
        Ok(Self {
            noted: stored_values::load_all(tx, ValueKind::LeftoverAgents)?,
            ..Self::default()
        })
    }

    fn of(&self, worker: DeviceId) -> Notes {
        self.noted.get(&worker).cloned().unwrap_or_default()
    }
}

fn has_a_copy_of_mehs_own(info: &WorkerInfo, of: Harness) -> bool {
    let version = info.agents.versions.get(of.reported_as());
    Presence::of(info, of) == Presence::Here && version.is_some_and(|its| !its.is_given)
}

fn is_sure_whose_it_was(info: &WorkerInfo, of: Harness) -> bool {
    let own = own_sign_in(info, of);
    own.is_some_and(|own| !matches!(own, OwnSignIn::WithoutAProfile | OwnSignIn::Unknown))
}

fn own_sign_in(info: &WorkerInfo, of: Harness) -> Option<OwnSignIn> {
    info.agents
        .own_sign_ins
        .as_ref()?
        .get(of.reported_as())
        .copied()
}

fn had_it(info: &WorkerInfo, id: ProfileId, of: Harness) -> bool {
    let had_it = match own_sign_in(info, of) {
        Some(OwnSignIn::WithoutAProfile) => false,
        Some(OwnSignIn::Refused) => true,
        _ => info.agents.profiles.contains(&id),
    };
    had_it && has_a_copy_of_mehs_own(info, of)
}

fn has_a_profile(profiles: &BTreeMap<ProfileId, Profile>, of: Harness) -> bool {
    profiles.values().any(|profile| profile.harness == of)
}

fn without_whats_not_mehs(mut notes: Notes, info: &WorkerInfo, settings: &shared::State) -> Notes {
    notes.retain(|of, note| {
        if settings.wants_agent(*of) {
            return false;
        }
        let is_unsure = note.was_signed_out && !is_sure_whose_it_was(info, *of);
        has_a_profile(&settings.profiles, *of)
            || match Presence::of(info, *of) {
                Presence::Here => is_unsure || has_a_copy_of_mehs_own(info, *of),
                Presence::Absent => false,
                Presence::Coming
                | Presence::ComingOrFailed
                | Presence::Failed
                | Presence::Unknown => true,
            }
    });
    notes
}

fn put(step: &mut Step, worker: DeviceId, notes: Notes) -> Result<()> {
    if notes == step.mine::<State>().leftover.of(worker) {
        return Ok(());
    }
    let left = (!notes.is_empty()).then_some(notes);
    stored_values::set(step.tx(), ValueKind::LeftoverAgents, &worker, left.as_ref())?;
    step.change(move |state: &mut State| {
        let Leftover { noted, told } = &mut state.leftover;
        let left = left.unwrap_or_default();
        if let Some(told) = told.get_mut(&worker) {
            told.retain(|of| left.contains_key(of));
        }
        match left.is_empty() {
            true => drop(noted.remove(&worker)),
            false => drop(noted.insert(worker, left)),
        }
    });
    Ok(())
}

pub(super) fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    for device in devices {
        put(step, *device, Notes::new())?;
    }
    let noted: Vec<_> = step
        .mine::<State>()
        .leftover
        .noted
        .keys()
        .copied()
        .collect();
    for device in noted.iter().filter(|id| !devices.contains(id)) {
        let mut notes = step.mine::<State>().leftover.of(*device);
        notes.retain(|of, _| !step.settings().wants_agent(*of));
        put(step, *device, notes)?;
    }
    let before = step.index();
    let gone = profiles
        .iter()
        .filter_map(|id| Some((*id, before.state.profiles.get(id)?.harness)));
    let gone: Vec<_> = gone.collect();
    if gone.is_empty() {
        return Ok(());
    }
    for (worker, info) in &before.workers {
        if !step.settings().devices.contains_key(worker) {
            continue;
        }
        let mut notes = step.mine::<State>().leftover.of(*worker);
        for (id, of) in &gone {
            if had_it(info, *id, *of) {
                let since = || Note::since(own_sign_in(info, *of));
                notes.entry(*of).or_insert_with(since);
            }
        }
        let notes = without_whats_not_mehs(notes, info, step.settings());
        put(step, *worker, notes)?;
    }
    Ok(())
}

pub(super) fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let was_signed_out = true;
    let leftover = &step.mine::<State>().leftover;
    let its = leftover.of(old).into_keys();
    let mut notes: Notes = its.map(|of| (of, Note { was_signed_out })).collect();
    notes.extend(leftover.of(new));
    put(step, old, Notes::new())?;
    put(step, new, notes)
}

pub fn is_set_up_again(step: &mut Step, worker: DeviceId, of: Harness) -> Result<()> {
    let beside = others_on_its_computer(step.index(), worker);
    for device in std::iter::once(worker).chain(beside) {
        let mut notes = step.mine::<State>().leftover.of(device);
        notes.remove(&of);
        put(step, device, notes)?;
    }
    Ok(())
}

fn follow_its_sign_ins(
    noted: &Notes,
    profiles: &BTreeMap<ProfileId, Profile>,
    before: &WorkerInfo,
    now: &WorkerInfo,
) -> Notes {
    let (had, has) = (&before.agents.profiles, &now.agents.profiles);
    let agents_of = |ids: BTreeSet<ProfileId>| -> BTreeSet<Harness> {
        let its = ids.iter().filter_map(|id| profiles.get(id));
        its.map(|profile| profile.harness).collect()
    };
    let (lost, gained) = (agents_of(had - has), agents_of(has - had));
    let is_used_again = |of: Harness, note: &Note| {
        let someone_signed_in =
            note.was_signed_out && own_sign_in(now, of) == Some(OwnSignIn::WithoutAProfile);
        gained.contains(&of) || someone_signed_in
    };
    let mut notes = noted.clone();
    notes.retain(|of, note| !is_used_again(*of, note));
    let is_leftover =
        |of: &Harness| has_a_copy_of_mehs_own(before, *of) && is_sure_whose_it_was(now, *of);
    for of in lost.into_iter().filter(is_leftover) {
        let since = || Note::since(own_sign_in(before, of));
        notes.entry(of).or_insert_with(since);
    }
    for (of, note) in &mut notes {
        note.follow(own_sign_in(now, *of));
    }
    notes
}

pub fn heard(step: &mut Step, worker: DeviceId, now: &WorkerInfo) -> Result<()> {
    let Some(before) = step.index().workers.get(&worker) else {
        return Ok(());
    };
    let noted = step.mine::<State>().leftover.of(worker);
    let profiles = &step.index().state.profiles;
    let notes = follow_its_sign_ins(&noted, profiles, before, now);
    let notes = without_whats_not_mehs(notes, now, step.settings());
    let told = step.mine::<State>().leftover.told.get(&worker);
    let is_gone =
        |of: &&Harness| !notes.contains_key(of) && Presence::of(now, **of) == Presence::Absent;
    for of in told.into_iter().flatten().filter(is_gone) {
        audit(step, worker, *of)?;
    }
    put(step, worker, notes)
}

fn audit(step: &Step, worker: DeviceId, of: Harness) -> Result<()> {
    let on = step.settings().devices.get(&worker);
    let on = on.map_or("that device", |device| &device.name);
    let did = goes_away(of).describe().unwrap_or_default();
    let line = log::Line {
        at_ms: step.now_ms(),
        device: step.access().own(),
        what: &format!("{did} on {on}"),
        goes_on: false,
    };
    Ok(log::add(step.tx(), line)?)
}

fn goes_away(harness: Harness) -> WorkerCommand {
    let on = false;
    let again = false;
    worker_commands::UseAgent { harness, on, again }.into()
}

pub(super) fn is_linked_anew(view: &mut View, worker: DeviceId) {
    view.mine_mut::<State>().leftover.told.remove(&worker);
}

pub fn has_said_what_it_has(view: &mut View, worker: DeviceId) {
    let told = &mut view.mine_mut::<State>().leftover.told;
    told.entry(worker).or_default();
    tells(view, worker);
}

pub(super) fn follow(view: &mut View) {
    let noted = view.mine::<State>().leftover.noted.keys();
    for worker in noted.copied().collect::<Vec<_>>() {
        tells(view, worker);
    }
}

fn has_to_go(view: &View, worker: DeviceId, of: Harness) -> bool {
    let noted = view.mine::<State>().leftover.noted.get(&worker);
    let Some(note) = noted.and_then(|notes| notes.get(&of)) else {
        return false;
    };
    let index = view.index();
    let info = index.workers.get(&worker);
    info.is_some_and(|info| {
        !has_a_profile(&index.state.profiles, of)
            && has_a_copy_of_mehs_own(info, of)
            && (!note.was_signed_out || is_sure_whose_it_was(info, of))
    })
}

fn tells(view: &mut View, worker: DeviceId) {
    let its = view.mine::<State>().leftover.of(worker).into_keys();
    let goes: Vec<_> = its.filter(|of| has_to_go(view, worker, *of)).collect();
    for of in goes {
        let told = &mut view.mine_mut::<State>().leftover.told;
        if told.get_mut(&worker).is_some_and(|told| told.insert(of)) {
            let command = goes_away(of);
            view.send(worker, gateway_rpc::Worker { command });
        }
    }
}

#[cfg(test)]
pub fn is_leftover(step: &mut Step, worker: DeviceId, of: Harness) -> Result<()> {
    put(step, worker, [(of, Note::default())].into())
}

#[cfg(test)]
pub fn have_some_leftover(state: &State) -> Vec<DeviceId> {
    state.leftover.noted.keys().copied().collect()
}
