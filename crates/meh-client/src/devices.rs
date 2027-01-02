use crate::{
    compose,
    formatting::{self, capital},
};
use meh_link::pairing::DeviceKind;
use meh_link::{
    api::{
        Index, WorkerInfo,
        devices::{DeviceIs, DeviceState},
        updates::{Again, Blocked, Failing, UpdateState, Updating},
    },
    release::name as version_name,
    system_load::SystemLoad,
};
use meh_proto::id::DeviceId;
use std::time::Duration;

pub mod hardware;
mod update_proving;
pub use meh_link::api::updates::{Act, Percent};
pub use update_proving::UpdateProving;

const WHEN_ITS_BACK: &str = "Updates when it's back online";

pub fn what_it_waits_for(index: &Index, update: &UpdateState, now: u64) -> String {
    if update.when_its_back {
        return WHEN_ITS_BACK.to_owned();
    }
    let named = |version: &str| capital(&version_name(version));
    let next_try = |at| format!("Next try: {}", formatting::when(at, now));
    match &update.is {
        Updating::Ready {
            version,
            is_same_number: true,
        } => {
            let has = version_name(version);
            format!("A different {has} is ready to install.")
        }
        Updating::Ready { version, .. } => format!("{} is ready to install.", named(version)),
        Updating::Installs { version } => format!("{} is installing.", named(version)),
        Updating::Arriving { version, percent } => {
            let version = named(version);
            format!("{version} is being sent to your gateway, {percent}%")
        }
        Updating::Waits {
            version,
            after,
            again_ms,
        } => {
            let version = named(version);
            let after = after.and_then(|id| index.state.devices.get(&id));
            match (again_ms, after) {
                (Some(again), _) => format!("{version} was interrupted. {}", next_try(*again)),
                (None, Some(after)) => format!("Updates after {}", after.name),
                (None, None) => "Updates soon".to_owned(),
            }
        }
        failed @ Updating::Failed { again, .. } => {
            let failure = capital(&failed.failure().unwrap_or_default());
            match again {
                Some(Again::At { at_ms }) => format!("{failure} {}", next_try(*at_ms)),
                _ => failure,
            }
        }
        Updating::Blocked { by } => by.why(index.state.followed_channel()).to_owned(),
        Updating::Sending { .. }
        | Updating::Restarting { .. }
        | Updating::Proving
        | Updating::Unknown => String::new(),
    }
}

pub fn cant_update(update: &UpdateState) -> bool {
    update.is.blocked().is_some_and(Blocked::needs_you)
}

const RESTARTS_WITHIN: Duration = Duration::from_secs(30);

