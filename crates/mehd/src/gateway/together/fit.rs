use super::{removal, wanted_agents};
use crate::gateway::{
    Result, Step,
    components::{connectors, exports, extensions, members, projects, skills},
    shared::{settings::went, sign_ins},
};

pub fn fit(step: &mut Step) -> Result<()> {
    wanted_agents::fit(step)?;
    let (before, now) = (&step.index().state, step.settings());
    let devices = went(&before.devices, &now.devices);
    let profiles = went(&before.profiles, &now.profiles);
    match step.replaced() {
        Some(replaced) => removal::replace_device(step, replaced.old, replaced.new)?,
        None => removal::forget(step, &devices, &profiles)?,
    }
    members::fit(step)?;
    projects::fit(step)?;
    connectors::forget(step)?;
    sign_ins::forget(step)?;
    exports::forget(step)?;
    extensions::fit(step)?;
    skills::fit(step)
}
