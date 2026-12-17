use crate::{
    carried::{BUILT_HERE, Carried},
    limits::capital,
    words,
};
use meh_link::pairing::DeviceKind;
use meh_link::{
    api::{AgentVersion, AppInfo, Index, NewVersion, OldAgent, WorkerInfo},
    load::Load,
    release::{Version, name as version_name},
};
use meh_proto::{id::DeviceId, pr::github_repository};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Update,
    TryAgain,
    Send,
    SendAfterTheGateway,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub words: String,
    pub act: Option<Act>,
    pub is_proving: bool,
    pub is_behind: bool,
    pub went_wrong: bool,
    pub starts_itself: bool,
}

pub fn update(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    carried: &[Carried],
    now: u64,
) -> Update {
    let Some(info) = index.workers.get(&id) else {
        return Update::default();
    };
    let said = without_this_app(index, gateway, id, info, now);
    let now = to_send(index, gateway, id, carried).map(|it| (it, Act::Send));
    let later = || {
        Some((
            after_its_gateway(index, gateway?, id, carried)?,
            Act::SendAfterTheGateway,
        ))
    };
    let Some((sends, act)) = now.or_else(later) else {
        return said;
    };
    let Some(version) = sends.build.version() else {
        return said;
    };
    if said.is_proving || (coming(info) >= Some(version) && !said.went_wrong) {
        return said;
    }
    let has = version.name();
    Update {
        words: match read(&info.release) == Some(version) {
            _ if said.went_wrong => said.words,
            true => format!("This app has a different {has}."),
            false => format!("This app has {has}."),
        },
        act: Some(act),
        is_behind: true,
        starts_itself: false,
        ..said
    }
}

pub fn to_send<'a>(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    carried: &'a [Carried],
) -> Option<&'a Carried> {
    let first = gateway.filter(|gateway| *gateway != id);
    let first = first.map(|gateway| index.workers.get(&gateway).and_then(|it| read(&it.release)));
    let mut fits = that_fit(index, id, carried);
    fits.find(|it| first.is_none_or(|first| first >= it.build.version()))
}

fn that_fit<'a>(
    index: &Index,
    id: DeviceId,
    carried: &'a [Carried],
) -> impl Iterator<Item = &'a Carried> {
    let info = index.workers.get(&id).filter(|info| info.online);
    let takes = info.and_then(|info| Some((info.build.clone()?, read(&info.release)?)));
    let fits = move |it: &&Carried| {
        let takes = takes.as_ref();
        takes.is_some_and(|(running, own)| it.build.fits(running, *own).is_ok())
    };
    carried.iter().filter(fits)
}

fn after_its_gateway<'a>(
    index: &Index,
    gateway: DeviceId,
    id: DeviceId,
    carried: &'a [Carried],
) -> Option<&'a Carried> {
    let first = that_fit(index, gateway, carried).next()?;
    let mut fits = that_fit(index, id, carried);
    fits.find(|it| gateway != id && it.build.version() <= first.build.version())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sending {
    Now,
    InItsTurn,
    Asked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    version: String,
    problem: Option<String>,
}

impl Asked {
    pub fn to_start(info: &WorkerInfo) -> Option<Self> {
        let new = info.update.as_ref().filter(|_| info.online)?;
        Some(Self {
            version: new.version.clone(),
            problem: new.problem.clone(),
        })
    }

