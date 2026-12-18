use crate::words;
use meh_link::{
    api::Index,
    concern::{Concern, Suspended},
    pairing::DeviceKind,
    place,
    shared::{Device, Op},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum About {
    Concern(Concern),
    SignIn(ProfileId),
}

impl About {
    pub fn name(self) -> &'static str {
        match self {
            Self::Concern(concern) => concern.name(),
            Self::SignIn(_) => "sign_in",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub device: DeviceId,
    pub about: About,
    pub since_ms: Option<u64>,
}

impl Ask {
    pub fn tag(&self) -> String {
        format!("{}-{}", self.about.name(), self.device)
    }

    fn is_about_joining(&self) -> bool {
        self.about == About::Concern(Concern::Joined)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Update,
    Remove,
    Suspend,
    Settle(Concern),
    RunNoThreads,
    SignIn(ProfileId),
}

const NO_NEW_WORK: &str = "It takes no new work until then.";

struct Words {
    of_one: &'static str,
    of_several: &'static str,
    advice: &'static str,
    settle: Option<&'static str>,
}

const SIGN_IN: Words = Words {
    of_one: " isn't signed in",
    of_several: " aren't signed in",
    advice: "It can't run threads until then.",
    settle: None,
};

fn words_for(about: About) -> Words {
    match about {
        About::Concern(concern) => words_for_a_concern(concern),
        About::SignIn(_) => SIGN_IN,
    }
}

fn words_for_a_concern(concern: Concern) -> Words {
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

pub fn open(index: &Index, own: DeviceId) -> Vec<Ask> {
    let of = |(id, device): (&DeviceId, &Device)| {
        let (id, is_out) = (*id, device.suspended.is_some());
        let its = device.concerns.clone().into_iter().filter(move |_| !is_out);
        its.map(move |(concern, since_ms)| Ask {
            device: id,
            about: About::Concern(concern),
            since_ms: Some(since_ms),
        })
    };
    let mut all: Vec<_> = index.state.devices.iter().flat_map(of).collect();
    if all.iter().any(|it| it.device == own) {
        all.retain(|it| it.device == own && !it.is_about_joining());
        return all;
    }
    all.sort_by_key(|it| it.since_ms);
    let sign_ins = place::sign_ins_wanted(index).into_iter();
    all.extend(sign_ins.map(|(device, profile)| Ask {
        device,
        about: About::SignIn(profile),
        since_ms: None,
    }));
    all
}

pub fn has_another_client(index: &Index, own: DeviceId) -> bool {
    let mut others = index.state.devices.iter().filter(|(id, _)| **id != own);
    others.any(|(_, device)| {
        device.kind == DeviceKind::App && device.concerns.is_empty() && device.suspended.is_none()
    })
}

pub fn grouped(asks: Vec<Ask>) -> Vec<Vec<Ask>> {
    let mut all = BTreeMap::<_, Vec<_>>::new();
    for ask in asks {
        let concern = match ask.about {
            About::Concern(concern) => Some(concern),
            About::SignIn(_) => None,
        };
        let comes_last = concern.is_none();
        all.entry((comes_last, concern)).or_default().push(ask);
    }
    all.into_values().collect()
}

pub fn line(about: About, names: &[String]) -> String {
    let words = words_for(about);
    match names {
        [name] => format!("{name}{}", words.of_one),
        _ => {
            let devices = words::count(names.len() as u64, "device");
            format!("{devices}{}", words.of_several)
        }
    }
}

pub fn advice(about: About) -> &'static str {
    words_for(about).advice
}

pub fn detail(index: &Index, ask: &Ask, now: u64) -> String {
    let since = ask.since_ms.map(|since| words::when(since, now));
    let since = since.unwrap_or_default();
    let kind = index.state.devices.get(&ask.device).map(|it| it.kind);
    let what = match kind {
        Some(DeviceKind::Computer) | None => "Runs threads",
        Some(DeviceKind::App) => "App",
        Some(DeviceKind::Phone) => "Phone",
        Some(DeviceKind::Script) => "Script",
    };
    match ask.about {
        About::Concern(Concern::Joined) => format!("{what}, {since}"),
        About::Concern(Concern::CopiedKey) => {
            format!("Two devices use its key. Noticed {since}")
        }
        About::Concern(Concern::Outdated | Concern::Unknown) => advice(ask.about).to_owned(),
        About::SignIn(profile) => {
            let Some(its) = index.state.profiles.get(&profile) else {
                return String::new();
            };
            let agent = its.harness.short_name();
            match &its.account {
                Account::Subscription {
                    email: Some(email), ..
                } => format!("Sign in to {agent} as {email}"),
                _ => format!("Sign in to {agent}"),
            }
        }
    }
}

pub fn answers(ask: &Ask, own: DeviceId) -> Vec<Answer> {
    let concern = match ask.about {
        About::SignIn(profile) => return vec![Answer::RunNoThreads, Answer::SignIn(profile)],
        About::Concern(_) if ask.device == own => return vec![Answer::Remove],
        About::Concern(concern) => concern,
    };
    match concern {
        Concern::Outdated => vec![Answer::Update],
        Concern::Joined => vec![Answer::Remove, Answer::Settle(concern)],
        Concern::CopiedKey => vec![Answer::Settle(concern), Answer::Suspend],
        Concern::Unknown => vec![Answer::Suspend],
    }
}

pub fn label(answer: Answer, about: About) -> &'static str {
    match answer {
        Answer::Update => "Update",
        Answer::Remove => "Remove…",
        Answer::Suspend => "Suspend",
        Answer::Settle(_) => words_for(about).settle.unwrap_or("Ignore"),
        Answer::RunNoThreads => "Don't run threads",
        Answer::SignIn(_) => "Sign in",
    }
}

pub fn settle(device: DeviceId, concern: Concern) -> Op {
    Op::DeviceConcern {
        id: device,
        concern,
        since_ms: None,
    }
}

pub fn run_no_threads(device: DeviceId) -> Op {
    Op::DeviceThreads {
        id: device,
        on: false,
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
    use meh_link::{api::WorkerInfo, keys::DeviceKey, shared::Profile};
    use meh_proto::profile::Harness;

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
            open.map(|it| (it.device, it.about)).collect::<Vec<_>>()
        };
        let joined = (script, About::Concern(Concern::Joined));
        let copied = (worker, About::Concern(Concern::CopiedKey));
        assert_eq!(raised(script, Concern::Joined, 9), [joined]);
        assert_eq!(raised(worker, Concern::CopiedKey, 5), [copied, joined]);
        assert_eq!(raised(own, Concern::Joined, 7), []);
        let itself = (own, About::Concern(Concern::CopiedKey));
        assert_eq!(raised(own, Concern::CopiedKey, 8), [itself]);
    }

    #[test]
    fn a_device_that_could_run_nothing_asks_you_to_sign_in_or_to_leave_it() {
        let mut index = index(&[(1, DeviceKind::App), (2, DeviceKind::Computer)]);
        let ids: Vec<_> = index.state.devices.keys().copied().collect();
        let [own, worker] = ids[..] else {
            panic!("there are two");
        };
        let claude = ProfileId::made_at(3);
        let account = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("max".into()),
        };
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(claude, profile);
        let info = WorkerInfo {
            online: true,
            own_sign_ins: Some(BTreeMap::new()),
            ..WorkerInfo::default()
        };
        index.workers.insert(worker, info);
        let asks = open(&index, own);
        let [ask] = asks[..] else {
            panic!("{asks:?}");
        };
        assert_eq!((ask.device, ask.about), (worker, About::SignIn(claude)));
        assert_eq!(
            detail(&index, &ask, 1),
            "Sign in to Claude as dana@acme.dev"
        );
        let both = [Answer::RunNoThreads, Answer::SignIn(claude)];
        assert_eq!(answers(&ask, own), both);

        let device = index.state.devices.get_mut(&worker).unwrap();
        device.concerns.insert(Concern::Joined, 5);
        let groups = grouped(open(&index, own));
        let names: Vec<_> = groups.iter().map(|its| its[0].about.name()).collect();
        assert_eq!(names, ["joined", "sign_in"]);
        index.state.devices.get_mut(&worker).unwrap().no_threads = true;
        assert_eq!(open(&index, own).len(), 1, "it's settled");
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
            (5, DeviceKind::App),
        ]);
        let ids: Vec<_> = index.state.devices.keys().copied().collect();
        assert!(has_another_client(&index, ids[0]));
        let app = index.state.devices.get_mut(&ids[4]).unwrap();
        app.concerns.insert(Concern::Joined, 1);
        assert!(!has_another_client(&index, ids[0]));
    }

    #[test]
    fn each_question_is_one_line_however_many_devices_it_is_about() {
        let names = |all: &[&str]| all.iter().map(ToString::to_string).collect::<Vec<_>>();
        let (one, two) = (names(&["gpu-01"]), names(&["gpu-01", "gpu-02"]));
        assert_eq!(line(About::Concern(Concern::Joined), &one), "gpu-01 joined");
        assert_eq!(
            line(About::Concern(Concern::Joined), &two),
            "2 devices joined"
        );
        assert_eq!(
            line(About::Concern(Concern::CopiedKey), &one),
            "gpu-01's key was copied"
        );
        assert_eq!(
            line(About::Concern(Concern::CopiedKey), &two),
            "2 devices' keys were copied"
        );
        assert_eq!(
            line(About::Concern(Concern::Outdated), &one),
            "gpu-01 needs an update"
        );
        assert_eq!(
            line(About::Concern(Concern::Outdated), &two),
            "2 devices need an update"
        );
        assert_eq!(
            line(About::Concern(Concern::Unknown), &one),
            "gpu-01 needs a look"
        );
        let sign_in = About::SignIn(ProfileId::made_at(1));
        assert_eq!(line(sign_in, &one), "gpu-01 isn't signed in");
        assert_eq!(line(sign_in, &two), "2 devices aren't signed in");
    }

    #[test]
    fn no_app_offers_an_answer_the_gateway_would_refuse_or_ignore() {
        let (own, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let about = |device, concern| Ask {
            device,
            about: About::Concern(concern),
            since_ms: Some(1),
        };
        for concern in EVERY {
            assert_eq!(answers(&about(own, concern), own), [Answer::Remove]);
            let settles = answers(&about(other, concern), own).contains(&Answer::Settle(concern));
            assert_eq!(settles, words_for_a_concern(concern).settle.is_some());
        }
    }
}
