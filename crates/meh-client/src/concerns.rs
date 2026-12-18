use crate::words;
use meh_link::{
    api::Index,
    concern::{Concern, Suspended},
    pairing::DeviceKind,
    shared::{Device, Op},
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    pub device: DeviceId,
    pub concern: Concern,
    pub since_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Update,
    Remove,
    Suspend,
    Settle,
}

const NO_NEW_WORK: &str = "It takes no new work until then.";

struct Words {
    of_one: &'static str,
    of_several: &'static str,
    advice: &'static str,
    settle: Option<&'static str>,
}

fn words_for(concern: Concern) -> Words {
    match concern {
        Concern::Joined => Words {
            of_one: " joined",
            of_several: " joined",
            advice: "If it isn't yours, remove it in Settings.",
            settle: Some("It's mine"),
        },
        Concern::CopiedKey => Words {
            of_one: "'s key was copied",
            of_several: "' keys were copied",
            advice: "Two devices use it. Suspend it in Settings.",
            settle: Some("Ignore"),
        },
        Concern::Outdated => Words {
            of_one: " needs an update",
            of_several: " need an update",
            advice: NO_NEW_WORK,
            settle: None,
        },
        Concern::Unknown => Words {
            of_one: " needs a look",
            of_several: " need a look",
            advice: "Update this app to see why.",
            settle: None,
        },
    }
}

pub fn open(index: &Index, own: DeviceId) -> Vec<Open> {
    let of = |(id, device): (&DeviceId, &Device)| {
        let (id, is_out) = (*id, device.suspended.is_some());
        let its = device.concerns.clone().into_iter().filter(move |_| !is_out);
        its.map(move |(concern, since_ms)| Open {
            device: id,
            concern,
            since_ms,
        })
    };
    let mut all: Vec<_> = index.state.devices.iter().flat_map(of).collect();
    if all.iter().any(|it| it.device == own) {
        all.retain(|it| it.device == own && it.concern != Concern::Joined);
    }
    all.sort_by_key(|it| it.since_ms);
    all
}

pub fn has_another_client(index: &Index, own: DeviceId) -> bool {
    let mut others = index.state.devices.iter().filter(|(id, _)| **id != own);
    others.any(|(_, device)| {
        let has_a_screen = matches!(device.kind, DeviceKind::App | DeviceKind::Phone);
        has_a_screen && device.concerns.is_empty() && device.suspended.is_none()
    })
}

pub fn by_concern(open: &[Open]) -> BTreeMap<Concern, Vec<DeviceId>> {
    let mut all = BTreeMap::<_, Vec<_>>::new();
    for it in open {
        all.entry(it.concern).or_default().push(it.device);
    }
    all
}

pub fn line(concern: Concern, names: &[String]) -> String {
    let words = words_for(concern);
    match names {
        [name] => format!("{name}{}", words.of_one),
        _ => {
            let devices = words::count(names.len() as u64, "device");
            format!("{devices}{}", words.of_several)
        }
    }
}

pub fn advice(concern: Concern) -> &'static str {
    words_for(concern).advice
}

pub fn detail(index: &Index, open: &Open, now: u64) -> String {
    let since = words::when(open.since_ms, now);
    let kind = index.state.devices.get(&open.device).map(|it| it.kind);
    let what = match kind {
        Some(DeviceKind::Computer) | None => "Runs threads",
        Some(DeviceKind::App) => "App",
        Some(DeviceKind::Phone) => "Phone",
        Some(DeviceKind::Script) => "Script",
    };
    match open.concern {
        Concern::Joined => format!("{what}, {since}"),
        Concern::CopiedKey => format!("Two devices use its key. Noticed {since}"),
        Concern::Outdated | Concern::Unknown => words_for(open.concern).advice.to_owned(),
    }
}

pub fn answers(open: &Open, own: DeviceId) -> Vec<Answer> {
    if open.device == own {
        return vec![Answer::Remove];
    }
    match open.concern {
        Concern::Outdated => vec![Answer::Update],
        Concern::Joined => vec![Answer::Remove, Answer::Settle],
        Concern::CopiedKey => vec![Answer::Settle, Answer::Suspend],
        Concern::Unknown => vec![Answer::Suspend],
    }
}

pub fn label(answer: Answer, concern: Concern) -> &'static str {
    match answer {
        Answer::Update => "Update",
        Answer::Remove => "Remove…",
        Answer::Suspend => "Suspend",
        Answer::Settle => words_for(concern).settle.unwrap_or("Ignore"),
    }
}

pub fn settle(device: DeviceId, concern: Concern) -> Op {
    Op::DeviceConcern {
        id: device,
        concern,
        since_ms: None,
    }
}

pub fn suspend(index: &Index, device: DeviceId, now: u64) -> Option<Op> {
    let suspended = index.state.devices.get(&device)?.suspended_at(now);
    Some(Op::DeviceSuspended {
        id: device,
        suspended: Some(suspended),
    })
}

