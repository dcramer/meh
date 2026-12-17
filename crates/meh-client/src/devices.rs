use crate::{limits::capital, words};
use meh_link::{
    api::{AgentVersion, AppInfo, Index, NewVersion, OldAgent, WorkerInfo},
    release::{Version, name as version_name},
};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Update,
    TryAgain,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub words: String,
    pub act: Option<Act>,
    pub is_proving: bool,
    pub is_behind: bool,
    pub went_wrong: bool,
}

pub fn update(index: &Index, gateway: Option<DeviceId>, id: DeviceId, now: u64) -> Update {
    let Some(info) = index.workers.get(&id) else {
        return Update::default();
    };
    if info.is_proving && info.online {
        return Update {
            is_proving: true,
            ..Update::default()
        };
    }
    let is_automatic = !index.state.no_updates;
    let Some(new) = &info.update else {
        return after_the_gateway(index, gateway, id, info);
    };
    let went_wrong = info.online && new.problem.is_some();
    let act = match went_wrong {
        true => Act::TryAgain,
        false => Act::Update,
    };
    Update {
        words: match info.online {
            true => new_version(new, is_automatic, now),
            false => WHEN_ITS_BACK.to_owned(),
        },
        act: info.online.then_some(act),
        is_proving: false,
        is_behind: true,
        went_wrong,
    }
}

const WHEN_ITS_BACK: &str = "Updates when it's back";

