use super::{Answer, known_computers};
use crate::local_device::LocalDevice;
use meh_link::{
    api::worker_rpc::KnownComputer,
    hardware::Hardware,
    release::name_and_commit,
    system_load::{ResourcePressure, SystemLoad},
};
use meh_proto::{extension::tags_which, thread::ThreadTarget};
use serde::Serialize;
use serde_json::Number;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Not,
};

const GB: u64 = 1_000_000_000;
const GIB: u64 = 1 << 30;

#[derive(Serialize)]
struct Devices<'a> {
    devices: Vec<Device<'a>>,
}

#[derive(Serialize)]
pub struct Device<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Not::not")]
    this_device: bool,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turns_running: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    most_turns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    meh: Option<String>,
    #[serde(flatten)]
    room: Option<Room>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    low: &'a [ResourcePressure],
    tags: &'a BTreeSet<String>,
    #[serde(skip_serializing_if = "Not::not")]
    in_wsl: bool,
    hardware: Option<&'a Hardware>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    extensions_missing: &'a BTreeMap<String, String>,
    profiles: &'a [String],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    profiles_needing_sign_in: &'a [String],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Online,
    Updating,
    Offline,
}

#[derive(Serialize)]
struct Room {
    cpu_cores: u32,
    cpu_percent: u8,
    memory_left_gb: Number,
    memory_gb: u64,
    disk_left_gb: Number,
}

fn left(bytes: u64, unit: u64) -> Number {
    let tenths = bytes.saturating_mul(10) / unit;
    let (whole, tenth) = (tenths / 10, tenths % 10);
    let exact = (whole < 10 && tenth > 0).then(|| Number::from_f64(tenths as f64 / 10.));
    exact.flatten().unwrap_or(whole.into())
}

impl Room {
    fn of(load: &SystemLoad) -> Self {
        Self {
            cpu_cores: load.cores,
            cpu_percent: load.cpu_percent,
            memory_left_gb: left(load.memory.left_bytes, GIB),
            memory_gb: load.memory.all_bytes.div_ceil(GIB),
            disk_left_gb: left(load.disk.left_bytes, GB),
        }
    }
}

fn time(ms: u64) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(ms.try_into().ok()?).ok()?;
    Some(at.strftime("%Y-%m-%dT%H:%MZ").to_string())
}

impl<'a> Device<'a> {
    pub fn of(KnownComputer { its, gone_ms, .. }: &'a KnownComputer) -> Self {
        let state = match (its.online, its.is_updating) {
            (true, _) => State::Online,
            (false, true) => State::Updating,
            (false, false) => State::Offline,
        };
        let load = its.load.as_ref().filter(|_| its.online);
        let gone_ms = gone_ms.filter(|_| state == State::Offline);
        Self {
            name: &its.name,
            this_device: false,
            state,
            offline_since: gone_ms.and_then(time),
            turns_running: its.online.then_some(its.running),
            most_turns: load.map(|load| load.most_turns).filter(|most| *most > 0),
            meh: (!its.release.is_empty()).then(|| name_and_commit(&its.release)),
            room: load.map(Room::of),
            low: load.map_or(&[], |_| &its.short_of),
            tags: &its.tags,
            in_wsl: its.in_wsl,
            hardware: its.hardware.as_ref(),
            extensions_missing: &its.lacks,
            profiles: &its.profiles,
            profiles_needing_sign_in: &its.to_sign_in,
        }
    }
}

