use crate::words;
use meh_link::{
    api::{Index, extensions::ExtensionOn, family},
    shared::State,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProjectId, ThreadId},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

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

#[derive(Clone, Debug, Default)]
pub struct Pages {
    pub all: Vec<Page>,
    pub here: Option<ProjectId>,
}

impl Pages {
    pub fn get(&self, id: Id) -> Option<&Page> {
        self.all.iter().find(|page| page.id == id)
    }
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
    kept.is_some_and(|kept| kept.service.is_some() || kept.has_settings())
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
}
