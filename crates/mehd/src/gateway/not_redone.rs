use super::{
    Core, Gateway, Result, adding,
    agents::leftover::{self, Leftover},
    base::{db::keep, secrets},
    builds, chatgpt,
    copies::Copies,
    new_projects, receipts,
    restarting::show_if_held,
    save::{Replaced, Step},
    shared::{
        access::is_in,
        devices::{REPLACED, others_on_its_computer},
        settings::{self, went},
    },
    sign_in, store,
    suspending::suspended,
};
use crate::{
    log_error,
    secrets::{is_chatgpt, is_sign_in},
};
use meh_link::{
    api::{Index, Listed, News},
    shared::State,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Harness,
};
use std::collections::BTreeMap;

pub(super) type After = Box<dyn FnOnce(&Gateway, &mut Core)>;

type By = BTreeMap<ProjectId, DeviceId>;

#[derive(Clone, Copy)]
pub(super) struct NotRedone<'a> {
    pub(super) leftover: &'a Leftover,
    pub(super) made_on: &'a By,
    pub(super) brought_by: &'a By,
    pub(super) copies: &'a Copies,
}

pub(super) fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state, step.settings());
    let devices = went(&before.devices, &now.devices);
    let profiles = went(&before.profiles, &now.profiles);
    let (were_out, are_out) = (suspended(before), suspended(now));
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
    let is_there = |id: &&DeviceId| !devices.contains(id);
    for device in were_out.difference(&are_out).filter(is_there) {
        forget_receipt(step, *device)?;
    }
    if !devices.is_empty() || are_out.difference(&were_out).next().is_some() {
        step.after(|_, core| {
            core.offer = None;
            core.attempts.clear();
        });
    }
    Ok(())
}

fn forget_receipt(step: &mut Step, device: DeviceId) -> Result<()> {
    receipts::forget(step.tx(), device)?;
    step.after(move |_, core| core.receipts.went(device));
    Ok(())
}

fn threads_of(index: &Index, worker: DeviceId) -> Vec<(ThreadId, Listed)> {
    let threads = index.threads.iter();
    let its = threads.filter(|(_, listed)| listed.worker == worker);
    its.map(|(id, listed)| (*id, listed.clone())).collect()
}

fn projects_of(all: &By, device: DeviceId) -> Vec<ProjectId> {
    let its = all.iter().filter(|(_, by)| **by == device);
    its.map(|(project, _)| *project).collect()
}

fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    let NotRedone {
        leftover: _,
        made_on,
        brought_by: _,
        copies,
    } = step.not_redone();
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
    keep(step.tx(), leftover::KIND, &device, None::<&()>)?;
    for project in projects_of(made_on, device) {
        keep(step.tx(), new_projects::MADE_ON, &project, None::<&()>)?;
    }
    is_out_for_good(step, device)?;
    step.after(move |gateway, core| {
        core.leftover.remove(&device);
        core.made_on.retain(|_, on| *on != device);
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
    let NotRedone {
        leftover,
        made_on,
        brought_by,
        copies: _,
    } = step.not_redone();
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
    for (kind, all) in [
        (new_projects::MADE_ON, made_on),
        (adding::BROUGHT_BY, brought_by),
    ] {
        for project in projects_of(all, old) {
            keep(step.tx(), kind, &project, Some(&new))?;
        }
    }
    let agents = leftover::handed_over(leftover, old, new);
    keep(step.tx(), leftover::KIND, &old, None::<&()>)?;
    if agents.as_ref() != leftover.get(&new) {
        keep(step.tx(), leftover::KIND, &new, agents.as_ref())?;
    }
    keep(step.tx(), REPLACED, &old, Some(&new))?;
    is_out_for_good(step, old)?;
    step.after(move |_, core| {
        for thread in moved {
            core.copies.isnt_there(thread, new);
        }
        core.leftover.remove(&old);
        core.leftover.extend(agents.map(|agents| (new, agents)));
        let made_on = core.made_on.values_mut();
        let all = made_on.chain(core.brought_by.values_mut());
        let all = all.chain(core.placed.values_mut());
        all.filter(|on| **on == old).for_each(|on| *on = new);
    });
    Ok(())
}

fn is_out_for_good(step: &mut Step, device: DeviceId) -> Result<()> {
    store::forget_device(step.tx(), device)?;
    builds::forget_handed(step.tx(), device)?;
    forget_receipt(step, device)?;
    let beside = others_on_its_computer(step.index(), device);
    step.after(move |gateway, core| {
        let index = core.index.index_mut();
        index.workers.remove(&device);
        index.loads.remove(&device);
        index.apps.remove(&device);
        core.used.remove(&device);
        core.adding.remove(&device);
        core.copies.went(device);
        core.builds.went(device);
        core.ages.went(device);
        core.chatgpts.remove(&device);
        core.githubs.remove(&device);
        core.signing_in.went(device);
        core.asking_for_tools.went(device);
        for worker in beside {
            gateway.end_link(core, worker);
        }
        gateway.0.restarted.send_replace(());
        gateway.0.builds_changed.notify_one();
    });
    Ok(())
}

fn has_new_connectors(before: &State, now: &State) -> bool {
    let its = |state: &State, id| state.connectors.get(id).map(|it| it.server.clone());
    let mut all = now.connectors.keys();
    all.any(|id| its(before, id) != its(now, id))
}

pub(super) struct Went {
    are_new_settings: bool,
    has_new_connectors: bool,
    profiles: Vec<ProfileId>,
    had_agents: Vec<(DeviceId, Harness)>,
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
            has_new_connectors: has_new_connectors(before, next),
            had_agents: core.agents_of(&profiles),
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
        core.note_leftover(went.had_agents.clone());
        for profile in &went.profiles {
            core.index.index_mut().quotas.remove(profile);
        }
    }

    pub(super) fn follow_whats_not_redone(&self, core: &mut Core, went: Went) {
        if went.are_new_settings {
            for worker in core.leftover.keys().copied().collect::<Vec<_>>() {
                self.remove_leftover(core, worker);
            }
            self.0.builds_changed.notify_one();
            self.0.agents_wanted.notify_one();
        }
        if went.has_new_connectors {
            self.look_for_added_icons(core);
        }
        core.keep_new_keys();
        core.forget_unused_keys();
        core.forget_unused_sign_outs();
        core.forget_removed_that_were_open();
        core.lend();
        for (name, kept) in went.forgotten {
            if is_chatgpt(&name)
                && let Some(session) = chatgpt::Session::read(kept.reveal())
            {
                self.revoke(session);
            }
            if is_sign_in(&name)
                && let Some(session) = sign_in::Session::read(kept.reveal())
            {
                let connector = core.connector_signed_in_as(&name);
                let left = core.leave_open(connector, &session);
                self.end_sign_in(session, left);
            }
        }
        self.show_sign_ins(core);
        self.show_icons(core);
    }
}