fn after_the_gateway(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    info: &WorkerInfo,
) -> Update {
    let first = gateway.filter(|gateway| *gateway != id);
    let Some((name, first)) = first.and_then(|gateway| {
        let name = &index.state.devices.get(&gateway)?.name;
        Some((name, index.workers.get(&gateway)?))
    }) else {
        return Update::default();
    };
    let offered = first.update.as_ref().and_then(|new| read(&new.version));
    let (own, its) = (read(&info.release), read(&first.release));
    let is_behind = own.is_some() && own < its.max(offered);
    let has_to_wait = first.is_proving || own >= its;
    let words = match (is_behind, info.online) {
        (false, _) => String::new(),
        (true, false) => WHEN_ITS_BACK.to_owned(),
        (true, true) if has_to_wait => format!("Updates after {name}"),
        (true, true) => String::new(),
    };
    Update {
        words,
        is_behind,
        ..Update::default()
    }
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn new_version(new: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = capital(&version_name(&new.version));
    if let Some(problem) = &new.problem {
        let back = problem.strip_prefix("It went back, because it ");
        return match back {
            Some(why) if is_automatic => {
                format!("{version} {why}, so it went back. Tries again within a day.")
            }
            Some(why) => format!("{version} {why}, so it went back."),
            None => format!("{version} is out. {problem}"),
        };
    }
    match new.by_ms {
        Some(by) => format!(
            "{version} starts when nothing is running, or by {}.",
            words::when(by, now)
        ),
        None if is_automatic => format!("{version} is on its way."),
        None => format!("{version} is out."),
    }
}

fn newest(index: &Index) -> Option<Version> {
    let workers = || index.workers.values();
    let offered = workers().filter_map(|info| read(&info.update.as_ref()?.version));
    let running = workers().filter_map(|info| read(&info.release));
    offered.chain(running).max()
}

pub fn is_old_app(index: &Index, release: &str) -> bool {
    let own = read(release);
    own.is_some() && own < newest(index)
}

pub fn seen(info: &AppInfo, now: u64) -> String {
    match info.online {
        true => "Connected".to_owned(),
        false => format!("Seen {}", words::ago(info.seen_ms, now)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentLine {
    pub name: String,
    pub words: String,
    pub whose: &'static str,
    pub update: Option<String>,
}

pub fn agent_lines(name: &str, about: &AgentVersion) -> Vec<AgentLine> {
    let line = |version: &str, whose| AgentLine {
        name: format!("{name} {version}"),
        words: String::new(),
        whose,
        update: None,
    };
    let old = about.yours.as_ref().map(|old| AgentLine {
        words: too_old(old),
        update: Some(old.update.clone()),
        ..line(&old.version, "")
    });
    let in_use = match about.is_own {
        true if old.is_some() => None,
        true => Some(line(&about.version, "Yours")),
        false => Some(line(&about.version, "meh's copy")),
    };
    old.into_iter().chain(in_use).collect()
}

fn too_old(old: &OldAgent) -> String {
    let what = words::all(&old.too_old_for);
    match old.too_old_for.as_slice() {
        [only] if only == "meh" => "Yours, and too old for meh, so meh uses its own copy.".into(),
        [_] => format!("Yours, and too old for {what}. meh uses its own copy for that."),
        _ => format!("Yours, and too old for {what}. meh uses its own copy for those."),
    }
}

pub fn progress(index: &Index) -> Option<String> {
    let workers = || index.workers.values();
    let newest = newest(index)?;
    let is_on_it = |info: &&WorkerInfo| read(&info.release) == Some(newest);
    let newest = newest.name();
    let proving = workers().any(|info| info.online && info.is_proving);
    let updated = workers()
        .filter(is_on_it)
        .filter(|info| !info.is_proving)
        .count();
    let all = workers().filter(|info| read(&info.release).is_some());
    let all = all.count();
    match updated {
        _ if updated == all && !proving => None,
        0 if proving => Some(format!("Updating to {newest}")),
        0 => Some(format!("{} is out", capital(&newest))),
        _ => Some(format!("{updated} of {all} updated to {newest}")),
    }
}

pub fn can_update(index: &Index) -> Vec<DeviceId> {
    let workers = index.workers.iter();
    let ready = workers.filter(|(_, info)| info.online && info.update.is_some());
    ready.map(|(id, _)| *id).collect()
}

pub fn could_be_gateway(index: &Index, gateway: DeviceId) -> Option<Vec<(DeviceId, String)>> {
    let others = index.workers.iter().filter(|(id, _)| **id != gateway);
    let others: Vec<_> = others
        .filter_map(|(id, info)| Some((*id, info.online, index.state.devices.get(id)?)))
        .collect();
    if others.is_empty() {
        return None;
    }
    let online = others.into_iter().filter(|(_, online, _)| *online);
    let mut could: Vec<_> = online
        .map(|(id, _, device)| (id, device.name.clone()))
        .collect();
    could.sort_by_key(|(_, name)| name.to_lowercase());
    Some(could)
}

pub fn uses_github(index: &Index) -> bool {
    let mut projects = index.state.projects.values();
    projects.any(|project| {
        let remote = project.remote.as_deref();
        remote.is_some_and(|remote| remote.contains("github.com"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{pairing::DeviceKind, shared::Device};

    const NOW: u64 = 1_790_000_000_000;

    #[test]
    fn an_old_agent_of_yours_is_listed_beside_the_copy_that_stands_in() {
        let old = |models: &[&str]| {
            Some(OldAgent {
                version: "2.1.250".into(),
                too_old_for: models.iter().map(|it| (*it).to_owned()).collect(),
                update: "claude update".into(),
            })
        };
        let lines = |version: &str, is_own, yours| {
            let version = version.to_owned();
            let about = AgentVersion {
                version,
                is_own,
                yours,
            };
            agent_lines("Claude Code", &about)
        };
        let fine = lines("2.1.348", true, None);
        assert_eq!((fine.len(), fine[0].whose), (1, "Yours"));
        assert_eq!(fine[0].name, "Claude Code 2.1.348");

        let alone = lines("2.1.250", true, old(&["Opus 5.5"]));
        assert_eq!(alone.len(), 1, "it's only listed once");
        assert_eq!(
            alone[0].words,
            "Yours, and too old for Opus 5.5. meh uses its own copy for that."
        );
        assert_eq!(alone[0].update.as_deref(), Some("claude update"));

        let both = lines("2.1.348", false, old(&["Opus 5.5", "Haiku 5.5"]));
        assert!(both[0].words.ends_with("for those."), "{}", both[0].words);
        assert_eq!(both[0].name, "Claude Code 2.1.250");
        assert_eq!(both[1].name, "Claude Code 2.1.348");
        assert_eq!((both[1].whose, &both[1].update), ("meh's copy", &None));

        let ancient = lines("2.1.348", false, old(&["meh"]));
        assert!(ancient[0].words.contains("too old for meh"));
    }

    #[test]
    fn an_app_says_when_it_was_last_open() {
        let app = |online, ago| AppInfo {
            online,
            seen_ms: NOW - ago,
            release: "0.4.3".into(),
        };
        assert_eq!(seen(&app(true, 90_000_000), NOW), "Connected");
        assert_eq!(seen(&app(false, 5 * 60_000), NOW), "Seen 5 minutes ago");
        let mut bench = Bench::new();
        assert!(!is_old_app(&bench.index, "0.4.3"));
        let first = bench.index.workers.entry(bench.first).or_default();
        first.release = "0.4.4".into();
        assert!(is_old_app(&bench.index, "0.4.3"));
        assert!(!is_old_app(&bench.index, "0.4.4"));
        assert!(!is_old_app(&bench.index, ""), "it never said");
    }

    struct Bench {
        index: Index,
        first: DeviceId,
        second: DeviceId,
    }

    impl Bench {
        fn new() -> Self {
            let (first, second) = (DeviceId::made_at(1), DeviceId::made_at(2));
            let mut index = Index::default();
            for (id, name) in [(first, "linux-01"), (second, "linux-02")] {
                let key = meh_link::keys::DeviceKey::generate().public();
                let device = Device {
                    name: name.into(),
                    kind: DeviceKind::Computer,
                    key,
                    gateway: None,
                    tags: Default::default(),
                    group: None,
                    no_threads: false,
                };
                index.state.devices.insert(id, device);
                let info = WorkerInfo {
                    online: true,
                    release: "0.4.3".into(),
                    ..WorkerInfo::default()
                };
                index.workers.insert(id, info);
            }
            Self {
                index,
                first,
                second,
            }
        }

        fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn offer(&mut self, id: DeviceId, by_ms: Option<u64>, problem: Option<&str>) {
            self.at(id).update = Some(NewVersion {
                version: "0.4.4".into(),
                by_ms,
                problem: problem.map(str::to_owned),
            });
        }

        fn says(&self, id: DeviceId) -> Update {
            update(&self.index, Some(self.first), id, NOW)
        }
    }

    #[test]
    fn only_another_device_thats_online_could_be_the_gateway() {
        let mut bench = Bench::new();
        let could = |bench: &Bench| could_be_gateway(&bench.index, bench.first);
        assert_eq!(could(&bench), Some(vec![(bench.second, "linux-02".into())]));
        bench.at(bench.second).online = false;
        assert_eq!(could(&bench), Some(vec![]));
        bench.index.workers.remove(&bench.second);
        assert_eq!(could(&bench), None);
    }

    #[test]
    fn nothing_is_said_when_everything_is_up_to_date() {
        let bench = Bench::new();
        assert_eq!(bench.says(bench.first), Update::default());
        assert_eq!(bench.says(bench.second), Update::default());
        assert_eq!(progress(&bench.index), None);
    }

    #[test]
    fn the_gateway_goes_first_and_the_others_say_so() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.offer(first, Some(NOW), None);
        let says = bench.says(first);
        assert!(
            says.words
                .starts_with("0.4.4 starts when nothing is running")
        );
        assert_eq!(says.act, Some(Act::Update));
        assert_eq!(bench.says(second).words, "Updates after linux-01");
        assert_eq!(bench.says(second).act, None);
        assert_eq!(progress(&bench.index).as_deref(), Some("0.4.4 is out"));
        assert_eq!(can_update(&bench.index), [first]);

        *bench.at(first) = WorkerInfo {
            online: true,
            release: "0.4.4".into(),
            is_proving: true,
            ..WorkerInfo::default()
        };
        assert!(bench.says(first).is_proving);
        assert_eq!(bench.says(second).words, "Updates after linux-01");
        assert_eq!(progress(&bench.index).as_deref(), Some("Updating to 0.4.4"));

        bench.at(first).is_proving = false;
        assert_eq!(bench.says(second).words, "");
        assert!(bench.says(second).is_behind);
        assert_eq!(
            progress(&bench.index).as_deref(),
            Some("1 of 2 updated to 0.4.4")
        );
        bench.at(second).online = false;
        assert_eq!(bench.says(second).words, "Updates when it's back");
    }

    #[test]
    fn builds_go_by_their_number() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.at(first).release = "0.5.0-dev.114+e3a62bd".into();
        bench.at(second).release = "0.5.0-dev.99+698edcc".into();
        assert!(bench.says(second).is_behind);
        assert!(!bench.says(first).is_behind);
        assert!(is_old_app(&bench.index, "0.4.3"));
        assert!(!is_old_app(&bench.index, "0.5.0"));
        assert_eq!(
            progress(&bench.index).as_deref(),
            Some("1 of 2 updated to build 114")
        );
        bench.at(first).update = Some(NewVersion {
            version: "0.5.0-dev.120".into(),
            by_ms: None,
            problem: None,
        });
        assert_eq!(bench.says(first).words, "Build 120 is on its way.");
        assert_eq!(progress(&bench.index).as_deref(), Some("Build 120 is out"));
    }

    #[test]
    fn one_that_went_back_says_why() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.offer(
            first,
            None,
            Some("It went back, because it stopped 3 times"),
        );
        let says = bench.says(first);
        assert_eq!(
            says.words,
            "0.4.4 stopped 3 times, so it went back. Tries again within a day."
        );
        assert_eq!((says.act, says.went_wrong), (Some(Act::TryAgain), true));

        bench.offer(
            first,
            None,
            Some("Couldn't get it: couldn't reach meh.tools"),
        );
        assert_eq!(
            bench.says(first).words,
            "0.4.4 is out. Couldn't get it: couldn't reach meh.tools"
        );
    }
}
