use crate::{
    board::Board,
    connectors::Row,
    known::{Seen, Slot, Version},
    words,
};
use meh_link::{
    api::{
        Index,
        extensions::{ExtensionOn, GetOfferedExtensions, OfferedExtensions},
        family,
    },
    shared::{GITHUB, State},
};
use meh_proto::{
    extension::{ExtensionId, Panel, ours_in},
    id::{DeviceId, ProjectId, ThreadId},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

const MOST_NAMED: usize = 3;

impl Board {
    pub fn looks_for_extensions(&mut self) {
        self.asks_again(&Slot::<GetOfferedExtensions>::only());
        self.wants_offered_extensions();
    }

    pub fn wants_offered_extensions(&mut self) {
        let kept = Version::newest_of(&self.index.saved().extensions);
        self.wants_in(&Slot::only(), GetOfferedExtensions {}, kept);
    }

    pub fn offered_extensions(&self) -> Seen<OfferedExtensions> {
        self.seen(&Slot::<GetOfferedExtensions>::only())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Id {
    pub fn of(extension: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        extension.hash(&mut hasher);
        Self(hasher.finish())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: Id,
    pub name: String,
    pub icon: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageOfAccount {
    pub id: ExtensionId,
    pub by: String,
    pub name: String,
    pub icon: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Pages {
    pub all: Vec<Page>,
    pub of_accounts: Vec<PageOfAccount>,
    pub here: Option<ProjectId>,
}

impl Pages {
    pub fn get(&self, id: Id) -> Option<&Page> {
        self.all.iter().find(|page| page.id == id)
    }

    pub fn of_account(&self, id: ExtensionId) -> Option<&PageOfAccount> {
        self.of_accounts.iter().find(|page| page.id == id)
    }
}

fn what_it_may(id: ExtensionId) -> &'static str {
    match id.as_str() {
        GITHUB => "Agents read, change and merge as you, in every repository you can",
        _ => "It can do anything your sign-in can",
    }
}

pub fn about_command(index: &Index, id: ExtensionId, name: &str) -> String {
    let has_its_own = |id: &DeviceId| {
        let its = index.workers.get(id);
        its.is_some_and(|its| its.extensions.own_commands.contains(name))
    };
    let devices = index.state.devices.iter();
    let own = devices.filter(|(id, _)| has_its_own(id));
    let own: Vec<_> = own.map(|(_, device)| device.name.clone()).collect();
    let all = what_it_may(id);
    match own.len() {
        0 => all.to_owned(),
        1 => format!("{all}. {} uses its own", own[0]),
        _ => format!("{all}. {} use their own", words::some(&own, MOST_NAMED)),
    }
}

pub fn where_its_command_is(index: &Index, id: ExtensionId, name: &str, its: &Row) -> String {
    let state = &index.state;
    if !state.has_on(id.as_str()) {
        return "Off".to_owned();
    }
    match state.whose_command(name) {
        Some(another) if another != id => {
            format!("{} brings it", name_of(state, another))
        }
        _ if its.wants_sign_in.is_some() => String::new(),
        _ if id.as_str() == GITHUB && is_grouped(state) => "Not in groups".to_owned(),
        _ => "In every project".to_owned(),
    }
}

fn is_grouped(state: &State) -> bool {
    let mut devices = state.devices.values();
    devices.any(|its| its.group.is_some())
}

fn shown_as(state: &State, id: ExtensionId) -> Option<Panel> {
    let kept = state.extensions.get(id.as_str())?;
    let ours = ours_in(&kept.manifest).ok()?;
    Some(ours.shown_as().clone())
}

pub fn name_of(state: &State, id: ExtensionId) -> String {
    let name = shown_as(state, id).map(|its| its.name);
    let name = name.filter(|name| !name.is_empty());
    name.unwrap_or_else(|| id.to_string())
}

pub fn icon_of(state: &State, id: ExtensionId) -> String {
    let icon = shown_as(state, id).map(|its| its.icon);
    let icon = icon.filter(|icon| !icon.is_empty());
    icon.unwrap_or_else(|| "puzzle".to_owned())
}

pub fn threads_in(index: &Index, project: ProjectId) -> Vec<ThreadId> {
    let all = index.threads.iter();
    let open = all.filter(|(_, its)| its.project == project && its.summary.archived.is_none());
    let open: BTreeSet<_> = open.map(|(id, _)| *id).collect();
    let above = |id: &ThreadId| {
        index.threads[id]
            .summary
            .parent
            .filter(|it| open.contains(it))
    };
    let top = |id: ThreadId| std::iter::successors(Some(id), above).last();
    let mut open: Vec<_> = open.iter().copied().collect();
    open.sort_by_cached_key(|id| (Reverse(top(*id)), *id));
    open
}

pub fn threads_below(index: &Index, thread: ThreadId) -> Vec<ThreadId> {
    let is_archived = |id: &ThreadId| {
        let listed = index.threads.get(id);
        listed.is_some_and(|listed| listed.summary.archived.is_some())
    };
    let mut below = family(&index.threads, thread);
    below.retain(|id| is_archived(id) == is_archived(&thread));
    below
}

pub fn has_settings(state: &State, id: ExtensionId) -> bool {
    let kept = state.extensions.get(id.as_str());
    kept.is_some_and(|kept| kept.has_settings()) || state.signs_in_to(id).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnDevices {
    pub says: String,
    pub is_checking: bool,
    pub to_check: Vec<DeviceId>,
}

fn says(is: &ExtensionOn, names: &[String]) -> Option<String> {
    let on = words::all(names);
    Some(match is {
        ExtensionOn::Lacks { what } if names.len() == 1 => format!("{on} needs {what}"),
        ExtensionOn::Lacks { what } => format!("{on} need {what}"),
        ExtensionOn::NotChecked { why } => format!("{on} couldn't be checked: {why}"),
        ExtensionOn::Checking => format!("Checking {on}"),
        ExtensionOn::Ready | ExtensionOn::Unknown => return None,
    })
}

pub fn on_devices(index: &Index, id: &str) -> Vec<OnDevices> {
    let mut all = BTreeMap::<_, Vec<_>>::new();
    for (device, is) in index.extension(id).into_owned().on {
        all.entry(is).or_default().push(device);
    }
    let all = all.into_iter().filter_map(|(is, devices)| {
        let names = devices.iter().map(|id| index.state.device_name(*id));
        let names: Vec<_> = names.collect();
        let is_checking = is == ExtensionOn::Checking;
        let could_look = |id: &DeviceId| !is_checking && index.device(*id).is_online();
        Some(OnDevices {
            says: says(&is, &names)?,
            is_checking,
            to_check: devices.into_iter().filter(could_look).collect(),
        })
    });
    all.collect()
}

pub fn work_nowhere(index: &Index) -> Vec<(String, String)> {
    let all = index.state.extensions.keys();
    let all = all.filter_map(|id| Some((id.clone(), index.extension(id).works_nowhere.clone()?)));
    all.collect()
}

pub fn alert(index: &Index, name: impl Fn(&str) -> String) -> Option<String> {
    match &work_nowhere(index)[..] {
        [] => None,
        [(id, what)] => Some(format!("{} needs {what}", name(id))),
        all => {
            let extensions = words::count(all.len() as u64, "extension");
            Some(format!("{extensions} can't be used yet"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        api::{
            WorkerInfo,
            extensions::{Check, ExtensionThere, ExtensionsThere},
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::{
        event::Archived,
        extension::{Kept, Package, Works},
    };

    const PHONE: &str = "own:phone";

    fn missing(what: &str) -> Works {
        let (what, setup) = (what.to_owned(), None);
        Works::Missing { what, setup }
    }

    fn with(all: &[(&str, Works, Check)]) -> Index {
        let mut index = Index::default();
        let kept = Kept::without_files(&Package::new("{}", ""));
        index.state.extensions.insert(PHONE.to_owned(), kept);
        for (at, (name, works, check)) in all.iter().enumerate() {
            let id = DeviceId::made_at(at as u64 + 1);
            let key = DeviceKey::generate().public();
            let device = Device::new((*name).to_owned(), DeviceKind::Computer, key);
            index.state.devices.insert(id, device);
            let there = ExtensionThere {
                installation: None,
                works: works.clone(),
                check: check.clone(),
            };
            let info = WorkerInfo {
                online: *name != "attic",
                extensions: ExtensionsThere {
                    checked: Some([(PHONE.to_owned(), there)].into()),
                    ..ExtensionsThere::default()
                },
                ..WorkerInfo::default()
            };
            index.workers.insert(id, info);
        }
        index
    }

    fn said(index: &Index) -> Vec<(String, usize)> {
        let all = on_devices(index, PHONE).into_iter();
        all.map(|it| (it.says, it.to_check.len())).collect()
    }

    #[test]
    fn devices_that_lack_the_same_share_a_line() {
        let why = "it took over a minute".to_owned();
        let index = with(&[
            ("atlas", missing("Xcode"), Check::Over),
            ("attic", missing("Xcode"), Check::Over),
            ("forge", Works::Ready, Check::Running),
            ("mini", missing("an iOS runtime"), Check::Over),
            ("new", Works::Unknown, Check::Running),
            ("old", Works::Ready, Check::Failed { why }),
        ]);
        let expected = [
            ("atlas and attic need Xcode", 1),
            ("mini needs an iOS runtime", 1),
            ("old couldn't be checked: it took over a minute", 1),
            ("Checking new", 0),
        ];
        assert_eq!(said(&index), expected.map(|(says, n)| (says.to_owned(), n)));
    }

    #[test]
    fn you_are_only_alerted_once_it_works_nowhere() {
        let name = |id: &str| id.replace("own:", "The ");
        let lacks = |more: &[(&str, Works, Check)]| {
            let first = ("atlas", missing("Xcode"), Check::Over);
            let all: Vec<_> = std::iter::once(first).chain(more.iter().cloned()).collect();
            with(&all)
        };
        let mut index = lacks(&[]);
        let said = alert(&index, name);
        assert_eq!(said.as_deref(), Some("The phone needs Xcode"));
        index.state.extensions_off.insert(PHONE.to_owned());
        assert_eq!(alert(&index, name), None);
        assert_eq!(said_when_ready(&lacks), None);
        let checking = lacks(&[("mini", Works::Unknown, Check::Running)]);
        assert_eq!(alert(&checking, name), None);
        let mut idle = lacks(&[]);
        for device in idle.state.devices.values_mut() {
            device.no_threads = true;
        }
        assert_eq!(alert(&idle, name), None);
    }

    fn said_when_ready(lacks: &impl Fn(&[(&str, Works, Check)]) -> Index) -> Option<String> {
        let index = lacks(&[("mini", Works::Ready, Check::Over)]);
        alert(&index, str::to_owned)
    }

    #[test]
    fn a_projects_threads_are_whole_families_with_the_newest_first() {
        let mut bench = Bench::new();
        let old = bench.thread("Checkout", |_| {});
        let new = bench.thread("Footer", |_| {});
        let cart = bench.thread("Cart", |its| its.parent = Some(old));
        let load = bench.thread("Load test", |its| its.parent = Some(cart));
        let over = bench.thread("Over", |its| its.archived = Some(Archived::Merged));
        let left = bench.thread("Left by it", |its| its.parent = Some(over));
        let chats = bench.chats_in(None);
        bench.chat(chats, "Elsewhere");
        let index = &bench.index;
        assert_eq!(
            threads_in(index, bench.project),
            [left, new, old, cart, load]
        );
        assert_eq!(threads_below(index, old), [cart, load]);
        assert_eq!(threads_below(index, over), [], "it isn't archived");
        assert_eq!(threads_below(index, new), []);
    }

    #[test]
    fn a_command_says_which_devices_use_their_own() {
        let mut index = Index::default();
        let has = |index: &mut Index, at: u64, name: &str| {
            let id = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let device = Device::new(name.to_owned(), DeviceKind::Computer, key);
            index.state.devices.insert(id, device);
            let extensions = ExtensionsThere {
                own_commands: ["sentry".to_owned()].into(),
                ..ExtensionsThere::default()
            };
            let info = WorkerInfo {
                extensions,
                ..WorkerInfo::default()
            };
            index.workers.insert(id, info);
        };
        let [sentry, github] = ["sentry", GITHUB].map(|id| id.parse().unwrap());
        let all = "It can do anything your sign-in can";
        assert_eq!(about_command(&index, sentry, "sentry"), all);
        has(&mut index, 1, "atlas");
        assert_eq!(
            about_command(&index, sentry, "sentry"),
            format!("{all}. atlas uses its own")
        );
        let its = "Agents read, change and merge as you, in every repository you can";
        assert_eq!(about_command(&index, github, "gh"), its);
        has(&mut index, 2, "gpu-01");
        let both = format!("{all}. atlas and gpu-01 use their own");
        assert_eq!(about_command(&index, sentry, "sentry"), both);
    }
}
