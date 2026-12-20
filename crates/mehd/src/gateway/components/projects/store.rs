use super::State;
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

type By = BTreeMap<ProjectId, DeviceId>;

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        made_on: kept_or_dropped(tx, MADE_ON)?,
        brought_by: kept_or_dropped(tx, BROUGHT_BY)?,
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
    for (kind, gone) in [(MADE_ON, &made), (BROUGHT_BY, &brought)] {
        for project in gone {
            keep(step.tx(), kind, project, None::<&DeviceId>)?;
        }
    }
    step.change(move |state: &mut State| {
        state.made_on.retain(|project, _| !made.contains(project));
        state
            .brought_by
            .retain(|project, _| !brought.contains(project));
    });
    Ok(())
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let made = those(&step.mine::<State>().made_on, |_, on| gone.contains(on));
    for project in &made {
        keep(step.tx(), MADE_ON, project, None::<&DeviceId>)?;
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
