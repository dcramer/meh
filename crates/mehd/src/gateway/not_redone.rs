use super::{
    Core, Gateway, Result,
    ages::Ages,
    builds::{self, Builds},
    connectors::tools::Asking,
    save::Step,
    shared::{
        devices::others_on_its_computer,
        settings::{self, went},
    },
    store,
};
use meh_proto::id::{DeviceId, ProfileId};

pub(super) type After = Box<dyn FnOnce(&Gateway, &mut Core)>;

#[derive(Clone, Copy)]
pub(super) struct NotRedone<'a> {
    pub(super) builds: &'a Builds,
    pub(super) ages: &'a Ages,
    pub(super) asking_for_tools: &'a Asking,
}

pub(super) fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state, step.settings());
    let devices = went(&before.devices, &now.devices);
    let profiles = went(&before.profiles, &now.profiles);
    for profile in profiles {
        store::forget_profile(step.tx(), profile)?;
    }
    let replaced = step.replaced().map(|replaced| replaced.old);
    for device in replaced.into_iter().chain(devices) {
        is_out_for_good(step, device)?;
    }
    Ok(())
}

fn is_out_for_good(step: &mut Step, device: DeviceId) -> Result<()> {
    builds::forget_handed(step.tx(), device)?;
    let beside = others_on_its_computer(step.index(), device);
    step.after(move |gateway, core| {
        core.builds.went(device);
        core.ages.went(device);
        core.asking_for_tools.went(device);
        for worker in beside {
            gateway.end_link(core, worker);
        }
        gateway.0.builds_changed.notify_one();
    });
    Ok(())
}

pub(super) struct Went {
    are_new_settings: bool,
    profiles: Vec<ProfileId>,
}

impl Went {
    pub(super) fn from(core: &Core, settings: Option<&settings::Changed>) -> Self {
        let before = core.settings.state();
        let next = settings.map_or(before, |changed| &changed.state);
        let profiles = went(&before.profiles, &next.profiles);
        Self {
            are_new_settings: settings.is_some(),
            profiles,
        }
    }

    pub(super) fn are_new_settings(&self) -> bool {
        self.are_new_settings
    }
}

impl Gateway {
    pub(super) fn forget_profiles_that_went(&self, core: &mut Core, went: &Went) {
        for profile in &went.profiles {
            core.index.index_mut().quotas.remove(profile);
        }
    }

    pub(super) fn follow_whats_not_redone(&self, core: &mut Core, went: Went) {
        if went.are_new_settings {
            self.0.builds_changed.notify_one();
            self.0.agents_wanted.notify_one();
        }
        core.lend();
    }
}
