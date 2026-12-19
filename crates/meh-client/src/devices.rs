use crate::{limits::capital, reach::Reach, words};
use meh_link::pairing::DeviceKind;
use meh_link::{
    api::{AppInfo, Handout, Index, NewVersion, Step, WorkerInfo},
    load::Load,
    release::{Version, name as version_name},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

mod trials;
pub use trials::Trials;

pub type Percent = u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Update,
    TryAgain,
    Send,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub words: String,
    pub act: Option<Act>,
    pub is_restarting: bool,
    pub is_proving: bool,
    pub sending: Option<Percent>,
    pub went_wrong: bool,
    pub starts_itself: bool,
}

pub fn update(index: &Index, id: DeviceId, now: u64) -> Update {
    let Some(info) = index.workers.get(&id) else {
        return Update::default();
    };
    if info.update.is_restarting {
        return Update {
            is_restarting: true,
            ..Update::default()
        };
    }
    if info.update.is_proving && info.online {
        return Update {
            is_proving: true,
            ..Update::default()
        };
    }
    if let Some(handout) = index.handouts.as_ref().and_then(|all| all.get(&id)) {
        return from_the_gateway(index, info, handout, now);
    }
    from_itself(index, info, now)
}

pub fn is_ready(info: &WorkerInfo, version: &str) -> String {
    let has = version_name(version);
    match read(&info.update.release) == read(version) {
        true => format!("A different {has} is ready to install."),
        false => format!("{} is ready to install.", capital(&has)),
    }
}

fn from_the_gateway(index: &Index, info: &WorkerInfo, handout: &Handout, now: u64) -> Update {
    let is_going = Update {
        starts_itself: info.online,
        ..Update::default()
    };
    let version = capital(&version_name(&handout.version));
    match handout.step {
        _ if !info.online && handout.step != Step::Ready => Update {
            words: WHEN_ITS_BACK.to_owned(),
            ..is_going
        },
        Step::Sending => Update {
            sending: Some(handout.percent),
            ..is_going
        },
        Step::Arriving => Update {
            words: format!(
                "{version} is on its way to your gateway, {}%",
                handout.percent
            ),
            ..is_going
        },
        Step::Ready => Update {
            words: is_ready(info, &handout.version),
            act: info.online.then_some(Act::Update),
            ..Update::default()
        },
        Step::Waiting | Step::Other => {
            let after = handout.after.and_then(|id| index.state.devices.get(&id));
            let again = handout
                .again_ms
                .map(|again| format!("Next try: {}", words::when(again, now)));
            let words = match (&handout.problem, again, after) {
                (Some(problem), again, _) => {
                    let why = capital(problem.trim_end_matches('.'));
                    let again = again.unwrap_or_default();
                    format!("{version} couldn't be sent. {why}. {again}")
                }
                (None, Some(again), _) => format!("{version} was cut off. {again}"),
                (None, None, Some(after)) => format!("Updates after {}", after.name),
                (None, None, None) => format!("{version} is next"),
            };
            Update {
                words: words.trim_end().to_owned(),
                act: handout.again_ms.map(|_| Act::TryAgain),
                went_wrong: handout.problem.is_some(),
                starts_itself: handout.problem.is_none(),
                ..Update::default()
            }
        }
    }
}

pub fn starts_now(index: &Index, id: DeviceId) -> bool {
    let is_handed = index
        .handouts
        .as_ref()
        .is_some_and(|all| all.contains_key(&id));
    let info = index.workers.get(&id);
    !is_handed && info.is_some_and(|info| info.update.next.is_some())
}

const RESTARTS_WITHIN: Duration = Duration::from_secs(30);

