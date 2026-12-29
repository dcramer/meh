use meh_link::{
    api::{
        DerivedStates, Index,
        devices::DeviceIs,
        sign_ins::SignInTo,
        todos::{Todo, What},
        updates::{Act, UpdateState},
    },
    hardware::{Compute, Gpu, Hardware, Maker, RunsOn, Use},
    trust_alert::TrustAlert,
};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};

const TEAMS: [&str; 10] = [
    "billing", "search", "mobile", "docs", "checkout", "media", "auth", "metrics", "email", "maps",
];
const PARTS: [&str; 7] = ["api", "web", "worker", "cli", "infra", "sdk", "admin"];
const PLACES: [&str; 5] = ["atlas", "truckee", "office", "rack", "build"];
const GROUPS: [&str; 3] = ["Work", "Personal", "Clients"];

const AFTER_ANY_REAL_ONE_MS: u64 = 1 << 42;

pub(crate) fn hardware() -> [Option<Hardware>; 7] {
    let gpu = |maker, name: &str, memory_gb, compute| Gpu {
        maker: Some(maker),
        name: Some(name.into()),
        memory_gb: Some(memory_gb),
        shares_system_memory: Some(false),
        driver_runs_on: Some(RunsOn::Linux),
        compute: Some(compute),
        threads_can_use_it_for: Some(vec![Use::Compute, Use::Drawing]),
        ..Gpu::default()
    };
    let with = |system: &str, cpu: &str, gpus| {
        Some(Hardware {
            system: Some(system.into()),
            cpu: Some(cpu.into()),
            gpus: Some(gpus),
            still_looking: false,
        })
    };
    let geforce = |name, memory_gb| gpu(Maker::Nvidia, name, memory_gb, Compute::Cuda);
    let ubuntu = "Ubuntu 24.04.4 LTS";
    [
        with(
            ubuntu,
            "AMD RYZEN AI MAX+ 395 w/ Radeon 8060S",
            vec![Gpu {
                shares_system_memory: Some(true),
                threads_can_use_it_for: Some(vec![]),
                ..gpu(Maker::Amd, "Radeon 8060S Graphics", 63, Compute::Rocm)
            }],
        ),
        with(
            "Debian 13",
            "AMD Ryzen Threadripper 7980X 64-Cores",
            vec![Gpu {
                count: Some(2),
                ..geforce("NVIDIA GeForce RTX 4090", 24)
            }],
        ),
        with(ubuntu, "Intel(R) Xeon(R) E-2288G CPU @ 3.70GHz", vec![]),
        None,
        with(
            ubuntu,
            "13th Gen Intel(R) Core(TM) i9-13900K",
            vec![
                geforce("NVIDIA GeForce RTX 4080", 16),
                Gpu {
                    memory_gb: None,
                    shares_system_memory: Some(true),
                    ..gpu(
                        Maker::Intel,
                        "Raptor Lake-S GT1 [UHD Graphics 770]",
                        0,
                        Compute::None,
                    )
                },
            ],
        ),
        with(
            "macOS 26.1",
            "Apple M4",
            vec![Gpu {
                shares_system_memory: Some(true),
                driver_runs_on: Some(RunsOn::Macos),
                ..gpu(Maker::Apple, "Apple M4", 16, Compute::Metal)
            }],
        ),
        with(
            ubuntu,
            "12th Gen Intel(R) Core(TM) i9-12900K",
            vec![Gpu {
                driver_runs_on: Some(RunsOn::Windows),
                ..geforce("NVIDIA GeForce RTX 3080 Ti", 12)
            }],
        ),
    ]
}

pub struct FleetFixture(Vec<Member>);

struct Member {
    project: ProjectId,
    profile: ProfileId,
    device: DeviceId,
    connector: ConnectorId,
}

impl FleetFixture {
    pub fn pretended() -> Option<Self> {
        let size = meh_link::dev_overrides::crowd()?;
        Some(Self::of(size, AFTER_ANY_REAL_ONE_MS))
    }

    pub(crate) fn of(size: usize, now: u64) -> Self {
        let member = |_| Member {
            project: ProjectId::made_at(now),
            profile: ProfileId::made_at(now),
            device: DeviceId::made_at(now),
            connector: ConnectorId::made_at(now),
        };
        Self((0..size).map(member).collect())
    }

