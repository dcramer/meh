use super::{removal, wanted_agents};
use crate::{
    Result, Step,
    components::{
        connectors, exports, extensions, living_artifacts, members, projects, skills, spaces,
        threads, views,
    },
    shared::{permissions::forget_awaited_of_removed, repositories, settings::went, sign_ins},
};

pub fn fit(step: &mut Step) -> Result<()> {
    wanted_agents::fit(step)?;
    let (before, now) = (&step.index().state, step.settings());
    let devices = went(&before.devices, &now.devices);
    let profiles = went(&before.profiles, &now.profiles);
    match step.replaced() {
        Some(replaced) => removal::replace_device(step, replaced.old, replaced.device)?,
        None => removal::forget(step, &devices, &profiles)?,
    }
    members::fit(step)?;
    projects::fit(step)?;
    living_artifacts::fit(step)?;
    spaces::fit(step)?;
    connectors::forget(step)?;
    sign_ins::forget(step)?;
    forget_awaited_of_removed(step)?;
    exports::forget(step)?;
    forget_notes_of_removed(step)?;
    repositories::fit(step)?;
    extensions::fit(step)?;
    views::fit(step)?;
    skills::fit(step)
}

fn forget_notes_of_removed(step: &mut Step) -> Result<()> {
    let before = &step.index().state.extensions_gone;
    let now = step.settings().extensions_gone.iter();
    let removed = now.filter(|(id, stamp)| before.get(*id) != Some(stamp));
    let removed: Vec<_> = removed.map(|(id, _)| id.clone()).collect();
    threads::forget_notes(step, &removed)
}
