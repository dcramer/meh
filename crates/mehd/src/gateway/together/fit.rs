use super::removal;
use crate::gateway::{Result, Step, shared::settings::went};

pub fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state, step.settings());
    let devices = went(&before.devices, &now.devices);
    let profiles = went(&before.profiles, &now.profiles);
    removal::forget(step, &devices, &profiles)
}