    pub fn join(&self, index: &mut Index) {
        let mut workers = index.workers.keys().copied();
        let worker = workers.find(|id| index.device(*id).is_online());
        let said = worker.map(|id| index.device(id).into_owned());
        let state = &mut index.state;
        let project = state.real_projects().next().map(|(_, its)| its.clone());
        let profile = state.profiles.values().next().cloned();
        let connector = state.connectors.values().next().cloned();
        let device = worker.and_then(|id| Some((state.devices.get(&id)?, index.workers.get(&id)?)));
        let device = device.map(|(device, info)| (device.clone(), info.clone()));
        let kinds = hardware();
        for (at, member) in self.0.iter().enumerate() {
            let team = TEAMS[at % TEAMS.len()];
            let round = at / TEAMS.len();
            let part = PARTS[round % PARTS.len()];
            let again = match round / PARTS.len() {
                0 => String::new(),
                times => format!("-{}", times + 1),
            };
            let name = format!("{team}-{part}{again}");
            if let Some(mut it) = project.clone() {
                it.remote = Some(format!("github.com/acme/{name}"));
                it.name.clone_from(&name);
                state.projects.entry(member.project).or_insert(it);
            }
            if let Some(mut it) = profile.clone() {
                it.account = Account::Subscription {
                    email: Some(format!("{part}{again}@{team}.example")),
                    plan: Some("max".into()),
                    organization: None,
                };
                it.name = format!("{} for {name}", it.harness.name());
                state.profiles.entry(member.profile).or_insert(it);
            }
            if let Some(mut it) = connector.clone() {
                it.name = format!("{name} tools");
                state.connectors.entry(member.connector).or_insert(it);
            }
            if let Some((mut it, mut info)) = device.clone() {
                it.name = format!("{}-{:02}", PLACES[at % PLACES.len()], at + 1);
                it.gateway = None;
                it.tags = [format!("{team}-runner")].into();
                it.group = (at % 4 == 0).then(|| GROUPS[at / 4 % GROUPS.len()].to_owned());
                info.online = at % 9 != 8;
                info.wsl = None;
                info.hardware = kinds[at % kinds.len()].clone();
                let known = self.0.iter().skip(at % 3).step_by(3);
                info.projects.has.extend(known.map(|member| member.project));
                info.agents
                    .profiles
                    .extend(self.0.iter().map(|it| it.profile));
                state.devices.entry(member.device).or_insert(it);
                let mut its = said.clone().unwrap_or_default();
                if !info.online {
                    its.is = DeviceIs::Offline;
                }
                index.workers.entry(member.device).or_insert(info);
                if let Some(states) = &mut index.states {
                    states.devices.entry(member.device).or_insert(its);
                    for its in states.extensions.values_mut() {
                        let like = worker.and_then(|id| its.on.get(&id)).cloned();
                        if let Some(like) = like {
                            its.on.entry(member.device).or_insert(like);
                        }
                    }
                }
            }
        }
        let tags = DerivedStates::of(index, crate::now_ms()).tags;
        if let Some(states) = &mut index.states {
            states.tags = tags;
        }
        self.need_things(index);
    }

    fn need_things(&self, index: &mut Index) {
        let profile = index.state.profiles.keys().next().copied();
        let devices: Vec<_> = self.0.iter().map(|its| its.device).take(20).collect();
        let about = |about| {
            move |device: &DeviceId| What::Device {
                device: *device,
                about,
            }
        };
        let of = |at: usize, many: usize| devices.iter().skip(at).take(many);
        let signed_out = profile.into_iter().flat_map(|profile| {
            of(5, 7).map(move |on| {
                let on = Some(*on);
                What::SignIn(SignInTo::Profile { profile, on })
            })
        });
        let failed = of(17, 1).map(|id| What::FailedUpdate { failed_update: *id });
        let agents = of(18, 1).zip(Harness::IN_MEH);
        let agents = agents.map(|(id, agent)| What::FailedAgent {
            failed_on: *id,
            agent,
        });
        let extensions = index.state.extension_ids();
        let extensions = extensions.filter_map(|id| id.parse().ok()).take(2);
        let extensions = extensions.map(|extension| What::Extension { extension });
        let all = of(0, 1)
            .map(about(TrustAlert::CopiedKey))
            .chain(of(1, 4).map(about(TrustAlert::Joined)))
            .chain(signed_out)
            .chain(of(12, 5).map(about(TrustAlert::Outdated)))
            .chain(failed)
            .chain(agents)
            .chain(extensions);
        let all: Vec<_> = all.collect();
        for what in all {
            if index.todos.iter().all(|its| its.what != what) {
                index.todos.push(Todo {
                    what,
                    since_ms: 1,
                    is_put_off: false,
                    runs_nothing: false,
                    isnt_installed: false,
                });
            }
        }
        let can = UpdateState {
            can: Some(Act::Update),
            ..UpdateState::default()
        };
        let updates = index.updates.get_or_insert_default();
        updates.extend(of(12, 6).map(|id| (*id, can.clone())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;

    #[test]
    fn a_crowd_joins_once_and_never_shares_a_name() {
        let mut index = Bench::new().index;
        let crowd = FleetFixture::of(100, 1);
        crowd.join(&mut index);
        crowd.join(&mut index);
        let names = index.state.projects.values().map(|its| &its.name);
        let names: std::collections::BTreeSet<_> = names.collect();
        assert_eq!(names.len(), 101);
    }
}
