use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        kept::{KeptKind, keep, kept, kept_for},
    },
};
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::BTreeMap;

pub type By = BTreeMap<ProjectId, Option<DeviceId>>;

fn by(tx: &Tx, kind: KeptKind) -> Result<By> {
    let mut by: By = kept(tx, kind)?;
    for project in kept_for(tx, kind)? {
        by.entry(project).or_default();
    }
    Ok(by)
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        made_on: by(tx, KeptKind::MadeOn)?,
        brought_by: by(tx, KeptKind::BroughtBy)?,
        ..State::default()
    })
}

pub(super) fn was_made_on(step: &mut Step, project: ProjectId, device: DeviceId) -> Result<()> {
    keep(step.tx(), KeptKind::MadeOn, &project, Some(&device))?;
    step.change(move |state: &mut State| {
        state.made_on.insert(project, Some(device));
    });
    Ok(())
}

pub(super) fn was_brought_by(
    step: &mut Step,
    project: ProjectId,
    device: Option<DeviceId>,
) -> Result<()> {
    keep(step.tx(), KeptKind::BroughtBy, &project, Some(&device))?;
    step.change(move |state: &mut State| {
        state.brought_by.insert(project, device);
    });
    Ok(())
}

fn those(all: &By, is_one: impl Fn(&ProjectId, &Option<DeviceId>) -> bool) -> Vec<ProjectId> {
    let some = all.iter().filter(|(project, its)| is_one(project, its));
    some.map(|(project, _)| *project).collect()
}

pub fn fit(step: &mut Step) -> Result<()> {
    let state = step.mine::<State>();
    let (projects, unread) = (&step.settings().projects, step.unread_projects());
    let is_gone =
        |project: &ProjectId| !projects.contains_key(project) && !unread.contains(project);
    let (made, brought) = (
        those(&state.made_on, |project, _| is_gone(project)),
        those(&state.brought_by, |project, _| is_gone(project)),
    );
    for (kind, gone) in [(KeptKind::MadeOn, &made), (KeptKind::BroughtBy, &brought)] {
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
    let state = step.mine::<State>();
    let is_gone = |by: &Option<DeviceId>| by.is_some_and(|by| gone.contains(&by));
    let made = those(&state.made_on, |_, on| is_gone(on));
    for project in &made {
        keep(step.tx(), KeptKind::MadeOn, project, None::<&DeviceId>)?;
    }
    for project in those(&state.brought_by, |_, by| is_gone(by)) {
        was_brought_by(step, project, None)?;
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
    for project in those(&state.made_on, |_, on| *on == Some(old)) {
        was_made_on(step, project, new)?;
    }
    for project in those(&state.brought_by, |_, by| *by == Some(old)) {
        was_brought_by(step, project, Some(new))?;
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
    was_brought_by(step, brought, Some(device))
}
