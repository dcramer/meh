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
    api::{Diagnosis, WorkerInfo, for_worker},
    load::Load,
    pairing::DeviceKind,
    place,
    shared::Op,
};
use meh_proto::id::DeviceId;
use serde_json::json;

pub async fn run(what: Option<Device>, out: Out) -> Result<()> {
    let reach = reach::connect().await?;
    match what {
        None => list(&reach, None, out),
        Some(Device::List { tag }) => list(&reach, tag.as_deref(), out),
        Some(Device::Rename { device, name }) => {
            let id = reach.device(&device)?;
            let (old, name) = (reach.device_name(id), name.trim().to_owned());
            let is_taken = reach.index.state.devices.iter();
            let is_taken = is_taken
                .filter(|(other, _)| **other != id)
                .any(|(_, device)| device.name.eq_ignore_ascii_case(&name));
            if name.is_empty() {
                return Err(Problem::usage("a device needs a name"));
            }
            if is_taken {
                return Err(format!("another device is called {name} already").into());
            }
            reach
                .change(Op::DeviceName {
                    id,
                    name: name.clone(),
                })
                .await?;
            out.say(format!("{old} is called {name} now."));
            out.data(&json!({"device": id, "name": name}));
        }
        Some(Device::Tag {
            device,
            tag,
            remove,
        }) => {
            let id = reach.device(&device)?;
            let name = reach.device_name(id);
            let tag = place::tag(&tag).map_err(|why| Problem::usage(words::sentence(&why)))?;
            let info = reach.index.workers.get(&id);
            if remove && info.is_some_and(|info| info.tags.contains(&tag)) {
                let why =
                    format!("{name} is tagged {tag} because of what it is, so that one stays");
                return Err(Problem::refused(why));
            }
            let on = !remove;
            reach
                .change(Op::DeviceTag {
                    id,
                    tag: tag.clone(),
                    on,
                })
                .await?;
            out.say(if on {
                format!("{name} is tagged {tag}. Threads can ask for it with --on {tag}.")
            } else {
                format!("{name} isn't tagged {tag} any more.")
            });
            out.data(&json!({"device": id, "tag": tag, "on": on}));
        }
        Some(Device::Suspend { device: wanted }) => {
            let (id, device) = reach.any_device(&wanted)?;
            let name = &device.name;
            if id == reach.gateway() {
                let why = format!("{name} is your gateway, so it can't be suspended");
                return Err(Problem::refused(why).hint("meh stop, on that device"));
            }
            let suspended = Some(device.suspended_at(now_ms()));
            if device.suspended.is_none() {
                reach.change(Op::DeviceSuspended { id, suspended }).await?;
            }
            out.say(format!(
                "{name} is suspended. To let it back in: meh device resume '{wanted}'"
            ));
            out.data(&json!({"device": id, "suspended": true}));
        }
        Some(Device::Resume { device }) => {
            let (id, device) = reach.any_device(&device)?;
            let name = &device.name;
            let suspended = None;
            if device.suspended.is_some() {
                reach.change(Op::DeviceSuspended { id, suspended }).await?;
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
            reach.change(Op::DeviceGone { id }).await?;
            out.say(format!("Removed {name}. To use it again, {again}"));
            out.data(&json!({"device": id, "removed": true}));
        }
    }
    Ok(())
}

pub fn running(reach: &Reach, id: DeviceId) -> usize {
    let all = reach.index.threads.values();
    all.filter(|it| it.worker == id && it.summary.now().is_running())
        .count()
}

fn state(info: &WorkerInfo) -> String {
    match info.gone_ms {
        _ if info.online => "online".to_owned(),
        Some(ms) => format!("offline since {}", words::when(ms, now_ms())),
        None => "offline".to_owned(),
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
        let suspended = device.is_some_and(|device| device.suspended.is_some());
        let load = reach.index.loads.get(&id);
        rows.push(vec![
            name.clone(),
            match suspended {
                true => "suspended".to_owned(),
                false => state(info),
            },
            if info.online {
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
            info.release.clone(),
            group.clone().unwrap_or_default(),
        ]);
        data.push(json!({
            "device": id, "name": name, "online": info.online, "suspended": suspended, "gone_ms": info.gone_ms,
            "running": running, "tags": tags, "group": group, "gateway": is_gateway,
            "this": reach.own() == Some(id), "release": info.release, "system": info.system,
            "problems": info.all_problems().collect::<Vec<_>>(), "update": info.update, "load": load,
            "short_of": load.map(Load::short_of).unwrap_or_default(),
        }));
    }
    match &tag {
        Some(tag) if rows.is_empty() => out.say(format!("No device is tagged {tag}.")),
        _ => out.table(&rows),
    }
    out.data(&data);
}

pub fn is_offline(name: &str, info: &WorkerInfo) -> Problem {
    let text = words::offline(name, None, info.gone_ms, now_ms());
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
    let info = &reach.index.workers[&id];
    if !info.online {
        return Err(is_offline(&name, info));
    }
    let Diagnosis { report, problems } = reach.worker(id, for_worker::Diagnose {}).await?;
    out.say(&report);
    out.data(&json!({"device": id, "report": report}));
    match problems {
        0 => Ok(()),
        count => Err(format!("{} on {name}", words::count(count, "problem")).into()),
    }
}
