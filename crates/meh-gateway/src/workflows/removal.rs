use super::threads as its_threads;
use crate::{
    Components, Result, Step,
    components::{
        agents, connectors, devices::metrics, github, living_artifacts, notifications, projects,
        skills, spaces, threads, todos, updates, usage, views,
    },
    shared::{
        devices::{self, others_on_its_computer},
        sign_ins,
    },
};
use meh_proto::id::{DeviceId, ProfileId};

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let Components {
        account: _,
        agents: _,
        connectors: _,
        exports: _,
        extensions: _,
        github: _,
        living_artifacts: _,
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
        .map(|(space, _)| *space)
        .collect();
    spaces::forget_devices(step, devices)?;
    for space in finishing_spaces {
        living_artifacts::delete_for_space(step, space)?;
    }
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
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let Components {
        account: _,
        agents: _,
        connectors: _,
        exports: _,
        extensions: _,
        github: _,
        living_artifacts: _,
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
    } = step.parts();
    agents::replace_device(step, old, new)?;
    github::forget_devices(step, &[old]);
    notifications::forget_device(step, old)?;
    skills::forget_devices(step, &[old])?;
    projects::replace_device(step, old, new)?;
    spaces::replace_device(step, old, new)?;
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
