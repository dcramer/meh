use meh_link::{
    api::{Index, updates::Of},
    shared::State,
};
use meh_proto::{
    extension::{ExtensionId, Kept},
    id::ProjectId,
};
use serde::Serialize;
use serde_json::json;
use std::hash::{DefaultHasher, Hash, Hasher};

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

pub fn icon_of(state: &State, id: ExtensionId) -> String {
    let kept = state.extensions.get(id.as_str());
    let icon = kept.and_then(Kept::icon);
    icon.unwrap_or_else(|| "puzzle".to_owned())
}

pub(crate) fn what_the_list_rests_on(index: &Index) -> impl Serialize {
    let state = &index.state;
    let kept = state.extensions.iter().map(|(id, its)| {
        let how = (&its.mark, &its.release, &its.installation, its.on_since_ms);
        (id, how, index.extension(id).into_owned())
    });
    let devices = state.devices.iter();
    let devices = devices.map(|(id, its)| (id, &its.name, &its.tags, &its.group));
    let there = index.workers.iter().map(|(id, its)| {
        let own_commands = &its.extensions.own_commands;
        (
            id,
            index.device(*id).is,
            &its.system,
            &its.tags,
            &its.update.release,
            own_commands,
        )
    });
    let underway = index.underway.iter();
    let underway = underway.filter(|its| matches!(its.of, Of::Extension { .. }));
    let accounts = (&state.accounts, &index.services);
    json!([
        kept.collect::<Vec<_>>(),
        &state.extensions_off,
        devices.collect::<Vec<_>>(),
        there.collect::<Vec<_>>(),
        underway.collect::<Vec<_>>(),
        accounts,
    ])
}

pub(crate) fn what_a_page_rests_on(index: &Index) -> impl Serialize {
    let state = &index.state;
    let used_in = (&state.extensions_used_in, &state.connectors);
    let busy = index.threads.values().filter(|its| its.status.is_busy());
    let busy = busy.map(|its| (its.worker, its.summary.profile));
    let list = what_the_list_rests_on(index);
    json!([list, used_in, busy.collect::<Vec<_>>()])
}

pub fn one_needs_setup(index: &Index) -> bool {
    let mut all = index.state.extensions.keys();
    all.any(|id| index.extension(id).needs_setup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        api::{
            WorkerInfo,
            extensions::{Check, ExtensionThere, ExtensionsThere},
            threads_below, threads_in,
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::{
        event::Archived,
        extension::{Fix, Kept, Package, Runs, Works},
        id::DeviceId,
    };

    const PHONE: &str = "own:phone";

    fn missing(what: &str) -> Works {
        let (what, fix) = (what.to_owned(), Fix::default());
        Works::Missing { what, fix }
    }

    fn with(all: &[(&str, Works, Check)]) -> Index {
        let mut index = Index::default();
        let manifest = r#"{"extensions": {"tools.meh": {"api": 11, "server": {"check": true}}}}"#;
        let mut kept = Kept::without_files(&Package::new(manifest, ""));
        kept.program = Some(Runs {
            name: "phone".to_owned(),
            command: "node server.mjs".to_owned(),
        });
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

    #[test]
    fn whats_shown_is_old_once_a_device_goes_or_comes_back() {
        let mut index = with(&[("atlas", Works::Unknown, Check::Over)]);
        let rests_on = |index: &Index| {
            let all = [
                json!(what_the_list_rests_on(index)),
                json!(what_a_page_rests_on(index)),
            ];
            all.map(|it| it.to_string())
        };
        let there = rests_on(&index);
        for device in index.workers.values_mut() {
            device.online = false;
        }
        let away = rests_on(&index);
        assert!(there.iter().zip(&away).all(|(there, away)| there != away));
    }

    #[test]
    fn it_only_needs_you_once_it_works_nowhere() {
        let lacks = |more: &[(&str, Works, Check)]| {
            let first = ("atlas", missing("Xcode"), Check::Over);
            let all: Vec<_> = std::iter::once(first).chain(more.iter().cloned()).collect();
            with(&all)
        };
        let mut index = lacks(&[]);
        assert!(one_needs_setup(&index));
        index.state.extensions_off.insert(PHONE.to_owned());
        assert!(!one_needs_setup(&index));
        let elsewhere = lacks(&[("mini", Works::READY, Check::Over)]);
        assert!(!one_needs_setup(&elsewhere));
        let checking = lacks(&[("mini", Works::Unknown, Check::Running)]);
        assert!(!one_needs_setup(&checking));
        let mut idle = lacks(&[]);
        for device in idle.state.devices.values_mut() {
            device.no_threads = true;
        }
        assert!(!one_needs_setup(&idle));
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
        assert_eq!(threads_below(&index.threads, old), [cart, load]);
        assert_eq!(threads_below(&index.threads, over), [], "it isn't archived");
        assert_eq!(threads_below(&index.threads, new), []);
    }
}
