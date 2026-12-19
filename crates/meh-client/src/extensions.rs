use crate::words;
use meh_link::{
    api::{Index, extensions::Check, extensions::ExtensionThere},
    place,
};
use meh_proto::{extension::Works, id::DeviceId};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnDevices {
    pub says: String,
    pub is_checking: bool,
    pub to_check: Vec<DeviceId>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    Lacks(String),
    NotChecked(String),
    Checking,
}

impl Trouble {
    fn of(there: &ExtensionThere) -> Option<Self> {
        match (&there.check, &there.works) {
            (Check::Running, Works::Ready) => None,
            (Check::Running, _) => Some(Self::Checking),
            (Check::Failed { why }, _) => Some(Self::NotChecked(why.clone())),
            (_, Works::Missing { what, .. }) => Some(Self::Lacks(what.clone())),
            _ => None,
        }
    }

    fn says(&self, names: &[String]) -> String {
        let on = words::all(names);
        match self {
            Self::Lacks(what) if names.len() == 1 => format!("{on} needs {what}"),
            Self::Lacks(what) => format!("{on} need {what}"),
            Self::NotChecked(why) => format!("{on} couldn't be checked: {why}"),
            Self::Checking => format!("Checking {on}"),
        }
    }
}

fn there<'a>(
    index: &'a Index,
    id: &'a str,
) -> impl Iterator<Item = (DeviceId, &'a ExtensionThere)> {
    let runs = |device: &DeviceId| {
        let its = index.state.devices.get(device);
        its.is_some_and(|its| !its.no_threads)
    };
    let workers = index.workers.iter().filter(move |(id, _)| runs(id));
    workers.filter_map(move |(device, info)| {
        let mut all = place::checked(index, info);
        let (_, there) = all.find(|(its, _)| *its == id)?;
        Some((*device, there))
    })
}

pub fn on_devices(index: &Index, id: &str) -> Vec<OnDevices> {
    let mut all = BTreeMap::<_, Vec<_>>::new();
    for (device, there) in there(index, id) {
        if let Some(trouble) = Trouble::of(there) {
            all.entry(trouble).or_default().push(device);
        }
    }
    let is_online = |id: &DeviceId| index.workers.get(id).is_some_and(|info| info.online);
    let all = all.into_iter().map(|(trouble, devices)| {
        let names = devices.iter().map(|id| index.state.device_name(*id));
        let names: Vec<_> = names.collect();
        let is_checking = trouble == Trouble::Checking;
        OnDevices {
            says: trouble.says(&names),
            is_checking,
            to_check: match is_checking {
                true => vec![],
                false => devices.into_iter().filter(is_online).collect(),
            },
        }
    });
    all.collect()
}

pub fn work_nowhere(index: &Index) -> Vec<(String, String)> {
    let ids = index.state.extensions.keys();
    let all = ids.filter_map(|id| {
        let is_open = there(index, id)
            .any(|(_, there)| there.works == Works::Ready || there.check == Check::Running);
        let mut lacks = there(index, id).filter_map(|(_, there)| match &there.works {
            Works::Missing { what, .. } => Some(what.clone()),
            _ => None,
        });
        let what = lacks.next().filter(|_| !is_open)?;
        Some((id.clone(), what))
    });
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
    use meh_link::{
        api::{WorkerInfo, extensions::ExtensionsThere},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::extension::{Kept, Package};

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
}