pub async fn list(local_device: &LocalDevice, target: ThreadTarget, tag: Option<&str>) -> Answer {
    let mut all = known_computers(local_device, target).await?;
    let tag = tag.map(str::to_lowercase);
    let extension = tag.as_deref().and_then(tags_which);
    let has = |computer: &KnownComputer, tag: &String| computer.its.tags.contains(tag);
    let lacks = |computer: &KnownComputer| {
        extension.is_some_and(|extension| computer.its.lacks.contains_key(extension))
    };
    if let Some(tag) = &tag {
        let has_any = all.iter().any(|computer| has(computer, tag));
        all.retain(|computer| has(computer, tag) || !has_any && lacks(computer));
    }
    let devices = all.iter().map(|computer| Device {
        this_device: computer.its.id == local_device.own(),
        ..Device::of(computer)
    });
    let devices = Devices {
        devices: devices.collect(),
    };
    Ok(serde_json::to_string(&devices).map_err(|error| error.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{hardware::Gpu, placement, system_load};
    use meh_proto::id::DeviceId;
    use serde_json::{Value, json};

    fn atlas() -> KnownComputer {
        KnownComputer {
            its: placement::Computer {
                id: DeviceId::made_at(1),
                name: "atlas".into(),
                tags: ["linux".to_owned()].into(),
                online: true,
                profiles: vec!["Codex".into()],
                to_sign_in: vec![],
                running: 6,
                load: Some(SystemLoad {
                    cores: 32,
                    cpu_percent: 17,
                    average: 1.,
                    memory: system_load::Capacity {
                        left_bytes: 82 * GIB + 5,
                        all_bytes: 125 * GIB + 5,
                    },
                    disk: system_load::Capacity {
                        left_bytes: 1_900 * GB,
                        all_bytes: 4_000 * GB,
                    },
                    most_turns: 16,
                }),
                short_of: vec![],
                is_updating: false,
                lacks: BTreeMap::new(),
                release: String::new(),
                in_wsl: false,
                hardware: Some(Hardware {
                    gpus: Some(vec![]),
                    ..Hardware::default()
                }),
            },
            gone_ms: Some(1_797_930_840_000),
            streams_files: true,
            starts_in_others: true,
        }
    }

    fn said(of: &KnownComputer) -> Value {
        json!(Device::of(of))
    }

    #[test]
    fn only_what_there_is_to_say_is_said() {
        let expected = r#"{"name":"atlas","state":"online","turns_running":6,"most_turns":16,"cpu_cores":32,"cpu_percent":17,"memory_left_gb":82,"memory_gb":126,"disk_left_gb":1900,"tags":["linux"],"hardware":{"gpus":[]},"profiles":["Codex"]}"#;
        assert_eq!(
            serde_json::to_string(&Device::of(&atlas())).unwrap(),
            expected
        );

        let mut its = atlas();
        its.its.short_of = vec![ResourcePressure::Memory, ResourcePressure::Cpu];
        its.its.in_wsl = true;
        its.its.lacks = [("blender".to_owned(), "a restart".to_owned())].into();
        its.its.to_sign_in = vec!["Claude".into()];
        its.its.release = "0.1.1".into();
        its.its.hardware = Some(Hardware {
            gpus: Some(vec![Gpu::default()]),
            ..Hardware::default()
        });
        let said = said(&its);
        assert_eq!(said["low"], json!(["memory", "cpu"]));
        assert_eq!(said["in_wsl"], true);
        assert_eq!(said["extensions_missing"], json!({"blender": "a restart"}));
        assert_eq!(said["profiles_needing_sign_in"], json!(["Claude"]));
        assert_eq!(said["meh"], name_and_commit("0.1.1"));
        assert_eq!(
            said["hardware"],
            json!(its.its.hardware),
            "as the device said it"
        );
    }

    #[test]
    fn the_last_gigabytes_are_told_apart_from_none() {
        let said = |bytes| left(bytes, GIB).to_string();
        let sizes = [0, GIB / 2, 3 * GIB, 10 * GIB - 1, 10 * GIB + GIB / 2];
        assert_eq!(sizes.map(said), ["0", "0.5", "3", "9.9", "10"]);
    }

    #[test]
    fn a_device_thats_off_says_since_when_and_not_how_busy_it_was() {
        let mut its = atlas();
        its.its.online = false;
        its.its.hardware = None;
        let expected = json!({
            "name": "atlas", "state": "offline", "offline_since": "2026-12-22T09:14Z",
            "tags": ["linux"], "hardware": null, "profiles": ["Codex"]
        });
        assert_eq!(said(&its), expected);
        its.its.is_updating = true;
        let updating = said(&its);
        assert_eq!(updating["state"], "updating");
        assert_eq!(updating.get("offline_since"), None);
    }
}
