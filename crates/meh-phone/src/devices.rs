use crate::view::icon;
use meh_client::{devices, limits::capital};
use meh_link::{
    api::{Index, agents::Presence, devices::DeviceIs},
    pairing::DeviceKind,
    release::name as version_name,
    shared::Device,
};
use meh_proto::{id::DeviceId, profile::Harness};
use serde_json::{Value, json};

fn is_computer(device: &Device) -> bool {
    device.kind == DeviceKind::Computer
}

fn system_name(system: &str) -> &str {
    match system {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "ios" => "iOS",
        "android" => "Android",
        other => other,
    }
}

fn state(index: &Index, id: DeviceId, device: &Device, now: u64) -> String {
    let its = index.device(id);
    let was_open = index.apps.contains_key(&id);
    match device.kind {
        DeviceKind::Computer => devices::since_when(&its, now),
        DeviceKind::Script if !was_open && its.is != DeviceIs::Suspended => "Script".to_owned(),
        _ => devices::seen(&its, now),
    }
}

pub fn online(index: &Index) -> String {
    let all = index.state.devices.iter();
    let computers: Vec<_> = all.filter(|(_, device)| is_computer(device)).collect();
    let is_online = |(id, _): &&(&DeviceId, &Device)| index.device(**id).is_online();
    match (computers.iter().filter(is_online).count(), computers.len()) {
        (_, 0) => String::new(),
        (online, all) if online == all => format!("{all} online"),
        (online, all) => format!("{online} of {all} online"),
    }
}

pub fn list(index: &Index, own: DeviceId, now: u64) -> Vec<Value> {
    let mut all: Vec<_> = index.state.devices.iter().collect();
    all.sort_by_key(|(_, device)| (device.gateway.is_none(), device.name.to_lowercase()));
    let all = all.into_iter();
    all.map(|(id, device)| one(index, *id, device, own, now))
        .collect()
}

