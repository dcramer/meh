use super::{
    commands::Device,
    confirm,
    gateway_client::{self, Reach},
    out::Out,
};
use crate::{
    cli_error::{CliError, Result},
    doctor, now_ms,
};
use meh_daemon_common::{config, formatting};
use meh_link::{
    api::{
        Diagnosis, Scope,
        devices::{DeviceIs, DeviceState, GetReport},
        members::{RemoveDevice, ResumeDevice, SuspendDevice, TurnScope},
    },
    pairing::DeviceKind,
};
use meh_proto::id::DeviceId;
use serde_json::json;

pub async fn run(what: Option<Device>, out: Out) -> Result<()> {
    let reach = gateway_client::connect().await?;
    match what {
        None => list(&reach, None, out),
        Some(Device::List { tag }) => list(&reach, tag.as_deref(), out),
        Some(Device::Block { device: wanted }) => {
            let (id, device) = reach.any_device(&wanted)?;
            let name = &device.name;
            if id == reach.gateway() {
                let why = format!("{name} is your gateway, so it can't be blocked");
                return Err(CliError::refused(why).hint("meh stop, on that device"));
            }
            if device.suspended.is_none() {
                reach.change(SuspendDevice { device: id }).await?;
            }
            out.say(format!(
                "{name} is blocked. To unblock it: meh device unblock '{wanted}'"
            ));
            out.data(&json!({"device": id, "suspended": true}));
        }
        Some(Device::Unblock { device }) => {
            let (id, device) = reach.any_device(&device)?;
            let name = &device.name;
            if let Some(suspended) = &device.suspended {
                let since_ms = Some(suspended.since_ms);
                let resume = ResumeDevice {
                    device: id,
                    since_ms,
                };
                reach.change(resume).await?;
                out.say(format!("Unblocked {name}. It's back in a few seconds."));
            } else {
                out.say(format!("{name} isn't blocked."));
            }
            out.data(&json!({"device": id, "suspended": false}));
        }
        Some(Device::Remove { device, yes }) => {
            let (id, device) = reach.any_device(&device)?;
            let name = &device.name;
            if id == reach.gateway() {
                let why = format!("{name} is your gateway, so it can't be removed");
                return Err(CliError::refused(why)
                    .hint("make another device the gateway first, under Settings > Devices"));
            }
            let (what_happens, again) = match device.kind {
                DeviceKind::Computer => (
                    "Its threads stay on it, but nothing can reach them",
                    "run on it: meh setup reset, then meh setup join",
                ),
                _ => (
                    "It will disconnect immediately",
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
        Some(Device::Scope {
            device,
            scope,
            state,
        }) => {
            let on = parse_on_off(&state)?;
            set_scope(&reach, &device, &scope, on, out).await?;
        }
    }
    Ok(())
}

fn parse_on_off(state: &str) -> Result<bool> {
    match state.trim().to_ascii_lowercase().as_str() {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        other => Err(CliError::usage(format!(
            "expected 'on' or 'off', got '{other}'"
        ))),
    }
}

fn parse_scope(name: &str) -> Result<Scope> {
    match name.trim().to_ascii_lowercase().as_str() {
        "operate" => Ok(Scope::Operate),
        "manage" => Ok(Scope::Manage),
        "admin" => Ok(Scope::Admin),
        other => Err(CliError::usage(format!(
            "unknown scope '{other}'. Choose one of: operate, manage, admin"
        ))),
    }
}

async fn set_scope(reach: &Reach, wanted: &str, scope: &str, on: bool, out: Out) -> Result<()> {
    let scope = parse_scope(scope)?;
    let (id, device) = reach.any_device(wanted)?;
    let name = &device.name;
    if !device.kind.is_client() {
        let why = format!("{name} runs threads, so it has no client permissions to change");
        return Err(CliError::refused(why));
    }
    reach
        .change(TurnScope {
            device: id,
            scope,
            on,
        })
        .await?;
    let state = if on { "on" } else { "off" };
    out.say(format!("Turned {} {state} for {name}.", scope.name()));
    out.data(&json!({"device": id, "scope": scope.name(), "on": on}));
    Ok(())
}

pub fn say(its: &DeviceState, now: u64) -> String {
    match (its.is, its.seen_ms) {
        (DeviceIs::Online, _) => "online".to_owned(),
        (DeviceIs::Restarting, _) => "updating, and back soon".to_owned(),
        (DeviceIs::Suspended, _) => "blocked".to_owned(),
        (DeviceIs::Offline, Some(ms)) => {
            format!("offline since {}", formatting::relative_time(ms, now))
        }
        (DeviceIs::Offline, None) => "offline".to_owned(),
        (DeviceIs::Unknown, _) => String::new(),
    }
}

fn kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "computer",
        DeviceKind::App => "app",
        DeviceKind::Phone => "phone",
        DeviceKind::Script => "script",
        DeviceKind::Unknown => "unknown",
    }
}

fn list(reach: &Reach, tag: Option<&str>, out: Out) {
    let (mut rows, mut data) = (vec![], vec![]);
    let tag = tag.map(str::to_lowercase);
    let this = reach.own().unwrap_or_else(|| reach.caller());
    for (&id, info) in &reach.index.workers {
        let tags = reach.index.tags_of(id);
        if tag.as_ref().is_some_and(|tag| !tags.contains(tag)) {
            continue;
        }
        let tags: Vec<_> = tags.into_iter().collect();
        let (name, running) = (reach.device_name(id), reach.index.running_on(id));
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
            "device": id, "name": name, "kind": "computer", "worker": true,
            "is": its.is, "online": its.is_online(),
            "suspended": its.is == DeviceIs::Suspended, "gone_ms": its.seen_ms,
            "running": running, "tags": tags, "group": group, "gateway": is_gateway,
            "this": id == this,
            "release": info.update.release, "system": info.system,
            "problems": its.problems, "update": info.update.next, "load": load,
            "short_of": its.short_of,
        }));
    }
    if tag.is_none() {
        let mut clients: Vec<_> = reach
            .index
            .state
            .devices
            .iter()
            .filter(|(id, device)| {
                **id != reach.gateway()
                    && device.kind != DeviceKind::Computer
                    && !reach.index.workers.contains_key(id)
            })
            .collect();
        clients.sort_by_key(|(_, device)| device.name.to_lowercase());
        for (&id, device) in clients {
            let its = reach.index.device(id);
            let app = reach.index.apps.get(&id);
            let status = match (its.is, its.seen_ms) {
                (DeviceIs::Online, _) => "connected".to_owned(),
                (DeviceIs::Suspended, _) => "blocked".to_owned(),
                (DeviceIs::Offline, Some(ms)) => {
                    format!("seen {}", formatting::relative_time(ms, now_ms()))
                }
                _ => String::new(),
            };
            let allowed: Vec<_> = Scope::CLIENT_SWITCHES
                .into_iter()
                .filter(|&scope| device.may(scope))
                .map(Scope::name)
                .collect();
            let scopes = if allowed.is_empty() {
                "read-only".to_owned()
            } else {
                allowed.join(", ")
            };
            let release = app.map(|info| info.release.clone()).unwrap_or_default();
            let system = app.map(|info| info.system.clone()).unwrap_or_default();
            rows.push(vec![
                device.name.clone(),
                status,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                scopes,
                kind_label(device.kind).to_owned(),
                release.clone(),
                String::new(),
            ]);
            data.push(json!({
                "device": id, "name": device.name, "kind": kind_label(device.kind),
                "worker": false, "is": its.is, "online": its.is_online(),
                "suspended": its.is == DeviceIs::Suspended, "seen_ms": its.seen_ms,
                "gateway": false, "this": id == this,
                "release": release, "system": system, "switches": its.switches,
            }));
        }
    }
    match &tag {
        Some(tag) if rows.is_empty() => out.say(format!("No device is tagged {tag}.")),
        _ => out.table(&rows),
    }
    out.data(&data);
}

pub fn isnt_there(name: &str, its: &DeviceState) -> CliError {
    if its.is == DeviceIs::Restarting {
        return CliError::unreachable(format!("{name} is updating, and back soon"));
    }
    let text = formatting::format_offline_device(name, None, its.seen_ms, now_ms());
    CliError::unreachable(text.trim_end_matches('.'))
        .detail("Check that it's on, and on the same network or VPN as your gateway.")
        .hint(format!(
            "meh doctor, on {name} itself. If meh is gone there, set it up again under Settings > Devices in the app"
        ))
}

pub async fn doctor(device: Option<&str>, report: bool, out: Out) -> Result<()> {
    if let Some(wanted) = device {
        let reach = gateway_client::connect().await?;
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
        count => Err(format!(
            "{} on {name}",
            formatting::pluralize(count as u64, "problem")
        )
        .into()),
    }
}
