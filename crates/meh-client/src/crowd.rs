use meh_link::api::{Index, devices::DeviceIs};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    profile::Account,
};

const TEAMS: [&str; 10] = [
    "billing", "search", "mobile", "docs", "checkout", "media", "auth", "metrics", "email", "maps",
];
const PARTS: [&str; 7] = ["api", "web", "worker", "cli", "infra", "sdk", "admin"];
const PLACES: [&str; 5] = ["atlas", "truckee", "office", "rack", "build"];
const GROUPS: [&str; 3] = ["Work", "Personal", "Clients"];

const AFTER_ANY_REAL_ONE_MS: u64 = 1 << 42;

pub struct Crowd(Vec<Member>);

struct Member {
    project: ProjectId,
    profile: ProfileId,
    device: DeviceId,
    connector: ConnectorId,
}

impl Crowd {
    pub fn pretended() -> Option<Self> {
        let size = meh_link::pretend::crowd()?;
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
        let worker = index
            .workers
            .keys()
            .find(|id| index.device(**id).is_online());
        let said = worker.map(|id| index.device(*id).into_owned());
        let state = &mut index.state;
        let project = state.real_projects().next().map(|(_, its)| its.clone());
        let profile = state.profiles.values().next().cloned();
        let connector = state.connectors.values().next().cloned();
        let device = worker.and_then(|id| Some((state.devices.get(id)?, index.workers.get(id)?)));
        let device = device.map(|(device, info)| (device.clone(), info.clone()));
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
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;

    #[test]
    fn a_crowd_joins_once_and_never_shares_a_name() {
        let mut index = Bench::new().index;
        let crowd = Crowd::of(100, 1);
        crowd.join(&mut index);
        crowd.join(&mut index);
        let names = index.state.projects.values().map(|its| &its.name);
        let names: std::collections::BTreeSet<_> = names.collect();
        assert_eq!(names.len(), 101);
    }
}