pub fn resume(device: DeviceId) -> Op {
    Op::DeviceSuspended {
        id: device,
        suspended: None,
    }
}

pub fn why_suspended(suspended: &Suspended) -> &'static str {
    match suspended.why {
        Some(Concern::CopiedKey) => "Its key was copied. Remove it and add it again for a new one.",
        Some(Concern::Joined | Concern::Outdated | Concern::Unknown) | None => {
            "It's cut off until you resume it."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::keys::DeviceKey;

    const EVERY: [Concern; 4] = [
        Concern::Joined,
        Concern::CopiedKey,
        Concern::Outdated,
        Concern::Unknown,
    ];

    fn index(kinds: &[(u64, DeviceKind)]) -> Index {
        let mut index = Index::default();
        for (at, kind) in kinds {
            let device = Device {
                name: format!("device-{at}"),
                kind: *kind,
                key: DeviceKey::generate().public(),
                gateway: None,
                tags: Default::default(),
                group: None,
                no_threads: false,
                most_turns: None,
                concerns: BTreeMap::new(),
                suspended: None,
            };
            let devices = &mut index.state.devices;
            devices.insert(DeviceId::made_at(*at), device);
        }
        index
    }

    #[test]
    fn questions_come_in_order_and_an_app_in_doubt_only_sees_its_own() {
        let mut index = index(&[
            (1, DeviceKind::App),
            (2, DeviceKind::Script),
            (3, DeviceKind::Computer),
        ]);
        let ids: Vec<_> = index.state.devices.keys().copied().collect();
        let [own, script, worker] = ids[..] else {
            panic!("there are three");
        };
        let mut raised = |id, concern, since_ms| {
            let device = index.state.devices.get_mut(&id).unwrap();
            device.concerns.insert(concern, since_ms);
            let open = open(&index, own).into_iter();
            open.map(|it| (it.device, it.concern)).collect::<Vec<_>>()
        };
        let joined = (script, Concern::Joined);
        let copied = (worker, Concern::CopiedKey);
        assert_eq!(raised(script, Concern::Joined, 9), [joined]);
        assert_eq!(raised(worker, Concern::CopiedKey, 5), [copied, joined]);
        assert_eq!(raised(own, Concern::Joined, 7), []);
        let itself = (own, Concern::CopiedKey);
        assert_eq!(raised(own, Concern::CopiedKey, 8), [itself]);
    }

    #[test]
    fn a_suspended_device_has_no_questions_left() {
        let mut index = index(&[(1, DeviceKind::Script)]);
        let device = index.state.devices.values_mut().next().unwrap();
        device.concerns.insert(Concern::CopiedKey, 1);
        assert_eq!(open(&index, DeviceId::made_at(9)).len(), 1);
        let device = index.state.devices.values_mut().next().unwrap();
        device.suspended = Some(Suspended {
            since_ms: 2,
            why: None,
        });
        assert_eq!(open(&index, DeviceId::made_at(9)), []);
    }

    #[test]
    fn another_client_is_one_that_could_let_this_one_back_in() {
        let mut index = index(&[
            (1, DeviceKind::App),
            (2, DeviceKind::Computer),
            (3, DeviceKind::Script),
            (4, DeviceKind::Phone),
        ]);
        let ids: Vec<_> = index.state.devices.keys().copied().collect();
        assert!(has_another_client(&index, ids[0]));
        let phone = index.state.devices.get_mut(&ids[3]).unwrap();
        phone.concerns.insert(Concern::Joined, 1);
        assert!(!has_another_client(&index, ids[0]));
    }

    #[test]
    fn each_question_is_one_line_however_many_devices_it_is_about() {
        let names = |all: &[&str]| all.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (one, two) = (names(&["gpu-01"]), names(&["gpu-01", "gpu-02"]));
        assert_eq!(line(Concern::Joined, &one), "gpu-01 joined");
        assert_eq!(line(Concern::Joined, &two), "2 devices joined");
        assert_eq!(line(Concern::CopiedKey, &one), "gpu-01's key was copied");
        assert_eq!(
            line(Concern::CopiedKey, &two),
            "2 devices' keys were copied"
        );
        assert_eq!(line(Concern::Outdated, &one), "gpu-01 needs an update");
        assert_eq!(line(Concern::Outdated, &two), "2 devices need an update");
        assert_eq!(line(Concern::Unknown, &one), "gpu-01 needs a look");
    }

    #[test]
    fn no_app_offers_an_answer_the_gateway_would_refuse_or_ignore() {
        let (own, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let about = |device, concern| Open {
            device,
            concern,
            since_ms: 1,
        };
        for concern in EVERY {
            assert_eq!(answers(&about(own, concern), own), [Answer::Remove]);
            let settles = answers(&about(other, concern), own).contains(&Answer::Settle);
            assert_eq!(settles, words_for(concern).settle.is_some());
        }
    }
}