    pub fn goes_on(&mut self, info: Option<&WorkerInfo>) -> bool {
        let now = info
            .filter(|info| !info.is_proving)
            .and_then(Self::to_start);
        let Some(now) = now.filter(|now| now.version == self.version) else {
            return false;
        };
        let has_failed = now.problem.is_some() && now.problem != self.problem;
        self.problem = now.problem;
        !has_failed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Ready,
    Waiting,
    Updating,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sign {
    pub shows: Shows,
    pub words: String,
    pub act: Option<Act>,
}

pub fn sign(update: &Update, sending: Option<Sending>, name: &str) -> Option<Sign> {
    let still = |shows, words: &str| {
        Some(Sign {
            shows,
            words: words.to_owned(),
            act: None,
        })
    };
    match sending {
        Some(Sending::Now) => return still(Shows::Updating, "Updating. This app is sending it."),
        _ if update.is_proving => {
            return still(Shows::Updating, "Updating. It's making sure it works.");
        }
        Some(Sending::Asked) => return still(Shows::Updating, "Updating. It restarts by itself."),
        Some(Sending::InItsTurn) => {
            return still(
                Shows::Waiting,
                "It goes after the gateway. Keep this app open.",
            );
        }
        None => {}
    }
    let Some(act) = update.act else {
        return update
            .starts_itself
            .then(|| still(Shows::Waiting, &update.words))?;
    };
    let words = match act {
        Act::TryAgain => format!("Try again on {name}"),
        _ if update.starts_itself => format!("{} Click to start it now.", update.words),
        Act::SendAfterTheGateway => format!("Update {name}, after the gateway. {}", update.words),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuck {
    BuiltThere,
    NothingToSend,
    OtherKind,
}

impl Stuck {
    pub fn words(self) -> &'static str {
        match self {
            Self::BuiltThere => "You built it on the device itself, so update it there.",
            Self::NothingToSend => {
                "It doesn't update by itself, and this app has no mehd to send. One opened with ./dev run does."
            }
            Self::OtherKind => {
                "It doesn't update by itself, and this app has no mehd for this kind of device. One opened with ./dev run on a computer like it does."
            }
        }
    }
}

pub fn stuck(index: &Index, id: DeviceId, carried: &[Carried]) -> Option<Stuck> {
    let info = index.workers.get(&id).filter(|info| info.online)?;
    if info.is_proving || info.update.is_some() {
        return None;
    }
    if read(&info.release)?.is_local() {
        return Some(Stuck::BuiltThere);
    }
    let running = info.build.as_ref().filter(|build| build.takes_any)?;
    if carried.iter().any(|it| it.build.file == running.file) {
        return None;
    }
    Some(match running.file == BUILT_HERE {
        true => Stuck::NothingToSend,
        false => Stuck::OtherKind,
    })
}

fn coming(info: &WorkerInfo) -> Option<Version> {
    let new = info.update.as_ref()?;
    let went_back = new.was_sent && new.problem.is_some();
    read(&new.version).filter(|_| !went_back)
}

fn without_this_app(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    info: &WorkerInfo,
    now: u64,
) -> Update {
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
        true if new.was_sent => None,
        true => Some(Act::TryAgain),
        false => Some(Act::Update),
    };
    Update {
        words: match info.online {
            true => new_version(new, is_automatic, now),
            false => WHEN_ITS_BACK.to_owned(),
        },
        act: act.filter(|_| info.online),
        is_proving: false,
        is_behind: true,
        went_wrong,
        starts_itself: info.online && !went_wrong && (is_automatic || new.was_sent),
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
    let offered = coming(first);
    let updates_itself = !info.build.as_ref().is_some_and(|build| build.takes_any);
    let (own, its) = (numbered(&info.release), read(&first.release));
    let is_behind = own.is_some() && own < its.max(offered);
    let has_to_wait = first.is_proving || own >= its;
    let words = match (is_behind, info.online) {
        _ if !updates_itself => String::new(),
        (false, _) => String::new(),
        (true, false) => WHEN_ITS_BACK.to_owned(),
        (true, true) if has_to_wait => format!("Updates after {name}"),
        (true, true) => String::new(),
    };
    Update {
        starts_itself: info.online && !words.is_empty(),
        words,
        is_behind,
        ..Update::default()
    }
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn numbered(version: &str) -> Option<Version> {
    read(version).filter(|version| !version.is_local())
}

fn new_version(new: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = capital(&version_name(&new.version));
    if let Some(problem) = &new.problem {
        let back = problem.strip_prefix("It went back, because it ");
        return match back {
            Some(why) if is_automatic && !new.was_sent => {
                format!("{version} {why}, so it went back. Tries again within a day.")
            }
            Some(why) => format!("{version} {why}, so it went back."),
            None if new.was_sent => format!("{version} didn't work. {problem}"),
            None => format!("{version} is out. {problem}"),
        };
    }
    match new.by_ms {
        Some(by) => format!(
            "{version} starts when nothing is running, or by {}.",
            words::when(by, now)
        ),
        None if is_automatic || new.was_sent => format!("{version} is on its way."),
        None => format!("{version} is out."),
    }
}

fn newest(index: &Index) -> Option<Version> {
    let workers = || index.workers.values();
    let offered = workers().filter_map(coming);
    let running = workers().filter_map(|info| numbered(&info.release));
    offered.chain(running).max()
}

pub fn is_old_app(index: &Index, release: &str) -> bool {
    let own = numbered(release);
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
    pub can_choose: bool,
}

const YOURS: &str = "Yours";
const MEHS_COPY: &str = "meh's copy";

pub fn copies(updates_itself: bool) -> [(bool, &'static str, &'static str); 2] {
    let how = match updates_itself {
        true => "meh keeps it up to date",
        false => "Automatic updates are off",
    };
    [
        (false, YOURS, "You keep it up to date"),
        (true, MEHS_COPY, how),
    ]
}

pub fn agent_lines(name: &str, about: &AgentVersion, wants_mehs: bool) -> Vec<AgentLine> {
    let line = |version: &str, whose| AgentLine {
        name: format!("{name} {version}"),
        words: String::new(),
        whose,
        update: None,
        can_choose: false,
    };
    if about.can_choose && wants_mehs {
        let words = match (about.is_own, &about.problem) {
            (false, _) => String::new(),
            (true, None) => "Installing meh's copy. Yours runs until it's here.".to_owned(),
            (true, Some(why)) => {
                format!("Couldn't install meh's copy: {why}. Yours runs while it keeps trying.")
            }
        };
        return vec![AgentLine {
            words,
            can_choose: true,
            ..line(&about.version, MEHS_COPY)
        }];
    }
    let old = about.yours.as_ref().map(|old| AgentLine {
        words: too_old(old),
        update: Some(old.update.clone()),
        can_choose: about.can_choose,
        ..line(&old.version, if about.can_choose { YOURS } else { "" })
    });
    let in_use = match about.is_own {
        true if old.is_some() => None,
        true => Some(AgentLine {
            can_choose: about.can_choose,
            ..line(&about.version, YOURS)
        }),
        false => Some(line(&about.version, MEHS_COPY)),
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

pub fn older_than_this_app(index: &Index, carried: &[Carried]) -> Vec<DeviceId> {
    let is_older = |info: &WorkerInfo| {
        let (Some(running), Some(own)) = (&info.build, read(&info.release)) else {
            return false;
        };
        let news = |carried: &Carried| {
            let version = carried.build.fits(running, own).ok();
            version.is_some_and(|version| coming(info) < Some(version))
        };
        info.online && carried.iter().any(news)
    };
    let older = index.workers.iter().filter(|(_, info)| is_older(info));
    older.map(|(id, _)| *id).collect()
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
            && info.is_some_and(|info| !info.online && info.machine.as_ref() == Some(machine))
    };
    index.state.devices.keys().find(is_it).copied()
}

pub fn is_shut_in(index: &Index, gateway: DeviceId) -> bool {
    let wsl = index.workers.get(&gateway).and_then(|it| it.wsl.as_ref());
    wsl.is_some_and(|wsl| wsl.is_shut_in)
}

pub fn cut_off_by(index: &Index, new_gateway: DeviceId) -> Vec<DeviceId> {
    if !is_shut_in(index, new_gateway) {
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
        (state.projects.len(), "project"),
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

pub fn needs_github(index: &Index) -> bool {
    let mut projects = index.state.projects.values();
    let is_there = |remote: &String| github_repository(remote).is_some();
    let uses_it = projects.any(|project| project.remote.as_ref().is_some_and(is_there));
    uses_it && !index.github.is_signed_in()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::build::{Build, Running};
    use meh_link::load::Room;
    use meh_link::shared::{Device, Project};
    use meh_proto::id::ProjectId;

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
                ..AgentVersion::default()
            };
            agent_lines("Claude Code", &about, false)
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
    fn mehs_copy_can_be_chosen_only_where_yours_would_do() {
        let lines = |is_own, can_choose, problem: Option<&str>, wants_mehs| {
            let about = AgentVersion {
                version: "2.1.348".into(),
                is_own,
                can_choose,
                problem: problem.map(str::to_owned),
                yours: None,
            };
            let mut lines = agent_lines("Claude Code", &about, wants_mehs);
            assert_eq!(lines.len(), 1);
            lines.remove(0)
        };
        let yours = lines(true, true, None, false);
        assert_eq!((yours.whose, yours.can_choose), ("Yours", true));
        let coming = lines(true, true, None, true);
        assert_eq!((coming.whose, coming.can_choose), ("meh's copy", true));
        assert!(coming.words.starts_with("Installing"));
        let failed = lines(true, true, Some("npm can't be reached"), true);
        assert!(failed.words.contains("npm can't be reached"));
        let here = lines(false, true, None, true);
        assert_eq!((here.whose, &*here.words), ("meh's copy", ""));
        let only = lines(false, false, None, true);
        assert_eq!((only.whose, only.can_choose), ("meh's copy", false));
        let older_mehd = lines(true, false, None, true);
        assert_eq!((older_mehd.whose, older_mehd.can_choose), ("Yours", false));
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
        let mut bench = Bench::new();
        assert!(!is_old_app(&bench.index, "0.4.3"));
        let first = bench.index.workers.entry(bench.first).or_default();
        first.release = "0.4.4".into();
        assert!(is_old_app(&bench.index, "0.4.3"));
        assert!(!is_old_app(&bench.index, "0.4.4"));
        assert!(!is_old_app(&bench.index, ""), "it never said");
    }

    fn carries(version: &str) -> Carried {
        Carried {
            path: "mehd-linux-x64".into(),
            build: Build {
                file: "mehd-linux-x64".into(),
                version: version.into(),
                sum: format!("sum of {version}"),
                size: 7,
                proof: None,
            },
        }
    }

    #[test]
    fn this_app_offers_what_the_device_would_take() {
        let mut bench = Bench::new();
        let first = bench.first;
        let newer = "0.5.0-dev.142";
        assert_eq!(bench.says_with(first, newer).act, None, "it never said");
        bench.takes(first, "0.5.0-dev.141", true);
        let says = bench.says_with(first, newer);
        assert_eq!(says.words, "This app has build 142.");
        assert_eq!(says.act, Some(Act::Send));
        let says = bench.says_with(first, "0.5.0-dev.141+abc.changed");
        assert_eq!(says.words, "This app has a different build 141.");
        assert_eq!(bench.says_with(first, "0.5.0-dev.141"), Update::default());
        assert_eq!(bench.says_with(first, "0.5.0-dev.140"), Update::default());
        bench.at(first).online = false;
        assert_eq!(bench.says_with(first, newer).act, None);

        bench.takes(first, "0.4.3", false);
        bench.at(first).online = true;
        let says = bench.says_with(first, "0.4.4");
        assert_eq!(says.act, None, "nothing proves it");
    }

    #[test]
    fn a_sign_says_what_a_click_does_or_what_its_waiting_for() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        let shown = |bench: &Bench, id| {
            let sign = sign(&bench.says(id), None, "linux-01")?;
            Some((sign.shows, sign.act, sign.words))
        };
        assert_eq!(shown(&bench, first), None, "nothing is new");

        bench.offer(first, None, None);
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Waiting, Some(Act::Update)));
        assert_eq!(words, "0.4.4 is on its way. Click to start it now.");
        let (shows, act, words) = shown(&bench, second).unwrap();
        assert_eq!((shows, act), (Shows::Waiting, None));
        assert_eq!(words, "Updates after linux-01");
        bench.at(second).online = false;
        assert_eq!(shown(&bench, second), None, "its row says it's offline");

        bench.index.state.no_updates = true;
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Ready, Some(Act::Update)));
        assert_eq!(words, "Update linux-01. 0.4.4 is out.");

        bench.offer(first, None, Some("It went back, because it crashed"));
        let (shows, act, words) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Ready, Some(Act::TryAgain)));
        assert_eq!(words, "Try again on linux-01");