fn one(index: &Index, id: DeviceId, device: &Device, own: DeviceId, now: u64) -> Value {
    let (worker, app) = (index.workers.get(&id), index.apps.get(&id));
    let its = index.device(id);
    let agents = |are: fn(Presence) -> bool| {
        let all = Harness::ALL.into_iter();
        let all = all.filter(|harness| are(its.presence(*harness)));
        all.collect::<Vec<_>>()
    };
    let here = agents(|is| is == Presence::Here);
    let coming = agents(Presence::is_on_its_way);
    let slugs = |of: &[Harness]| of.iter().map(|it| it.slug()).collect::<Vec<_>>();
    let fact = |says: &'static str| move |of: &Harness| json!({"name": of.name(), "says": says});
    let facts = here.iter().map(fact("Installed"));
    let facts = facts.chain(coming.iter().map(fact("Installing")));
    let system = worker.map(|it| &it.system).or(app.map(|it| &it.system));
    let release = worker.map(|it| &it.update.release);
    let release = release.or(app.map(|it| &it.release));
    json!({
        "id": id,
        "name": device.name,
        "icon": icon(index, id),
        "gateway": device.gateway.is_some(),
        "you": id == own,
        "online": its.is_online() || id == own,
        "worker": is_computer(device),
        "state": state(index, id, device, now),
        "needs_you": its.needs_you,
        "tags": index.tags_of(id),
        "agents": slugs(&here),
        "installing_agents": slugs(&coming),
        "agent_facts": facts.collect::<Vec<_>>(),
        "system": system.map(|system| system_name(system)).unwrap_or_default(),
        "release": release.map(|release| capital(&version_name(release))).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{AppInfo, WorkerInfo},
        concern::Suspended,
        keys::DeviceKey,
    };

    const NOW: u64 = 1_797_300_000_000;
    const HOUR: u64 = 60 * 60 * 1000;

    struct Bench {
        index: Index,
        laptop: DeviceId,
        app: DeviceId,
        phone: DeviceId,
        script: DeviceId,
    }

    fn bench() -> Bench {
        let [laptop, app, phone, script] = [1, 2, 3, 4].map(DeviceId::made_at);
        let mut index = Index::default();
        for (id, name, kind) in [
            (laptop, "MacBook", DeviceKind::Computer),
            (app, "MacBook", DeviceKind::App),
            (phone, "iPhone", DeviceKind::Phone),
            (script, "ci", DeviceKind::Script),
        ] {
            let device = Device::new(name.into(), kind, DeviceKey::generate().public());
            index.state.devices.insert(id, device);
        }
        let mut worker = WorkerInfo {
            online: true,
            system: "macos".into(),
            ..WorkerInfo::default()
        };
        worker.update.release = "0.1.1-dev.1538+ed7e7f5".into();
        worker.agents.installed = vec![Harness::ClaudeCode.name().into()];
        index.workers.insert(laptop, worker);
        for (id, online, system) in [(app, false, "macos"), (phone, true, "ios")] {
            let info = AppInfo {
                online,
                seen_ms: NOW - 5 * HOUR,
                release: "0.1.1".into(),
                system: system.into(),
                ..AppInfo::default()
            };
            index.apps.insert(id, info);
        }
        Bench {
            index,
            laptop,
            app,
            phone,
            script,
        }
    }

    fn its(bench: &Bench, id: DeviceId) -> Value {
        let all = list(&bench.index, bench.phone, NOW);
        let its = all.into_iter().find(|it| it["id"] == json!(id));
        its.expect("it's listed")
    }

    #[test]
    fn a_closed_app_was_seen_and_only_a_computer_is_offline() {
        let mut bench = bench();
        assert_eq!(its(&bench, bench.laptop)["state"], "Online");
        assert_eq!(its(&bench, bench.app)["state"], "Seen 5 hours ago");
        assert_eq!(its(&bench, bench.phone)["state"], "Connected");
        assert_eq!(its(&bench, bench.script)["state"], "Script");
        assert_eq!(online(&bench.index), "1 online");

        let worker = bench.index.workers.get_mut(&bench.laptop).unwrap();
        (worker.online, worker.gone_ms) = (false, Some(NOW - HOUR));
        let state = its(&bench, bench.laptop)["state"].clone();
        assert!(state.as_str().unwrap().starts_with("Offline since "));
        assert_eq!(online(&bench.index), "0 of 1 online");

        let script = bench.index.state.devices.get_mut(&bench.script).unwrap();
        let (since_ms, why) = (1, None);
        script.suspended = Some(Suspended { since_ms, why });
        assert_eq!(its(&bench, bench.script)["state"], "Suspended");
        assert_eq!(online(&Index::default()), "");
    }

    #[test]
    fn a_devices_facts_are_names_and_not_what_programs_call_them() {
        let bench = bench();
        let laptop = its(&bench, bench.laptop);
        assert_eq!(laptop["system"], "macOS");
        assert_eq!(laptop["release"], "Build 1538");
        assert_eq!(laptop["agents"], json!(["claude"]));
        let facts = json!([{"name": "Claude Code", "says": "Installed"}]);
        assert_eq!(laptop["agent_facts"], facts);
        assert_eq!(its(&bench, bench.phone)["system"], "iOS");
        assert_eq!(its(&bench, bench.app)["release"], "0.1.1");
    }

    #[test]
    fn the_gateway_is_first_then_they_go_by_name() {
        let mut bench = bench();
        let laptop = bench.index.state.devices.get_mut(&bench.laptop).unwrap();
        laptop.name = "zeus".into();
        laptop.gateway = Some(meh_link::shared::Gateway {
            addresses: vec![],
            certificate: meh_link::pairing::Bytes(vec![0; 32]),
        });
        let all = list(&bench.index, bench.phone, NOW);
        let names: Vec<_> = all.iter().map(|its| its["name"].clone()).collect();
        assert_eq!(names, ["zeus", "ci", "iPhone", "MacBook"]);
    }
}
