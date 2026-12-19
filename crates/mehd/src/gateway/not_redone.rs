use super::{
    Core, Gateway, Result,
    ages::Ages,
    base::{db::keep, secrets},
    builds::{self, Builds},
    chatgpt,
    connectors::tools::Asking,
    copies::Copies,
    restarting::show_if_held,
    save::{Replaced, Step},
    shared::{
        access::is_in,
        devices::{REPLACED, others_on_its_computer},
        settings::{self, went},
    },
    store,
};
use crate::{log_error, secrets::is_chatgpt};
use meh_link::api::{Index, Listed, News};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};

pub(super) type After = Box<dyn FnOnce(&Gateway, &mut Core)>;

#[derive(Clone, Copy)]
pub(super) struct NotRedone<'a> {
    pub(super) copies: &'a Copies,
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
    match step.replaced() {
        Some(replaced) => replace_device(step, replaced)?,
        None => {
            for device in &devices {
                forget_device(step, *device)?;
            }
        }
    }
    Ok(())
}

fn threads_of(index: &Index, worker: DeviceId) -> Vec<(ThreadId, Listed)> {
    let threads = index.threads.iter();
    let its = threads.filter(|(_, listed)| listed.worker == worker);
    its.map(|(id, listed)| (*id, listed.clone())).collect()
}

fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    let NotRedone { copies, .. } = step.not_redone();
    let (mut moved, mut gone) = (vec![], vec![]);
    for (thread, mut listed) in threads_of(step.index(), device) {
        let settings = step.settings();
        let copy = copies.of(thread).find(|its| is_in(settings, its.worker));
        let Some(copy) = copy.cloned() else {
            store::forget_thread(step.tx(), thread).map_err(store::StoreError::from)?;
            gone.push(thread);
            continue;
        };
        listed.worker = copy.worker;
        store::put_thread(step.tx(), thread, &listed).map_err(store::StoreError::from)?;
        moved.push((thread, listed, copy));
    }
    store::forget_deletions(step.tx(), device)?;
    is_out_for_good(step, device)?;
    step.after(move |gateway, core| {
        core.placed.retain(|_, on| *on != device);
        for thread in gone {
            gateway.unlist(core, thread);
        }
        for (thread, listed, copy) in moved {
            let listed = Box::new(listed);
            core.index.show(News::Thread { thread, listed });
            core.copies.isnt_there(thread, copy.worker);
            let listed = gateway.list(core, thread, copy);
            log_error("couldn't save how a thread is elsewhere", listed);
        }
    });
    Ok(())
}

fn replace_device(step: &mut Step, Replaced { old, new }: Replaced) -> Result<()> {
    let mut moved = vec![];
    for (thread, mut listed) in threads_of(step.index(), old) {
        listed.worker = new;
        show_if_held(step.index(), thread, &mut listed);
        store::put_thread(step.tx(), thread, &listed).map_err(store::StoreError::from)?;
        let listed = Box::new(listed);
        step.show(News::Thread { thread, listed });
        moved.push(thread);
    }
    store::hand_over_deletions(step.tx(), old, new)?;
    keep(step.tx(), REPLACED, &old, Some(&new))?;
    is_out_for_good(step, old)?;
    step.after(move |_, core| {
        for thread in moved {
            core.copies.isnt_there(thread, new);
        }
        let placed = core.placed.values_mut();
        placed.filter(|on| **on == old).for_each(|on| *on = new);
    });
    Ok(())
}

fn is_out_for_good(step: &mut Step, device: DeviceId) -> Result<()> {
    builds::forget_handed(step.tx(), device)?;
    let beside = others_on_its_computer(step.index(), device);
    step.after(move |gateway, core| {
        core.used.remove(&device);
        core.copies.went(device);
        core.builds.went(device);
        core.ages.went(device);
        core.chatgpts.remove(&device);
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
    forgotten: Vec<(String, secrets::Secret)>,
}

impl Went {
    pub(super) fn from(
        core: &Core,
        settings: Option<&settings::Changed>,
        forgotten: Vec<(String, secrets::Secret)>,
    ) -> Self {
        let before = core.settings.state();
        let next = settings.map_or(before, |changed| &changed.state);
        let profiles = went(&before.profiles, &next.profiles);
        Self {
            are_new_settings: settings.is_some(),
            profiles,
            forgotten,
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
        for (name, kept) in went.forgotten {
            if is_chatgpt(&name)
                && let Some(session) = chatgpt::Session::read(kept.reveal())
            {
                self.revoke(session);
            }
        }
    }
}
