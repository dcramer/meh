use super::threads as its_threads;
use crate::{
    Components, Result, Step,
    components::{
        agents, artifacts, automations, connectors, devices::metrics, github, notifications,
        projects, skills, spaces, threads, todos, updates, usage, views,
    },
    shared::{
        devices::{self, others_on_its_computer},
        sign_ins,
    },
};
use meh_link::api::News;
use meh_proto::id::{DeviceId, ProfileId};

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        events: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
        webhooks: _,
    } = step.parts();
    agents::forget(step, devices, profiles)?;
    github::forget_devices(step, devices);
    skills::forget_devices(step, devices)?;
    projects::forget_devices(step, devices)?;
    let finishing_spaces: Vec<_> = step
        .index()
        .spaces
        .iter()
        .filter(|(_, its)| its.deleting && devices.contains(&its.owner_device_id))
        .map(|(space, its)| (*space, its.thread_id))
        .collect();
    spaces::forget_devices(step, devices)?;
    for (space, space_thread) in finishing_spaces {
        artifacts::delete_for_thread(step, space_thread)?;
        let orphaned_runs =
            automations::delete_for_owner(step, meh_proto::thread::ThreadTarget::Space(space))?;
        for (tid, worker_opt) in orphaned_runs {
            threads::forget_automation(step, tid);
            let worker = step
                .index()
                .threads
                .get(&tid)
                .map(|l| l.worker)
                .or(worker_opt);
            threads::forget(step, tid)?;
            if let Some(worker) = worker
                && !devices.contains(&worker)
                && step.settings().devices.contains_key(&worker)
            {
                threads::has_to_delete(step, tid, worker)?;
            }
        }
    }
    automations::forget_devices(step, devices)?;
    automations::forget_profiles(step, profiles)?;
    usage::forget(step, profiles)?;
    todos::forget(step, devices, profiles)?;
    threads::forget_writers(step, devices)?;
    for device in devices {
        connectors::forget_device(step, *device);
        sign_ins::forget_device(step, *device);
        notifications::forget_device(step, *device)?;
        its_threads::forget_device(step, *device)?;
        views::forget_device(step, *device)?;
        metrics::forget(step, *device)?;
        updates::forget_device(step, *device)?;
        devices::forget(step, *device)?;
        cut_off_beside(step, *device);
    }
    artifacts::forget_devices(step, devices)?;
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        events: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
        webhooks: _,
    } = step.parts();
    agents::replace_device(step, old, new)?;
    automations::replace_device(step, old, new)?;
    let usage = step.mine::<usage::Book>();
    let usage_version = usage.version();
    usage.replace_device(step.tx(), old, new)?;
    let version = usage.version();
    if version != usage_version {
        step.show(News::Usage {
            usage_version: version,
        });
    }
    github::forget_devices(step, &[old]);
    notifications::forget_device(step, old)?;
    skills::forget_devices(step, &[old])?;
    projects::replace_device(step, old, new)?;
    spaces::replace_device(step, old, new)?;
    artifacts::replace_device(step, old, new)?;
    threads::replace_device(step, old, new)?;
    views::replace_device(step, old, new)?;
    metrics::forget(step, old)?;
    updates::forget_device(step, old)?;
    cut_off_beside(step, old);
    devices::replace(step, old, new)?;
    sign_ins::forget_device(step, old);
    todos::forget(step, &[old], &[])?;
    connectors::replace_device(step, old, new)
}

fn cut_off_beside(step: &mut Step, gone: DeviceId) {
    let beside = others_on_its_computer(step.index(), gone);
    step.end_links(beside);
}