        bench.at(first).is_proving = true;
        let (shows, act, _) = shown(&bench, first).unwrap();
        assert_eq!((shows, act), (Shows::Updating, None));
    }

    #[test]
    fn a_device_asked_to_start_its_new_version_shows_it_until_something_comes_of_it() {
        let mut bench = Bench::new();
        let first = bench.first;
        assert_eq!(Asked::to_start(bench.at(first)), None, "nothing is new");
        let crashed = Some("It went back, because it crashed");
        bench.offer(first, None, crashed);
        let asked = Asked::to_start(bench.at(first)).unwrap();
        let sign = sign(&bench.says(first), Some(Sending::Asked), "linux-01").unwrap();
        assert_eq!((sign.shows, sign.act), (Shows::Updating, None));

        let after = |bench: &mut Bench, steps: &[(Option<u64>, Option<&str>)]| {
            let mut asked = asked.clone();
            let step = |(by, problem): &(Option<u64>, Option<&str>)| {
                bench.offer(first, *by, *problem);
                asked.goes_on(Some(bench.at(first)))
            };
            steps.iter().map(step).collect::<Vec<_>>()
        };
        let getting_it = [(None, crashed), (None, None), (Some(NOW), None)];
        assert_eq!(after(&mut bench, &getting_it), [true, true, true]);
        let again = [(None, None), (None, crashed)];
        assert_eq!(after(&mut bench, &again), [true, false], "it failed again");
        let otherwise = [(None, Some("Couldn't get it: the disk is full"))];
        assert_eq!(after(&mut bench, &otherwise), [false]);

        bench.offer(first, None, None);
        bench.at(first).is_proving = true;
        assert!(!asked.clone().goes_on(Some(bench.at(first))), "it started");
        bench.at(first).is_proving = false;
        bench.at(first).online = false;
        assert!(!asked.clone().goes_on(Some(bench.at(first))), "it restarts");
        bench.at(first).online = true;
        bench.at(first).update = None;
        assert!(!asked.clone().goes_on(Some(bench.at(first))), "it has it");
        assert!(!asked.clone().goes_on(None));
    }

    #[test]
    fn a_sign_follows_what_this_app_sends() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.takes(first, "0.5.0-dev.141", true);
        bench.takes(second, "0.5.0-dev.141", true);
        let shown = |id, sending| {
            let update = bench.says_with(id, "0.5.0-dev.142");
            sign(&update, sending, "linux-02").unwrap()
        };
        let ready = shown(first, None);
        assert_eq!(ready.words, "Update linux-02. This app has build 142.");
        assert_eq!((ready.shows, ready.act), (Shows::Ready, Some(Act::Send)));
        let after = shown(second, None);
        assert_eq!(
            after.words,
            "Update linux-02, after the gateway. This app has build 142."
        );
        assert_eq!(after.shows, Shows::Ready);
        let queued = shown(second, Some(Sending::InItsTurn));
        assert_eq!((queued.shows, queued.act), (Shows::Waiting, None));
        let sending = shown(first, Some(Sending::Now));
        assert_eq!((sending.shows, sending.act), (Shows::Updating, None));
    }

    #[test]
    fn a_device_that_cant_be_updated_from_here_says_why() {
        let mut bench = Bench::new();
        let first = bench.first;
        let says = |bench: &Bench, carried: &[Carried]| stuck(&bench.index, first, carried);
        assert_eq!(says(&bench, &[]), None, "a release gets them from us");
        bench.takes(first, "0.5.0-dev.153", true);
        bench.at(first).build.as_mut().unwrap().file = BUILT_HERE.into();
        assert_eq!(says(&bench, &[]), Some(Stuck::NothingToSend));
        let mut own = carries("0.5.0-dev.153");
        own.build.file = BUILT_HERE.into();
        assert_eq!(says(&bench, &[own]), None, "it has the newest there is");

        bench.at(first).build.as_mut().unwrap().file = "mehd-plan9-x64".into();
        assert_eq!(says(&bench, &[]), Some(Stuck::OtherKind));
        bench.at(first).is_proving = true;
        assert_eq!(says(&bench, &[]), None, "it just got one");
        bench.at(first).is_proving = false;
        bench.at(first).online = false;
        assert_eq!(says(&bench, &[]), None);

        *bench.at(first) = WorkerInfo {
            online: true,
            release: "0.5.0-dev.0".into(),
            ..WorkerInfo::default()
        };
        assert_eq!(says(&bench, &[]), Some(Stuck::BuiltThere));
    }

    #[test]
    fn a_local_build_is_never_called_older() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.takes(first, "0.5.0-dev.153", true);
        bench.at(second).release = "0.5.0-dev.0".into();
        assert_eq!(bench.says(second), Update::default());
        bench.at(second).online = false;
        assert_eq!(bench.says(second), Update::default());
        assert!(!is_old_app(&bench.index, "0.5.0-dev.0"));
        bench.at(second).release = "0.6.0-dev.0".into();
        assert!(!is_old_app(&bench.index, "0.5.0-dev.153"));
    }

    #[test]
    fn what_was_sent_waits_or_says_why_it_went_back() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.takes(first, "0.5.0-dev.141", true);
        let sent = |by_ms, problem: Option<&str>| NewVersion {
            version: "0.5.0-dev.142".into(),
            by_ms,
            problem: problem.map(str::to_owned),
            was_sent: true,
        };
        bench.at(first).update = Some(sent(Some(NOW), None));
        assert_eq!(
            bench.says_with(first, "0.5.0-dev.142").act,
            Some(Act::Update)
        );

        bench.at(first).update = Some(sent(None, Some("It went back, because it crashed")));
        let says = bench.says(first);
        assert_eq!(says.words, "Build 142 crashed, so it went back.");
        assert_eq!((says.act, says.went_wrong), (None, true));
        assert_eq!(bench.says_with(first, "0.5.0-dev.143").act, Some(Act::Send));
    }

    #[test]
    fn the_gateway_gets_it_before_the_others() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.takes(first, "0.5.0-dev.141", true);
        bench.takes(second, "0.5.0-dev.141", true);
        let newer = "0.5.0-dev.142";
        let says = bench.says_with(second, newer);
        assert_eq!(says.act, Some(Act::SendAfterTheGateway));
        assert_eq!(says.words, "This app has build 142.");
        bench.at(first).build = None;
        let says = bench.says_with(second, newer);
        assert_eq!(says.act, None, "its gateway would never have it");
        bench.takes(first, newer, true);
        assert_eq!(bench.says_with(second, newer).act, Some(Act::Send));
        assert_eq!(bench.says(second).words, "", "it doesn't update by itself");
    }

    #[test]
    fn every_older_device_is_counted_whichever_goes_first() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        bench.takes(first, "0.5.0-dev.141", true);
        bench.takes(second, "0.5.0-dev.141", true);
        let carried = [carries("0.5.0-dev.142")];
        let older = |bench: &Bench| older_than_this_app(&bench.index, &carried);
        assert_eq!(older(&bench).len(), 2);
        bench.at(first).update = Some(NewVersion {
            version: "0.5.0-dev.142".into(),
            by_ms: None,
            problem: None,
            was_sent: true,
        });
        assert_eq!(older(&bench), [second], "the first has it, and waits");
        bench.at(second).online = false;
        assert!(older(&bench).is_empty());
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
        bench.at(first).wsl = on("desk", true);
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
                    mehs_copies: Default::default(),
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
                was_sent: false,
            });
        }

        fn says(&self, id: DeviceId) -> Update {
            update(&self.index, Some(self.first), id, &[], NOW)
        }

        fn takes(&mut self, id: DeviceId, release: &str, takes_any: bool) {
            let info = self.at(id);
            info.release = release.into();
            info.build = Some(Running {
                file: "mehd-linux-x64".into(),
                sum: format!("sum of {release}"),
                takes_any,
            });
        }

        fn says_with(&self, id: DeviceId, version: &str) -> Update {
            let carried = [carries(version)];
            update(&self.index, Some(self.first), id, &carried, NOW)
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

        *bench.at(first) = WorkerInfo {
            online: true,
            release: "0.4.4".into(),
            is_proving: true,
            ..WorkerInfo::default()
        };
        assert!(bench.says(first).is_proving);
        assert_eq!(bench.says(second).words, "Updates after linux-01");

        bench.at(first).is_proving = false;
        assert_eq!(bench.says(second).words, "");
        assert!(bench.says(second).is_behind);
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
        bench.at(first).update = Some(NewVersion {
            version: "0.5.0-dev.120".into(),
            ..NewVersion::default()
        });
        assert_eq!(bench.says(first).words, "Build 120 is on its way.");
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
