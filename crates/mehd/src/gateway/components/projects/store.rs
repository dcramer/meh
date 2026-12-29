use super::State;
use crate::gateway::{
    Result, Step, View,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, load_keys, set},
    },
};
use meh_daemon_common::icon_drawing::Drawn;
use meh_link::pairing::Bytes;
use meh_proto::id::{DeviceId, ProjectId};
use std::collections::BTreeMap;

pub type By = BTreeMap<ProjectId, Option<DeviceId>>;
pub type KeptIcons = BTreeMap<ProjectId, Option<Drawn>>;

fn by(tx: &Tx, kind: ValueKind) -> Result<By> {
    let mut by: By = load_all(tx, kind)?;
    for project in load_keys(tx, kind)? {
        by.entry(project).or_default();
    }
    Ok(by)
}

fn kept_icons(tx: &Tx) -> Result<KeptIcons> {
    let mut all: KeptIcons = load_all(tx, ValueKind::ProjectIcon)?;
    for project in load_keys(tx, ValueKind::ProjectIcon)? {
        all.entry(project).or_default();
    }
    Ok(all)
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        made_on: by(tx, ValueKind::MadeOn)?,
        brought_by: by(tx, ValueKind::BroughtBy)?,
        icons: kept_icons(tx)?,
        ..State::default()
    })
}

pub(super) fn set_icon(step: &mut Step, project: ProjectId, drawn: Drawn) -> Result<()> {
    set(step.tx(), ValueKind::ProjectIcon, &project, Some(&drawn))?;
    step.change(move |state: &mut State| {
        state.icons.insert(project, Some(drawn));
    });
    Ok(())
}

pub fn icon_png(view: &View, sum: &str) -> Option<Bytes> {
    let icons = &view.mine::<State>().icons;
    for (id, project) in &view.index().state.projects {
        let Some(image) = project.icon.as_ref().and_then(|it| it.image.as_ref()) else {
            continue;
        };
        if image.sum != sum {
            continue;
        }
        if let Some(drawn) = icons.get(id).and_then(Option::as_ref)
            && drawn.icon.sum == sum
        {
            return Some(drawn.png.clone());
        }
    }
    None
}

pub(super) fn was_made_on(step: &mut Step, project: ProjectId, device: DeviceId) -> Result<()> {
    set(step.tx(), ValueKind::MadeOn, &project, Some(&device))?;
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
    set(step.tx(), ValueKind::BroughtBy, &project, Some(&device))?;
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
    let gone_icons: Vec<ProjectId> = state
        .icons
        .iter()
        .filter_map(|(&project, drawn)| {
            if is_gone(&project) {
                return Some(project);
            }
            let keep_unreadable = drawn.is_none();
            if keep_unreadable {
                return None;
            }
            let has_no_image = projects.get(&project).is_some_and(|it| {
                it.icon
                    .as_ref()
                    .and_then(|icon| icon.image.as_ref())
                    .is_none()
            });
            has_no_image.then_some(project)
        })
        .collect();
    for (kind, gone) in [(ValueKind::MadeOn, &made), (ValueKind::BroughtBy, &brought)] {
        for project in gone {
            set(step.tx(), kind, project, None::<&DeviceId>)?;
        }
    }
    for project in &gone_icons {
        set(step.tx(), ValueKind::ProjectIcon, project, None::<&Drawn>)?;
    }
    step.change(move |state: &mut State| {
        state.made_on.retain(|project, _| !made.contains(project));
        state
            .brought_by
            .retain(|project, _| !brought.contains(project));
        state
            .icons
            .retain(|project, _| !gone_icons.contains(project));
    });
    Ok(())
}

pub fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let state = step.mine::<State>();
    let is_gone = |by: &Option<DeviceId>| by.is_some_and(|by| gone.contains(&by));
    let made = those(&state.made_on, |_, on| is_gone(on));
    for project in &made {
        set(step.tx(), ValueKind::MadeOn, project, None::<&DeviceId>)?;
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