pub fn is_restarting(index: &Index, id: DeviceId, gone_for: Duration) -> bool {
    let info = index.workers.get(&id);
    info.is_some_and(|info| info.update.is_restarting) && gone_for < RESTARTS_WITHIN
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sending {
    Now(Percent),
    Asked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    version: String,
    failed_at: Option<u64>,
    handout: Option<Handout>,
}

impl Asked {
    pub fn to_start(index: &Index, id: DeviceId) -> Option<Self> {
        let info = index.workers.get(&id).filter(|info| info.online)?;
        let handout = index.handouts.as_ref().and_then(|all| all.get(&id));
        if let Some(handout) = handout {
            return Some(Self {
                version: handout.version.clone(),
                failed_at: None,
                handout: Some(handout.clone()),
            });
        }
        let new = info.update.next.as_ref()?;
        Some(Self {
            version: new.version.clone(),
            failed_at: new.failed_at(),
            handout: None,
        })
    }

    pub fn goes_on(&mut self, index: &Index, id: DeviceId) -> bool {
        let is_proving = index
            .workers
            .get(&id)
            .is_some_and(|info| info.update.is_proving);
        let now = Self::to_start(index, id).filter(|_| !is_proving);
        let Some(now) = now.filter(|now| now.version == self.version) else {
            return false;
        };
        if self.handout != now.handout {
            return false;
        }
        let has_failed = now.failed_at.is_some() && now.failed_at != self.failed_at;
        self.failed_at = now.failed_at;
        !has_failed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Ready,
    Waiting,
    Sending(Percent),
    Restarting,
    Proving,
    Updated,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sign {
    pub shows: Shows,
    pub words: String,
    pub act: Option<Act>,
}

impl Sign {
    pub fn updated() -> Self {
        Self {
            shows: Shows::Updated,
            words: "Updated".to_owned(),
            act: None,
        }
    }
}

pub fn sign(update: &Update, sending: Option<Sending>, name: &str) -> Option<Sign> {
    let still = |shows, words: &str| {
        Some(Sign {
            shows,
            words: words.to_owned(),
            act: None,
        })
    };
    let updating = |percent| still(Shows::Sending(percent), &format!("Updating, {percent}%"));
    match sending {
        Some(Sending::Now(percent)) => return updating(percent),
        _ if update.is_proving => {
            return still(Shows::Proving, "Updating. Making sure it works.");
        }
        _ if update.is_restarting => {
            return still(Shows::Restarting, "Updating. It'll restart itself.");
        }
        Some(Sending::Asked) => return still(Shows::Restarting, "Updating. It'll restart itself."),
        None => {}
    }
    if let Some(percent) = update.sending {
        return updating(percent);
    }
    let Some(act) = update.act else {
        return update
            .starts_itself
            .then(|| still(Shows::Waiting, &update.words))?;
    };
    let words = match act {
        Act::TryAgain if update.went_wrong => format!("Try again on {name}"),
        Act::TryAgain => format!("{} Click to try now.", update.words),
        _ if update.starts_itself => format!("{} Click to update now.", update.words),
        _ if update.went_wrong => format!("Update {name}"),
        _ => format!("Update {name}. {}", update.words),
    };
    Some(Sign {
        shows: match update.starts_itself {
            true => Shows::Waiting,
            false => Shows::Ready,
        },
        words,
        act: Some(act),
    })
}

fn from_itself(index: &Index, info: &WorkerInfo, now: u64) -> Update {
    let is_automatic = !index.state.no_updates;
    let Some(new) = &info.update.next else {
        return Update::default();
    };
    let went_wrong = info.online && new.went_wrong();
    let act = match went_wrong {
        true if new.is_given_up() => None,
        true => Some(Act::TryAgain),
        false => Some(Act::Update),
    };
    Update {
        words: match info.online {
            true => new_version(new, is_automatic, now),
            false => WHEN_ITS_BACK.to_owned(),
        },
        act: act.filter(|_| info.online),
        went_wrong,
        starts_itself: info.online && !went_wrong && (is_automatic || new.was_sent),
        ..Update::default()
    }
}

const WHEN_ITS_BACK: &str = "Updates when it's back";

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn new_version(new: &NewVersion, is_automatic: bool, now: u64) -> String {
    if let Some(failure) = new.failure(is_automatic) {
        return capital(&failure);
    }
    let version = capital(&version_name(&new.version));
    match new.by_ms {
        Some(by) => format!(
            "{version} installs once nothing's running, or by {} regardless.",
            words::when(by, now)
        ),
        None if is_automatic || new.was_sent => format!("{version} is downloading."),
        None => format!("{version} is out."),
    }
}

pub fn versions(info: &WorkerInfo) -> String {
    let own = (!info.update.release.is_empty())
        .then(|| format!("meh {}", version_name(&info.update.release)));
    let agents = info.agents.versions.iter();
    let agents = agents.map(|(name, about)| format!("{name} {}", about.version));
    own.into_iter().chain(agents).collect::<Vec<_>>().join(", ")
}

pub fn seen(info: &AppInfo, now: u64) -> String {
    match info.online {
        true => "Connected".to_owned(),
        false => format!("Seen {}", words::ago(info.seen_ms, now)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Home {
    Device(DeviceId),
    Pc {
        name: String,
        systems: Vec<DeviceId>,
    },
}

pub fn by_pc(index: &Index, devices: &[DeviceId]) -> Vec<Home> {
    let pc_of = |id: &DeviceId| Some(index.workers.get(id)?.wsl.as_ref()?.pc.clone());
    let on = |pc: &String| {
        let on_it = devices.iter().filter(|id| pc_of(id).as_ref() == Some(pc));
        on_it.copied().collect::<Vec<_>>()
    };
    let mut homes = vec![];
    for id in devices {
        let shared = pc_of(id).map(|pc| (on(&pc), pc));
        homes.push(match shared {
            Some((systems, _)) if systems.len() > 1 && systems[0] != *id => continue,
            Some((systems, name)) if systems.len() > 1 => Home::Pc { name, systems },
            _ => Home::Device(*id),
        });
    }
    homes
}

pub fn load_of_pc(index: &Index, systems: &[DeviceId]) -> Option<Load> {
    let loads = || systems.iter().filter_map(|id| index.loads.get(id));
    let disks = loads().map(|load| load.disk);
    let disk = disks.min_by_key(|disk| disk.left_bytes)?;
    let load = loads().next()?.clone();
    Some(Load { disk, ..load })
}

pub fn without_its_pc(name: &str, pc: &str) -> String {
    let short = name.strip_suffix(&format!(" on {pc}"));
    short.unwrap_or(name).to_owned()
}

pub fn was_here_before(index: &Index, new: DeviceId) -> Option<DeviceId> {
    let machine = index.workers.get(&new)?.machine.as_ref()?;
    let is_it = |id: &&DeviceId| {
        let info = index.workers.get(*id);
        **id != new
            && info.is_some_and(|info| {
                !info.online && !info.update.is_restarting && info.machine.as_ref() == Some(machine)
            })
    };
    index.state.devices.keys().find(is_it).copied()
}

pub fn system_on(index: &Index, device: DeviceId, pc: &str) -> Option<String> {
    let wsl = index.workers.get(&device)?.wsl.as_ref()?;
    let is_it = wsl.pc.eq_ignore_ascii_case(pc);
    is_it.then(|| wsl.system.clone())
}

pub fn is_online(index: &Index, device: DeviceId) -> bool {
    let info = index.workers.get(&device);
    info.is_some_and(|info| info.online)
}

pub fn host_of(index: &Index, device: DeviceId) -> Option<String> {
    let info = index.workers.get(&device);
    if let Some(wsl) = info.and_then(|info| info.wsl.as_ref()) {
        return Some(wsl.pc.clone());
    }
    Some(index.state.devices.get(&device)?.name.clone())
}

pub fn cut_off_by(index: &Index, new_gateway: DeviceId) -> Vec<DeviceId> {
    if Reach::of(index, new_gateway) != Reach::OnlyItsPc {
        return vec![];
    }
    let pc_of = |id: &DeviceId| Some(&index.workers.get(id)?.wsl.as_ref()?.pc);
    let its = pc_of(&new_gateway);
    let others = index.workers.keys().filter(|id| pc_of(id) != its);
    others.copied().collect()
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

pub fn own_settings(index: &Index, gateway: DeviceId) -> Option<String> {
    let state = &index.state;
    let others = state
        .devices
        .iter()
        .filter(|(id, device)| device.kind == DeviceKind::Computer && **id != gateway);
    let counted = [
        (state.real_projects().count(), "project"),
        (state.profiles.len(), "profile"),
        (state.connectors.len(), "connector"),
        (others.count(), "other device"),
    ];
    let has = counted.into_iter().filter(|(count, _)| *count > 0);
    let has: Vec<_> = has
        .map(|(count, what)| words::count(count as u64, what))
        .collect();
    (!has.is_empty()).then(|| words::all(&has))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::api::AgentVersion;
    use meh_link::api::{AgentsThere, UpdateThere};
    use meh_link::build::Running;
    use meh_link::load::Room;
    use meh_link::shared::{Device, Project};
    use meh_proto::id::ProjectId;

    const NOW: u64 = 1_790_000_000_000;

    #[test]
    fn a_device_that_went_to_update_is_only_missed_when_it_stays_away() {
        let mut bench = Bench::new();
        let first = bench.first;
        let is_restarting = |bench: &Bench, seconds| {
            super::is_restarting(&bench.index, first, Duration::from_secs(seconds))
        };
        assert!(!is_restarting(&bench, 1), "it didn't say so");
        bench.at(first).update.is_restarting = true;
        assert!(is_restarting(&bench, 1));
        assert!(!is_restarting(&bench, 30));
    }

    #[test]
    fn an_app_says_when_it_was_last_open() {
        let app = |online, ago| AppInfo {
            online,
            seen_ms: NOW - ago,
            release: "0.4.3".into(),
            ..AppInfo::default()
        };
        assert_eq!(seen(&app(true, 90_000_000), NOW), "Connected");
        assert_eq!(seen(&app(false, 5 * 60_000), NOW), "Seen 5 minutes ago");
    }

    #[test]
    fn a_devices_versions_fit_on_one_line() {
        assert_eq!(versions(&WorkerInfo::default()), "");
        let codex = AgentVersion {
            version: "0.178.0".into(),
            ..AgentVersion::default()
        };
        let mut info = WorkerInfo {
            agents: AgentsThere {
                versions: [("Codex".to_owned(), codex)].into(),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        assert_eq!(versions(&info), "Codex 0.178.0");
        info.update.release = "0.5.0-dev.404+31f001a".into();
        assert_eq!(versions(&info), "meh build 404, Codex 0.178.0");
        info.update.release = "0.5.0".into();
        assert_eq!(versions(&info), "meh 0.5.0, Codex 0.178.0");
    }

    #[test]
    fn a_device_says_what_the_gateway_says_about_it() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.takes(second, "0.5.0-dev.141", true);
        let mut shown = |handout: Handout| {
            let version = "0.5.0-dev.142".to_owned();
            let handout = Handout { version, ..handout };
            bench.index.handouts = Some([(second, handout)].into());
            let says = bench.says(second);
            let sign = sign(&says, None, "gpu-01").unwrap();
            (says.went_wrong, sign.shows, sign.act, sign.words)
        };
        let of = |step| Handout {
            step,
            percent: 40,
            ..Handout::default()
        };
        let still = |shows, words: &str| (false, shows, None, words.to_owned());
        assert_eq!(
            shown(of(Step::Arriving)),
            still(
                Shows::Waiting,
                "Build 142 is on its way to your gateway, 40%"
            )
        );
        assert_eq!(
            shown(of(Step::Sending)),
            still(Shows::Sending(40), "Updating, 40%")
        );
        let after = Handout {
            after: Some(first),
            ..of(Step::Waiting)
        };
        assert_eq!(
            shown(after),
            still(Shows::Waiting, "Updates after linux-01")
        );
        assert_eq!(
            shown(of(Step::Waiting)),
            still(Shows::Waiting, "Build 142 is next")
        );
        let (_, shows, act, words) = shown(of(Step::Ready));
        assert_eq!((shows, act), (Shows::Ready, Some(Act::Update)));
        assert_eq!(words, "Update gpu-01. Build 142 is ready to install.");
        let cut_off = Handout {
            again_ms: Some(NOW),
            ..of(Step::Waiting)
        };
        let (went_wrong, shows, act, words) = shown(cut_off.clone());
        assert_eq!(
            (went_wrong, shows, act),
            (false, Shows::Waiting, Some(Act::TryAgain))
        );
        assert!(words.starts_with("Build 142 was cut off. Next try: "));
        let failed = Handout {
            problem: Some("the disk is full".into()),
            ..cut_off
        };
        let (went_wrong, shows, act, words) = shown(failed);
        assert_eq!(
            (went_wrong, shows, act),
            (true, Shows::Ready, Some(Act::TryAgain))
        );
        assert_eq!(words, "Try again on gpu-01");
        let says = bench.says(second).words;
        let why = "Build 142 couldn't be sent. The disk is full. Next try: ";
        assert!(says.starts_with(why), "{says}");
        assert!(!starts_now(&bench.index, second));

        bench.at(second).online = false;
        assert_eq!(bench.says(second).words, "Updates when it's back");
    }

    #[test]
    fn a_sign_says_what_a_click_does_or_what_its_waiting_for() {
        let mut bench = Bench::new();
        let first = bench.first;
        let shown = |bench: &Bench, id| {
            let sign = sign(&bench.says(id), None, "linux-01")?;
            Some((sign.shows, sign.act, sign.words))
        };
        assert_eq!(shown(&bench, first), None, "nothing is new");

        bench.offer(first, None, None);
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Waiting, Some(Act::Update)));
        assert_eq!(words, "0.4.4 is downloading. Click to update now.");
        bench.at(first).online = false;
        assert_eq!(shown(&bench, first), None, "its row says it's offline");
        bench.at(first).online = true;

        bench.index.state.no_updates = true;
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Ready, Some(Act::Update)));
        assert_eq!(words, "Update linux-01. 0.4.4 is out.");

        bench.offer_failed(first, 1);
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Ready, Some(Act::TryAgain)));
        assert_eq!(words, "Try again on linux-01");

        bench.at(first).update.is_restarting = true;
        let updating = Some((Shows::Restarting, None));
        let sign = |bench: &Bench| shown(bench, first).map(|(shows, act, _)| (shows, act));
        assert_eq!(sign(&bench), updating, "whoever asked for it");
        bench.at(first).online = false;
        assert_eq!(sign(&bench), updating);
        (bench.at(first).online, bench.at(first).update.is_restarting) = (true, false);

        bench.at(first).update.is_proving = true;
        let (shows, act, _) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Proving, None));
    }

    #[test]
    fn a_device_asked_to_start_its_new_version_shows_it_until_something_comes_of_it() {
        let mut bench = Bench::new();
        let first = bench.first;
        assert_eq!(Asked::to_start(&bench.index, first), None, "nothing is new");
        bench.offer_failed(first, 1);
        let asked = Asked::to_start(&bench.index, first).unwrap();
        let sign = sign(&bench.says(first), Some(Sending::Asked), "linux-01").unwrap();
        assert_eq!((sign.shows, sign.act), (Shows::Restarting, None));

        let after = |bench: &mut Bench, steps: &[(Option<u64>, Option<u64>)]| {
            let mut asked = asked.clone();
            let step = |(by, failed): &(Option<u64>, Option<u64>)| {
                match failed {
                    Some(at) => bench.offer_failed(first, *at),
                    None => bench.offer(first, *by, None),
                }
                asked.goes_on(&bench.index, first)
            };
            steps.iter().map(step).collect::<Vec<_>>()
        };
        let getting_it = [(None, Some(1)), (None, None), (Some(NOW), None)];
        assert_eq!(after(&mut bench, &getting_it), [true, true, true]);
        let again = [(None, None), (None, Some(2))];
        assert_eq!(after(&mut bench, &again), [true, false], "it failed again");
        assert_eq!(after(&mut bench, &[(None, Some(2))]), [false]);

        bench.offer(first, None, None);
        bench.at(first).update.is_proving = true;
        assert!(!asked.clone().goes_on(&bench.index, first), "it started");
        bench.at(first).update.is_proving = false;
        bench.at(first).online = false;
        assert!(!asked.clone().goes_on(&bench.index, first), "it restarts");
        bench.at(first).online = true;
        bench.at(first).update.next = None;
        assert!(!asked.clone().goes_on(&bench.index, first), "it has it");
        bench.index.workers.remove(&first);
        assert!(!asked.clone().goes_on(&bench.index, first));

        let second = bench.second;
        let mut handed = |step| {
            let version = "0.4.4".to_owned();
            let handout = Handout {
                version,
                step,
                ..Handout::default()
            };
            bench.index.handouts = Some([(second, handout)].into());
            bench.index.clone()
        };
        let ready = handed(Step::Ready);
        let mut asked = Asked::to_start(&ready, second).unwrap();
        assert!(asked.goes_on(&ready, second), "the gateway hasn't answered");
        assert!(!asked.goes_on(&handed(Step::Waiting), second));
    }

    #[test]
    fn systems_on_one_pc_are_listed_together() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        let ids = [first, second];
        assert_eq!(by_pc(&bench.index, &ids), ids.map(Home::Device));
        let on = |pc: &str, is_shut_in| {
            Some(meh_link::api::InWsl {
                pc: pc.into(),
                system: "Ubuntu".into(),
                is_shut_in,
            })
        };
        let first_host = host_of(&bench.index, first);
        assert_ne!(first_host.as_deref(), Some("desk"));
        assert_eq!(system_on(&bench.index, first, "desk"), None);
        bench.at(first).wsl = on("desk", true);
        assert_eq!(host_of(&bench.index, first).as_deref(), Some("desk"));
        let as_windows_says_it = system_on(&bench.index, first, "DESK");
        assert_eq!(as_windows_says_it.as_deref(), Some("Ubuntu"));
        assert_eq!(system_on(&bench.index, first, "office"), None);
        assert_eq!(by_pc(&bench.index, &ids), ids.map(Home::Device));
        assert_eq!(cut_off_by(&bench.index, first), [second]);
        assert!(cut_off_by(&bench.index, second).is_empty());
        bench.at(second).wsl = on("desk", true);
        let pc = Home::Pc {
            name: "desk".into(),
            systems: ids.to_vec(),
        };
        assert_eq!(by_pc(&bench.index, &ids), [pc]);
        assert!(cut_off_by(&bench.index, first).is_empty());
        assert_eq!(load_of_pc(&bench.index, &ids), None);
        let load = |cpu_percent, left_bytes| Load {
            cpu_percent,
            disk: Room {
                left_bytes,
                all_bytes: 9,
            },
            ..Load::default()
        };
        bench.index.loads.insert(first, load(40, 7));
        bench.index.loads.insert(second, load(41, 3));
        let shared = load_of_pc(&bench.index, &ids);
        assert_eq!(shared, Some(load(40, 3)), "one PC, and its fullest disk");
        assert_eq!(without_its_pc("Ubuntu on desk", "desk"), "Ubuntu");
        assert_eq!(without_its_pc("work", "desk"), "work");
    }

    #[test]
    fn a_computer_thats_set_up_again_is_recognised_only_while_the_old_one_is_gone() {
        let mut bench = Bench::new();
        let (old, new) = (bench.first, bench.second);
        assert_eq!(was_here_before(&bench.index, new), None);
        let machine = Some("one".to_owned());
        bench.at(old).machine = machine.clone();
        bench.at(new).machine = machine;
        assert_eq!(was_here_before(&bench.index, new), None, "both are online");
        bench.at(old).online = false;
        assert_eq!(was_here_before(&bench.index, new), Some(old));
        bench.index.state.devices.remove(&old);
        assert_eq!(was_here_before(&bench.index, new), None, "it was removed");
    }

    pub struct Bench {
        pub index: Index,
        pub first: DeviceId,
        pub second: DeviceId,
    }

    impl Bench {
        pub fn new() -> Self {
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
                    most_turns: None,
                    concerns: Default::default(),
                    suspended: None,
                };
                index.state.devices.insert(id, device);
                let info = WorkerInfo {
                    online: true,
                    update: UpdateThere {
                        release: "0.4.3".into(),
                        ..UpdateThere::default()
                    },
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

        pub fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn offer(&mut self, id: DeviceId, by_ms: Option<u64>, problem: Option<&str>) {
            self.at(id).update.next = Some(NewVersion {
                version: "0.4.4".into(),
                by_ms,
                problem: problem.map(str::to_owned),
                ..NewVersion::default()
            });
        }

        fn offer_failed(&mut self, id: DeviceId, at: u64) {
            self.at(id).update.next = Some(NewVersion {
                version: "0.4.4".into(),
                rolled_back: Some("stopped 3 times".into()),
                failed_ms: Some(at),
                ..NewVersion::default()
            });
        }

        fn says(&self, id: DeviceId) -> Update {
            update(&self.index, id, NOW)
        }

        pub fn takes(&mut self, id: DeviceId, release: &str, takes_any: bool) {
            let info = self.at(id);
            info.update.release = release.into();
            info.update.build = Some(Running {
                file: "mehd-linux-x64".into(),
                sum: format!("sum of {release}"),
                takes_any,
                unpacks: true,
            });
        }
    }

    #[test]
    fn a_gateway_has_its_own_settings_once_theres_something_in_it() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        assert_eq!(
            own_settings(&bench.index, first).as_deref(),
            Some("1 other device")
        );
        bench.index.state.devices.remove(&second);
        assert_eq!(own_settings(&bench.index, first), None);
        for at in [1, 2] {
            let id = ProjectId::made_at(at);
            bench.index.state.projects.insert(id, Project::default());
        }
        assert_eq!(
            own_settings(&bench.index, first).as_deref(),
            Some("2 projects")
        );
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
    }

    #[test]
    fn builds_go_by_their_number() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.at(first).update.release = "0.5.0-dev.114+e3a62bd".into();
        bench.at(first).update.next = Some(NewVersion {
            version: "0.5.0-dev.120".into(),
            ..NewVersion::default()
        });
        assert_eq!(bench.says(first).words, "Build 120 is downloading.");
    }

    #[test]
    fn one_that_went_back_says_why() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.offer_failed(first, 1);
        let says = bench.says(first);
        let failure = bench.at(first).update.next.as_ref().unwrap().failure(true);
        assert_eq!(Some(says.words), failure);
        assert_eq!((says.act, says.went_wrong), (Some(Act::TryAgain), true));

        bench.offer(first, None, Some("Update failed: couldn't reach meh.tools"));
        assert_eq!(
            bench.says(first).words,
            "0.4.4 is out. Update failed: couldn't reach meh.tools"
        );
    }

    #[test]
    fn what_an_older_mehd_says_about_a_rollback_is_shown_as_it_is() {
        let mut bench = Bench::new();
        let first = bench.first;
        let sentence = "It went back, because it stopped 3 times";
        let sent = serde_json::json!({"version": "0.4.4", "problem": sentence});
        bench.at(first).update.next = serde_json::from_value(sent).unwrap();
        let says = bench.says(first);
        assert_eq!(says.words, format!("0.4.4 is out. {sentence}"));
        assert_eq!((says.act, says.went_wrong), (Some(Act::TryAgain), true));
    }
}
