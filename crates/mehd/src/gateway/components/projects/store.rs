use super::{State, saying::By as SaidBy};
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        db::{keep, kept_or_dropped},
    },
};
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::BTreeMap;

pub(super) const MADE_ON: &str = "made_on";
pub(super) const BROUGHT_BY: &str = "brought_by";
const SAID: &str = "said_its_repository";
const AN_APP_ASKS: &str = "an_app_asks";
const ABOUT: &str = "repositories";

type By = BTreeMap<ProjectId, DeviceId>;

pub fn load(tx: &Tx) -> Result<State> {
    let asks: BTreeMap<String, bool> = kept_or_dropped(tx, AN_APP_ASKS)?;
    Ok(State {
        made_on: kept_or_dropped(tx, MADE_ON)?,
        brought_by: kept_or_dropped(tx, BROUGHT_BY)?,
        said: kept_or_dropped(tx, SAID)?,
        an_app_asks: asks.contains_key(ABOUT),
        ..State::default()
    })
}

pub(super) fn was_made_on(step: &mut Step, project: ProjectId, device: DeviceId) -> Result<()> {
    keep(step.tx(), MADE_ON, &project, Some(&device))?;
    step.change(move |state: &mut State| {
        state.made_on.insert(project, device);
    });
    Ok(())
}

pub(super) fn was_brought_by(step: &mut Step, project: ProjectId, device: DeviceId) -> Result<()> {
    keep(step.tx(), BROUGHT_BY, &project, Some(&device))?;
    step.change(move |state: &mut State| {
        state.brought_by.insert(project, device);
    });
    Ok(())
}

pub(super) fn an_app_asks(step: &mut Step) -> Result<()> {
    keep(step.tx(), AN_APP_ASKS, &ABOUT, Some(&true))?;
    step.change(|state: &mut State| state.an_app_asks = true);
    Ok(())
}

pub(super) fn was_said(step: &mut Step, project: ProjectId, mut by: SaidBy) -> Result<()> {
    by.retain(|_, said| !said.is_empty());
    let held = Some(&by).filter(|by| !by.is_empty());
    keep(step.tx(), SAID, &project, held)?;
    step.change(move |state: &mut State| {
        match by.is_empty() {
            true => state.said.remove(&project),
            false => state.said.insert(project, by),
        };
    });
    Ok(())
}

fn those(all: &By, is_one: impl Fn(&ProjectId, &DeviceId) -> bool) -> Vec<ProjectId> {
    let some = all
        .iter()
        .filter(|(project, device)| is_one(project, device));
    some.map(|(project, _)| *project).collect()
}

pub fn fit(step: &mut Step) -> Result<()> {
    let state = step.mine::<State>();
    let projects = &step.settings().projects;
    let is_gone = |project: &ProjectId, _: &DeviceId| !projects.contains_key(project);
    let (made, brought) = (
        those(&state.made_on, is_gone),
        those(&state.brought_by, is_gone),
    );
    let has_none = |project: &ProjectId| {
        let its = projects.get(project);
        its.is_some_and(|its| its.remote.is_none())
    };
    let answered = state.said.keys().copied();
    let answered: Vec<_> = answered.filter(|project| !has_none(project)).collect();
    for (kind, gone) in [(MADE_ON, &made), (BROUGHT_BY, &brought), (SAID, &answered)] {
        for project in gone {
            keep(step.tx(), kind, project, None::<&DeviceId>)?;
        }
    }
    step.change(move |state: &mut State| {
        state.made_on.retain(|project, _| !made.contains(project));
        state
            .brought_by
            .retain(|project, _| !brought.contains(project));
        state.said.retain(|project, _| !answered.contains(project));
    });
    Ok(())
}

fn said_by(state: &State, devices: &[DeviceId]) -> Vec<(ProjectId, SaidBy)> {
    let is_theirs = |by: &SaidBy| devices.iter().any(|device| by.contains_key(device));
    let all = state.said.iter().filter(|(_, by)| is_theirs(by));
    all.map(|(project, by)| (*project, by.clone())).collect()
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let made = those(&step.mine::<State>().made_on, |_, on| gone.contains(on));
    for project in &made {
        keep(step.tx(), MADE_ON, project, None::<&DeviceId>)?;
    }
    for (project, mut by) in said_by(step.mine(), gone) {
        by.retain(|device, _| !gone.contains(device));
        was_said(step, project, by)?;
    }
    let gone = gone.to_vec();
    step.change(move |state: &mut State| {
        state.made_on.retain(|project, _| !made.contains(project));
        state.found.retain(|device, _| !gone.contains(device));
    });
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let state = step.mine::<State>();
    for project in those(&state.made_on, |_, on| *on == old) {
        was_made_on(step, project, new)?;
    }
    for project in those(&state.brought_by, |_, by| *by == old) {
        was_brought_by(step, project, new)?;
    }
    for (project, mut by) in said_by(state, &[old]) {
        if let Some(its) = by.remove(&old) {
            by.entry(new).or_default().takes_over(its);
        }
        was_said(step, project, by)?;
    }
    step.change(move |state: &mut State| {
        state.found.remove(&old);
    });
    Ok(())
}

#[cfg(test)]
pub fn came_from(
    step: &mut Step,
    device: DeviceId,
    made: ProjectId,
    brought: ProjectId,
) -> Result<()> {
    was_made_on(step, made, device)?;
    was_brought_by(step, brought, device)
}