pub fn restart_ends_in(index: &Index, id: DeviceId, gone_for: Duration) -> Option<Duration> {
    let is_restarting = |update: UpdateState| matches!(update.is, Updating::Restarting { .. });
    let left = RESTARTS_WITHIN.checked_sub(gone_for)?;
    let is_late = left.is_zero() || !index.update_of(id).is_some_and(is_restarting);
    (!is_late).then_some(left)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked(Updating);

fn does_it_itself(is: &Updating) -> bool {
    matches!(is, Updating::Installs { .. })
}

fn failed_by_itself(is: &Updating) -> bool {
    matches!(is, Updating::Failed { how, .. } if *how != Failing::NotSent)
}

impl Asked {
    pub fn to_start(index: &Index, id: DeviceId) -> Option<Self> {
        let is = index
            .update_of(id)
            .filter(|_| index.device(id).is_online())?
            .is;
        is.version().is_some().then_some(Self(is))
    }

    pub fn goes_on(&mut self, index: &Index, id: DeviceId) -> bool {
        let Some(Self(now)) = Self::to_start(index, id) else {
            return false;
        };
        let was_its_own = does_it_itself(&self.0) || failed_by_itself(&self.0);
        let gets_it = was_its_own && does_it_itself(&now) && now.version() == self.0.version();
        let goes_on = gets_it || now == self.0;
        self.0 = now;
        goes_on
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

pub fn sign(update: &UpdateState, waits: &str, is_asked: bool, name: &str) -> Option<Sign> {
    let still = |shows, words: &str| {
        Some(Sign {
            shows,
            words: words.to_owned(),
            act: None,
        })
    };
    match &update.is {
        Updating::Proving => return still(Shows::Proving, "Updating. Verifying the new version."),
        Updating::Restarting { .. } => {}
        _ if is_asked => {}
        Updating::Sending { percent, .. } if !update.when_its_back => {
            return still(Shows::Sending(*percent), &format!("Updating, {percent}%"));
        }
        Updating::Arriving { percent, .. } if !update.when_its_back => {
            return still(Shows::Sending(*percent), waits);
        }
        _ => {
            let goes_by_itself = update.goes_by_itself();
            let Some(act) = update.can else {
                return goes_by_itself.then(|| still(Shows::Waiting, waits))?;
            };
            let words = match act {
                Act::TryAgain if update.has_failed() => format!("Try again on {name}"),
                Act::TryAgain => format!("{waits} Click to try now."),
                Act::Update => format!("Update {name}. {waits}"),
            };
            return Some(Sign {
                shows: match goes_by_itself {
                    true => Shows::Waiting,
                    false => Shows::Ready,
                },
                words,
                act: Some(act),
            });
        }
    }
    still(Shows::Restarting, "Updating")
}

pub fn versions(info: &WorkerInfo) -> String {
    let own = (!info.update.release.is_empty())
        .then(|| format!("meh {}", version_name(&info.update.release)));
    let agents = info.agents.versions.iter();
    let agents = agents.map(|(name, about)| format!("{name} {}", about.version));
    own.into_iter().chain(agents).collect::<Vec<_>>().join(", ")
}

pub fn seen(app: &DeviceState, now: u64) -> String {
    match (app.is, app.seen_ms) {
        (DeviceIs::Online, _) => "Connected".to_owned(),
        (DeviceIs::Offline, Some(seen)) => format!("Seen {}", formatting::ago(seen, now)),
        (is, _) => in_a_word(is).to_owned(),
    }
}

pub fn is_worker(index: &Index, id: DeviceId) -> bool {
    index.workers.contains_key(&id)
        || index
            .state
            .devices
            .get(&id)
            .is_some_and(|device| device.kind == DeviceKind::Computer || device.gateway.is_some())
}

pub fn is_client(index: &Index, id: DeviceId) -> bool {
    index.state.devices.contains_key(&id) && !is_worker(index, id)
}

pub fn may(
    index: &Index,
    device: DeviceId,
    fallback_kind: DeviceKind,
    scope: meh_link::api::Scope,
) -> bool {
    index.state.devices.get(&device).map_or_else(
        || fallback_kind.default_may(scope),
        |its| its.suspended.is_none() && its.may(scope),
    )
}

pub fn is_trusted_admin(index: &Index, device: DeviceId) -> bool {
    index.state.devices.get(&device).is_some_and(|its| {
        its.suspended.is_none() && its.concerns.is_empty() && its.may(meh_link::api::Scope::Admin)
    })
}

pub fn can_change_scopes(index: &Index, own: DeviceId, target: DeviceId) -> bool {
    own != target && is_trusted_admin(index, own) && is_client(index, target)
}

pub fn can_manage_device(
    index: &Index,
    own: DeviceId,
    gateway: Option<DeviceId>,
    target: DeviceId,
) -> bool {
    own != target
        && is_trusted_admin(index, own)
        && index.state.devices.get(&target).is_some_and(|device| {
            gateway.map_or_else(|| device.gateway.is_none(), |gw| gw != target)
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub says: String,
    pub commands: Vec<(String, String)>,
}

impl Removal {
    pub fn of(
        index: &Index,
        own: DeviceId,
        id: DeviceId,
        hosted_here: bool,
        gateway_name: &str,
    ) -> Self {
        let meh = |command: &str| ("meh".to_owned(), command.to_owned());
        if is_worker(index, id) {
            let mut commands = compose::sign_outs_on(index, id);
            commands.push(meh("meh setup uninstall"));
            return Self {
                says: "It will disconnect immediately and lose the keys your gateway shared with it. You can add it again later. meh stays installed on it, with its threads and its own sign-ins. To sign out and uninstall meh, run these commands on it in order:".to_owned(),
                commands,
            };
        }
        if id != own {
            return Self {
                says: "It will disconnect immediately. You can add it again later.".to_owned(),
                commands: vec![],
            };
        }
        let forgets = "This app will lose access to your threads until you set it up again. The threads keep running.";
        let has_another = index.may_answer.iter().any(|app| *app != id);
        if has_another || hosted_here {
            return Self {
                says: forgets.to_owned(),
                commands: vec![],
            };
        }
        Self {
            says: format!(
                "{forgets} You have no other app to add it back with, so you'll need a link from {gateway_name}. Run this there:"
            ),
            commands: vec![meh("meh setup code")],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientSwitch {
    pub scope: meh_link::api::Scope,
    pub title: &'static str,
    pub detail: &'static str,
    pub on: bool,
}

pub fn client_switches(index: &Index, id: DeviceId) -> Vec<ClientSwitch> {
    index
        .device(id)
        .switches
        .iter()
        .filter_map(|(&scope, &on)| {
            let (title, detail) = scope_words(scope)?;
            Some(ClientSwitch {
                scope,
                title,
                detail,
                on,
            })
        })
        .collect()
}

pub fn client_kind_label(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::App => "Desktop app",
        DeviceKind::Phone => "Phone",
        DeviceKind::Script => "Script",
        DeviceKind::Computer => "Computer",
        DeviceKind::Unknown => "Client",
    }
}

pub fn system_name(system: &str) -> &str {
    match system {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "ios" => "iOS",
        "android" => "Android",
        other => other,
    }
}

pub fn scope_words(scope: meh_link::api::Scope) -> Option<(&'static str, &'static str)> {
    use meh_link::api::Scope;
    match scope {
        Scope::Operate => Some((
            "Start and reply to threads",
            "Run agents, reply to threads, and approve requests",
        )),
        Scope::Manage => Some((
            "Manage accounts and skills",
            "Sign in to accounts, edit profiles, and enable skills",
        )),
        Scope::Admin => Some((
            "Manage devices and settings",
            "Manage extensions, connectors, API keys, and device permissions",
        )),
        Scope::Read
        | Scope::Work
        | Scope::App
        | Scope::Install
        | Scope::Member
        | Scope::Ticket
        | Scope::Anyone => None,
    }
}

pub fn in_a_word(is: DeviceIs) -> &'static str {
    match is {
        DeviceIs::Online => "Online",
        DeviceIs::Restarting => "Updating",
        DeviceIs::Offline => "Offline",
        DeviceIs::Suspended => "Blocked",
        DeviceIs::Unknown => "",
    }
}

pub fn since_when(device: &DeviceState, now: u64) -> String {
    match (device.is, device.seen_ms) {
        (DeviceIs::Offline, Some(since)) => {
            format!("Offline since {}", formatting::when(since, now))
        }
        (is, _) => in_a_word(is).to_owned(),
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

pub fn load_of_pc(index: &Index, systems: &[DeviceId]) -> Option<SystemLoad> {
    let loads = || systems.iter().filter_map(|id| index.loads.get(id));
    let disks = loads().map(|load| load.disk);
    let disk = disks.min_by_key(|disk| disk.left_bytes)?;
    let load = loads().next()?.clone();
    Some(SystemLoad { disk, ..load })
}

pub fn without_its_pc(name: &str, pc: &str) -> String {
    let short = name.strip_suffix(&format!(" on {pc}"));
    short.unwrap_or(name).to_owned()
}

pub fn system_on(index: &Index, device: DeviceId, pc: &str) -> Option<String> {
    let wsl = index.workers.get(&device)?.wsl.as_ref()?;
    let is_it = wsl.pc.eq_ignore_ascii_case(pc);
    is_it.then(|| wsl.system.clone())
}

pub fn host_of(index: &Index, device: DeviceId) -> Option<String> {
    let info = index.workers.get(&device);
    if let Some(wsl) = info.and_then(|info| info.wsl.as_ref()) {
        return Some(wsl.pc.clone());
    }
    Some(index.state.devices.get(&device)?.name.clone())
}

pub fn could_be_gateway(index: &Index, gateway: DeviceId) -> Option<Vec<(DeviceId, String)>> {
    let others = index.workers.iter().filter(|(id, _)| **id != gateway);
    let others: Vec<_> = others
        .filter_map(|(id, _)| {
            let is_online = index.device(*id).is_online();
            Some((*id, is_online, index.state.devices.get(id)?))
        })
        .collect();
    if others.is_empty() {
        return None;
    }
    let online = others.into_iter().filter(|(_, is_online, _)| *is_online);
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
        (state.projects.len(), "project"),
        (state.profiles.len(), "profile"),
        (state.connectors.len(), "connector"),
        (others.count(), "other device"),
    ];
    let has = counted.into_iter().filter(|(count, _)| *count > 0);
    let has: Vec<_> = has
        .map(|(count, what)| formatting::count(count as u64, what))
        .collect();
    (!has.is_empty()).then(|| formatting::all(&has))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::api::{AgentVersion, AgentsThere, AppInfo, NewVersion, UpdateThere};
    use meh_link::build::Running;
    use meh_link::shared::{Device, Project};
    use meh_link::system_load::Capacity;
    use meh_proto::id::ProjectId;

    const NOW: u64 = 1_790_000_000_000;

    #[test]
    fn a_device_that_went_to_update_is_only_missed_when_it_stays_away() {
        let mut bench = Bench::new();
        let first = bench.first;
        let is_restarting = |bench: &Bench, seconds| {
            super::restart_ends_in(&bench.told(), first, Duration::from_secs(seconds)).is_some()
        };
        assert!(!is_restarting(&bench, 1), "it didn't say so");
        bench.at(first).update.is_restarting = true;
        assert!(is_restarting(&bench, 1));
        assert!(!is_restarting(&bench, 30));
    }

    #[test]
    fn an_app_says_when_it_was_last_open() {
        let app = |online, ago| {
            let info = AppInfo {
                online,
                seen_ms: NOW - ago,
                ..AppInfo::default()
            };
            let (mut index, id) = (Index::default(), DeviceId::made_at(1));
            index.apps.insert(id, info);
            index.device(id).into_owned()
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
        let mut shown = |is: Updating| {
            bench.gets = Some((second, is));
            let says = bench.says(second);
            let sign = bench.sign(second, false, "gpu-01").unwrap();
            (says.has_failed(), sign.shows, sign.act, sign.words)
        };
        let version = || "0.5.0-dev.142".to_owned();
        let percent = 40;
        let still = |shows, words: &str| (false, shows, None, words.to_owned());
        assert_eq!(
            shown(Updating::Arriving {
                version: version(),
                percent
            }),
            still(
                Shows::Sending(40),
                "Build 142 is being sent to your gateway, 40%"
            )
        );
        assert_eq!(
            shown(Updating::Sending {
                version: version(),
                percent
            }),
            still(Shows::Sending(40), "Updating, 40%")
        );
        let waits = |after, again_ms| Updating::Waits {
            version: version(),
            after,
            again_ms,
        };
        assert_eq!(
            shown(waits(Some(first), None)),
            still(Shows::Waiting, "Updates after linux-01")
        );
        assert_eq!(
            shown(waits(None, None)),
            still(Shows::Waiting, "Updates soon")
        );
        let (_, shows, act, words) = shown(Updating::Ready {
            version: version(),
            is_same_number: false,
        });
        assert_eq!((shows, act), (Shows::Ready, Some(Act::Update)));
        assert_eq!(words, "Update gpu-01. Build 142 is ready to install.");
        let (went_wrong, shows, act, words) = shown(waits(None, Some(NOW)));
        assert_eq!(
            (went_wrong, shows, act),
            (false, Shows::Waiting, Some(Act::TryAgain))
        );
        assert!(words.starts_with("Build 142 was interrupted. Next try: "));
        let (went_wrong, shows, act, words) = shown(Updating::Failed {
            version: version(),
            how: Failing::NotSent,
            why: "the disk is full".into(),
            again: Some(Again::At { at_ms: NOW }),
            at_ms: None,
        });
        assert_eq!(
            (went_wrong, shows, act),
            (true, Shows::Ready, Some(Act::TryAgain))
        );
        assert_eq!(words, "Try again on gpu-01");
        let says = bench.waits(second);
        let why = "Build 142 couldn't be sent. The disk is full. Next try: ";
        assert!(says.starts_with(why), "{says}");

        bench.at(second).online = false;
        assert_eq!(bench.waits(second), "Updates when it's back online");
    }

    #[test]
    fn a_sign_says_what_a_click_does_or_what_its_waiting_for() {
        let mut bench = Bench::new();
        let first = bench.first;
        let shown = |bench: &Bench, id| {
            let sign = bench.sign(id, false, "linux-01")?;
            Some((sign.shows, sign.act, sign.words))
        };
        assert_eq!(shown(&bench, first), None, "nothing is new");

        bench.offer(first, None);
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Waiting, None));
        assert_eq!(words, "0.4.4 is installing.");
        bench.at(first).online = false;
        assert_eq!(shown(&bench, first), None, "its row says it's offline");
        bench.at(first).online = true;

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
        assert_eq!(
            Asked::to_start(&bench.told(), first),
            None,
            "nothing is new"
        );
        bench.offer_failed(first, 1);
        let asked = Asked::to_start(&bench.told(), first).unwrap();
        let sign = bench.sign(first, true, "linux-01").unwrap();
        assert_eq!((sign.shows, sign.act), (Shows::Restarting, None));

        let after = |bench: &mut Bench, steps: &[Option<u64>]| {
            let mut asked = asked.clone();
            let step = |failed: &Option<u64>| {
                match failed {
                    Some(at) => bench.offer_failed(first, *at),
                    None => bench.offer(first, None),
                }
                asked.goes_on(&bench.told(), first)
            };
            steps.iter().map(step).collect::<Vec<_>>()
        };
        let getting_it = [Some(1), None];
        assert_eq!(after(&mut bench, &getting_it), [true, true]);
        let again = [None, Some(2)];
        assert_eq!(after(&mut bench, &again), [true, false], "it failed again");
        assert_eq!(after(&mut bench, &[Some(2)]), [false]);

        bench.offer(first, None);
        bench.at(first).update.is_proving = true;
        assert!(!asked.clone().goes_on(&bench.told(), first), "it started");
        bench.at(first).update.is_proving = false;
        bench.at(first).online = false;
        assert!(!asked.clone().goes_on(&bench.told(), first), "it restarts");
        bench.at(first).online = true;
        bench.at(first).update.next = None;
        assert!(!asked.clone().goes_on(&bench.told(), first), "it has it");
        bench.index.workers.remove(&first);
        assert!(!asked.clone().goes_on(&bench.told(), first));

        let second = bench.second;
        let mut told = |is| {
            bench.gets = Some((second, is));
            bench.told()
        };
        let version = || "0.4.4".to_owned();
        let ready = told(Updating::Ready {
            version: version(),
            is_same_number: false,
        });
        let next = told(Updating::Waits {
            version: version(),
            after: None,
            again_ms: None,
        });
        let mut asked = Asked::to_start(&ready, second).unwrap();
        assert!(asked.goes_on(&ready, second), "the gateway hasn't answered");
        assert!(!asked.goes_on(&next, second));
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
        bench.at(second).wsl = on("desk", true);
        let pc = Home::Pc {
            name: "desk".into(),
            systems: ids.to_vec(),
        };
        assert_eq!(by_pc(&bench.index, &ids), [pc]);
        assert_eq!(load_of_pc(&bench.index, &ids), None);
        let load = |cpu_percent, left_bytes| SystemLoad {
            cpu_percent,
            disk: Capacity {
                left_bytes,
                all_bytes: 9,
            },
            ..SystemLoad::default()
        };
        bench.index.loads.insert(first, load(40, 7));
        bench.index.loads.insert(second, load(41, 3));
        let shared = load_of_pc(&bench.index, &ids);
        assert_eq!(shared, Some(load(40, 3)), "one PC, and its fullest disk");
        assert_eq!(without_its_pc("Ubuntu on desk", "desk"), "Ubuntu");
        assert_eq!(without_its_pc("work", "desk"), "work");
    }

    pub struct Bench {
        pub index: Index,
        pub first: DeviceId,
        pub second: DeviceId,
        gets: Option<(DeviceId, Updating)>,
    }

    impl Bench {
        pub fn new() -> Self {
            let (first, second) = (DeviceId::made_at(1), DeviceId::made_at(2));
            let mut index = Index::default();
            for (id, name) in [(first, "linux-01"), (second, "linux-02")] {
                let key = meh_link::keys::DeviceKey::generate().public();
                let device = Device::new(name.into(), DeviceKind::Computer, key);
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
                gets: None,
            }
        }

        pub fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        fn offer(&mut self, id: DeviceId, problem: Option<&str>) {
            self.at(id).update.next = Some(NewVersion {
                version: "0.4.4".into(),
                problem: problem.map(str::to_owned),
                again_ms: problem.map(|_| NOW),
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

        pub fn told(&self) -> Index {
            let updates = self.index.workers.keys().filter_map(|id| {
                let gets = self.gets.as_ref().filter(|(to, _)| to == id);
                let gets = gets.map(|(_, is)| is.clone());
                Some((*id, UpdateState::of(&self.index, *id, gets)?))
            });
            Index {
                updates: Some(updates.collect()),
                ..self.index.clone()
            }
        }

        fn says(&self, id: DeviceId) -> UpdateState {
            self.told().update_of(id).unwrap_or_default()
        }

        fn waits(&self, id: DeviceId) -> String {
            what_it_waits_for(&self.index, &self.says(id), NOW)
        }

        fn sign(&self, id: DeviceId, is_asked: bool, name: &str) -> Option<Sign> {
            sign(&self.says(id), &self.waits(id), is_asked, name)
        }

        pub fn takes(&mut self, id: DeviceId, release: &str, follows_channels: bool) {
            let info = self.at(id);
            info.update.release = release.into();
            info.update.build = Some(Running {
                file: "mehd-linux-x64".into(),
                sum: format!("sum of {release}"),
                follows_channels,
                unpacks: true,
                ..Running::default()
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
    fn builds_go_by_their_number() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.at(first).update.release = "0.5.0-dev.114+e3a62bd".into();
        bench.at(first).update.next = Some(NewVersion {
            version: "0.5.0-dev.120".into(),
            ..NewVersion::default()
        });
        assert_eq!(bench.waits(first), "Build 120 is installing.");
    }

    #[test]
    fn one_that_went_back_says_why() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.offer_failed(first, 1);
        let says = bench.says(first);
        assert_eq!(Some(bench.waits(first)), says.is.failure());
        assert_eq!((says.can, says.has_failed()), (Some(Act::TryAgain), true));

        bench.offer(first, Some("Update failed: the disk is full"));
        assert_eq!(
            bench.waits(first),
            "0.4.4 is available. Update failed: the disk is full. meh will try again within a day."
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
        let words = format!("0.4.4 didn't work. {sentence}. meh will try again within a day.");
        assert_eq!(bench.waits(first), words);
        assert_eq!((says.can, says.has_failed()), (Some(Act::TryAgain), true));
    }

    #[test]
    fn worker_and_client_partition_and_admin_checks_agree() {
        use meh_link::{
            api::Scope,
            keys::DeviceKey,
            pairing::Bytes,
            shared::{Device, Gateway},
            trust_alert::TrustAlert,
        };

        let mut bench = Bench::new();
        let (gateway, worker) = (bench.first, bench.second);
        bench.index.state.devices.get_mut(&gateway).unwrap().gateway = Some(Gateway {
            addresses: vec![],
            on_a_vpn: vec![],
            only_lead_out: vec![],
            certificate: Bytes(vec![0; 32]),
        });
        let app = DeviceId::made_at(3);
        let phone = DeviceId::made_at(4);
        let script = DeviceId::made_at(5);
        bench.index.state.devices.insert(
            app,
            Device::new(
                "Mac".into(),
                DeviceKind::App,
                DeviceKey::generate().public(),
            ),
        );
        bench.index.state.devices.insert(
            phone,
            Device::new(
                "iPhone".into(),
                DeviceKind::Phone,
                DeviceKey::generate().public(),
            ),
        );
        bench.index.state.devices.insert(
            script,
            Device::new(
                "CI".into(),
                DeviceKind::Script,
                DeviceKey::generate().public(),
            ),
        );

        for id in [gateway, worker] {
            assert!(is_worker(&bench.index, id));
            assert!(!is_client(&bench.index, id));
        }
        for id in [app, phone, script] {
            assert!(!is_worker(&bench.index, id));
            assert!(is_client(&bench.index, id));
        }

        assert!(is_trusted_admin(&bench.index, app));
        assert!(!is_trusted_admin(&bench.index, phone));
        assert!(can_change_scopes(&bench.index, app, phone));
        assert!(!can_change_scopes(&bench.index, app, app));
        assert!(!can_change_scopes(&bench.index, app, worker));
        assert!(can_manage_device(&bench.index, app, Some(gateway), worker));
        assert!(!can_manage_device(
            &bench.index,
            app,
            Some(gateway),
            gateway
        ));
        assert!(!can_manage_device(&bench.index, app, None, gateway));
        assert!(!can_manage_device(&bench.index, app, Some(gateway), app));

        bench
            .index
            .state
            .devices
            .get_mut(&phone)
            .unwrap()
            .turn(Scope::Admin, true);
        assert!(is_trusted_admin(&bench.index, phone));
        assert!(can_change_scopes(&bench.index, phone, app));
        assert!(can_manage_device(&bench.index, phone, Some(gateway), app));

        bench
            .index
            .state
            .devices
            .get_mut(&phone)
            .unwrap()
            .concerns
            .insert(TrustAlert::Joined, 1);
        assert!(!is_trusted_admin(&bench.index, phone));
        assert!(!can_change_scopes(&bench.index, phone, app));

        let switches = client_switches(&bench.index, app);
        assert_eq!(switches.len(), 3);
        assert!(switches.iter().all(|item| item.on));

        let unknown = DeviceId::made_at(99);
        assert!(may(&bench.index, unknown, DeviceKind::App, Scope::Admin));
        assert!(!may(&bench.index, unknown, DeviceKind::Phone, Scope::Admin));
        assert!(may(
            &bench.index,
            unknown,
            DeviceKind::Phone,
            Scope::Operate
        ));
    }
}
