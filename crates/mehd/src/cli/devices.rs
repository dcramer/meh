use super::{
    commands::Device,
    confirm,
    out::Out,
    reach::{self, Reach},
};
use crate::{
    config, doctor, now_ms,
    problem::{Problem, Result},
    words,
};
use meh_link::{
    api::{
        Diagnosis,
        devices::{DeviceIs, DeviceState, GetReport},
        members::{RemoveDevice, ResumeDevice, SuspendDevice},
    },
    pairing::DeviceKind,
    place,
};
use meh_proto::id::DeviceId;
use serde_json::json;

pub async fn run(what: Option<Device>, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    match what {
        None => list(&reach, None, out),
        Some(Device::List { tag }) => list(&reach, tag.as_deref(), out),
        Some(Device::Suspend { device: wanted }) => {
            let (id, device) = reach.any_device(&wanted)?;
            let name = &device.name;
            if id == reach.gateway() {
                let why = format!("{name} is your gateway, so it can't be suspended");
                return Err(Problem::refused(why).hint("meh stop, on that device"));
            }
            if device.suspended.is_none() {
                reach.change(SuspendDevice { device: id }).await?;
            }
            out.say(format!(
                "{name} is suspended. To let it back in: meh device resume '{wanted}'"
            ));
            out.data(&json!({"device": id, "suspended": true}));
        }
        Some(Device::Resume { device }) => {
            let (id, device) = reach.any_device(&device)?;
            let name = &device.name;
            if let Some(suspended) = &device.suspended {
                let since_ms = Some(suspended.since_ms);
                let resume = ResumeDevice {
                    device: id,
                    since_ms,
                };
                reach.change(resume).await?;
                out.say(format!("Resumed {name}. It's back in a few seconds."));
            } else {
                out.say(format!("{name} isn't suspended."));
            }
            out.data(&json!({"device": id, "suspended": false}));
        }
        Some(Device::Remove { device, yes }) => {
            let (id, device) = reach.any_device(&device)?;
            let name = &device.name;
            if id == reach.gateway() {
                let why = format!("{name} is your gateway, so it can't be removed");
                return Err(Problem::refused(why)
                    .hint("make another device the gateway first, under Settings, Devices"));
            }
            let (what_happens, again) = match device.kind {
                DeviceKind::Computer => (
                    "Its threads stay on it, but nothing can reach them",
                    "run on it: meh setup reset, then meh setup join",
                ),
                _ => (
                    "It's cut off right away",
                    "connect it with a link from: meh setup code",
                ),
            };
            let question = format!("Remove {name}? {what_happens}");
            if !confirm(&question, yes)? {
                return Ok(());
            }
            reach.change(RemoveDevice { device: id }).await?;
            out.say(format!("Removed {name}. To use it again, {again}"));
            out.data(&json!({"device": id, "removed": true}));
        }
    }
    Ok(())
}

fn running(reach: &Reach, id: DeviceId) -> usize {
    let all = reach.index.threads.values();
    all.filter(|it| it.worker == id && it.status.is_running)
        .count()
}

pub fn say(its: &DeviceState, now: u64) -> String {
    match (its.is, its.seen_ms) {
        (DeviceIs::Online, _) => "online".to_owned(),
        (DeviceIs::Restarting, _) => "updating, and back soon".to_owned(),
        (DeviceIs::Suspended, _) => "suspended".to_owned(),
        (DeviceIs::Offline, Some(ms)) => format!("offline since {}", words::when(ms, now)),
        (DeviceIs::Offline, None) => "offline".to_owned(),
        (DeviceIs::Unknown, _) => String::new(),
    }
}

fn list(reach: &Reach, tag: Option<&str>, out: Out) {
    let (mut rows, mut data) = (vec![], vec![]);
    let tag = tag.map(str::to_lowercase);
    for (&id, info) in &reach.index.workers {
        let tags = place::tags(&reach.index, id);
        if tag.as_ref().is_some_and(|tag| !tags.contains(tag)) {
            continue;
        }
        let tags: Vec<_> = tags.into_iter().collect();
        let (name, running) = (reach.device_name(id), running(reach, id));
        let is_gateway = id == reach.gateway();
        let device = reach.index.state.devices.get(&id);
        let group = device.and_then(|device| device.group.clone());
        let its = reach.index.device(id);
        let load = reach.index.loads.get(&id);
        rows.push(vec![
            name.clone(),
            say(&its, now_ms()),
            if its.is_online() {
                format!("{running} running")
            } else {
                String::new()
            },
            load.map(|load| format!("{}% CPU", load.cpu_percent))
                .unwrap_or_default(),
            load.map(|load| format!("{} memory left", load.memory_left()))
                .unwrap_or_default(),
            load.map(|load| format!("{} disk left", load.disk_left()))
                .unwrap_or_default(),
            tags.join(", "),
            if is_gateway { "gateway" } else { "" }.to_owned(),
            info.update.release.clone(),
            group.clone().unwrap_or_default(),
        ]);
        data.push(json!({
            "device": id, "name": name, "is": its.is, "online": its.is_online(),
            "suspended": its.is == DeviceIs::Suspended, "gone_ms": its.seen_ms,
            "running": running, "tags": tags, "group": group, "gateway": is_gateway,
            "this": reach.own() == Some(id), "release": info.update.release, "system": info.system,
            "problems": its.problems, "update": info.update.next, "load": load,
            "short_of": its.short_of,
        }));
    }
    match &tag {
        Some(tag) if rows.is_empty() => out.say(format!("No device is tagged {tag}.")),
        _ => out.table(&rows),
    }
    out.data(&data);
}

pub fn isnt_there(name: &str, its: &DeviceState) -> Problem {
    if its.is == DeviceIs::Restarting {
        return Problem::unreachable(format!("{name} is updating, and back soon"));
    }
    let text = words::offline(name, None, its.seen_ms, now_ms());
    Problem::unreachable(text.trim_end_matches('.'))
        .detail("Check that it's on, and on the same network or tailnet as your gateway.")
        .hint(format!(
            "meh doctor, on {name} itself. If meh is gone there, set it up again under Settings, Devices in the app"
        ))
}

pub async fn doctor(device: Option<&str>, report: bool, out: Out) -> Result<()> {
    if let Some(wanted) = device {
        let reach = reach::connect().await?;
        let id = reach.device(wanted)?;
        if reach.own() != Some(id) {
            return elsewhere(&reach, id, out).await;
        }
    }
    let home = config::home();
    if report {
        let report = doctor::diagnose(&home).await.report;
        out.say(&report);
        out.data(&json!({"report": report}));
        return Ok(());
    }
    let checks = doctor::check(&home).await;
    for (fine, text) in &checks {
        out.say(format!("{} {text}", if *fine { "✓" } else { "✗" }));
    }
    out.data(&doctor::as_json(&checks));
    match doctor::count_problems(&checks) {
        0 => Ok(()),
        1 => Err("1 thing needs attention".into()),
        count => Err(format!("{count} things need attention").into()),
    }
}

async fn elsewhere(reach: &Reach, id: DeviceId, out: Out) -> Result<()> {
    let name = reach.device_name(id);
    let its = reach.index.device(id);
    if !its.is_online() {
        return Err(isnt_there(&name, &its));
    }
    let Diagnosis { report, problems } = reach.ask(GetReport { device: id }).await?;
    out.say(&report);
    out.data(&json!({"device": id, "report": report}));
    match problems {
        0 => Ok(()),
        count => Err(format!("{} on {name}", words::count(count, "problem")).into()),
    }
}
