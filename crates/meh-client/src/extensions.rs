pub mod devices;
pub mod drawn;

use crate::{agents::what_turning_off_stops, connectors::Row, words};
use meh_link::{
    api::{
        Index,
        extensions::{OfferedExtension, OfferedExtensions},
        settings::Change,
    },
    shared::{GITHUB, State},
};
use meh_proto::{
    extension::{ExtensionId, Kept, Needs, Ours, is_own, ours_in},
    id::{DeviceId, ProjectId, ThreadId},
};
use std::{
    cmp::Reverse,
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

const MOST_NAMED: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Id {
    pub fn of(extension: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        extension.hash(&mut hasher);
        Self(hasher.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Agent,
    Provider,
    Service,
    Tool,
    Panel,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Agent,
        Self::Provider,
        Self::Service,
        Self::Tool,
        Self::Panel,
    ];

    pub fn of(ours: &Ours) -> Self {
        if ours.agent.is_some() {
            Self::Agent
        } else if ours.provider.is_some() {
            Self::Provider
        } else if ours.account.is_some() {
            Self::Service
        } else if ours.panel.is_some() || ours.page.is_some() {
            Self::Panel
        } else {
            Self::Tool
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Agent => "Agents",
            Self::Provider => "Providers",
            Self::Service => "Services",
            Self::Tool => "Tools",
            Self::Panel => "Panels",
        }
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
    match state.whose_command(name) {
        Some(another) if another != id => {
            format!("{} brings it", state.extension_name(another.as_str()))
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

pub fn icon_of(state: &State, id: ExtensionId) -> String {
    let kept = state.extensions.get(id.as_str());
    let icon = kept.and_then(Kept::icon);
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

pub fn to_recommend(index: &Index, known: &OfferedExtensions) -> Vec<OfferedExtension> {
    let could_run = |offer: &&OfferedExtension| match offer.needs.as_deref() {
        None => true,
        Some(needs) => Needs::named(needs).is_some_and(|needs| {
            let mut devices = index.workers.values();
            devices.any(|its| needs.fits(&its.system))
        }),
    };
    let is_new = |id: &&String| !index.state.extensions.contains_key(*id);
    let ids = known.recommended.iter().filter(is_new);
    let offers = ids.filter_map(|id| known.offers.iter().find(|offer| offer.extension == *id));
    offers.filter(could_run).cloned().collect()
}

pub fn what_removing_does(index: &Index, id: ExtensionId, now_ms: u64) -> String {
    let kept = index.state.extensions.get(id.as_str());
    let kind = kept.and_then(|kept| ours_in(&kept.manifest).ok());
    let kind = kind.map(|ours| Kind::of(&ours));
    let is_offered = !is_own(id.as_str()) || kept.is_some_and(|kept| kept.release.is_some());
    let extension = id.to_string();
    let stops = what_turning_off_stops(index, &Change::RemoveExtension { extension }, now_ms);
    let what = match kind {
        _ if !is_offered => "It goes for good, with its notes, from all your devices.",
        Some(Kind::Agent) if stops.is_some() => "Your profiles stay.",
        Some(Kind::Agent) => "Your profiles stay, and you can add it back.",
        Some(Kind::Provider) => "Your keys stay, and you can add it back.",
        _ if index.state.accounts.contains_key(&id) => {
            "This signs you out and forgets its settings. You can add it back."
        }
        _ => "This forgets its settings. You can add it back.",
    };
    let all = stops.as_deref().into_iter().chain([what]);
    all.collect::<Vec<_>>().join(" ")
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
            threads_below,
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::{
        event::Archived,
        extension::{Fix, Kept, Package, Works},
    };

    const PHONE: &str = "own:phone";

    fn missing(what: &str) -> Works {
        let (what, fix) = (what.to_owned(), Fix::default());
        Works::Missing { what, fix }
    }

    fn with(all: &[(&str, Works, Check)]) -> Index {
        let mut index = Index::default();
        let manifest = r#"{"extensions": {"tools.meh": {"api": 1, "checks": true}}}"#;
        let mut kept = Kept::without_files(&Package::new(manifest, ""));
        kept.has_program = true;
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

    fn ours_of(name: &str) -> Ours {
        let all = "../meh-extensions/extensions";
        let manifest = std::fs::read_to_string(format!("{all}/{name}/plugin.json"));
        ours_in(&manifest.unwrap()).unwrap()
    }

    #[test]
    fn each_one_from_meh_is_listed_with_its_like() {
        for (kind, all) in [
            (Kind::Agent, &["antigravity", "claude", "codex", "pi"][..]),
            (Kind::Provider, &["openrouter"]),
            (Kind::Service, &["github", "sentry"]),
            (
                Kind::Tool,
                &["android-emulator", "blender", "browser", "ios-simulator"],
            ),
            (Kind::Panel, &["changes", "files", "graph"]),
        ] {
            for name in all {
                assert_eq!(Kind::of(&ours_of(name)), kind, "{name}");
            }
        }
    }

    #[test]
    fn removing_one_says_what_goes_and_if_it_can_come_back() {
        let mut index = Index::default();
        let says = |index: &Index, id: &str| what_removing_does(index, id.parse().unwrap(), 1);
        let mut keeps = |id: &str, manifest: &str, release: Option<&str>| {
            let mut kept = Kept::without_files(&Package::new(manifest.to_owned(), ""));
            kept.release = release.map(str::to_owned);
            index.state.extensions.insert(id.to_owned(), kept);
        };
        let codex = std::fs::read_to_string("../meh-extensions/extensions/codex/plugin.json");
        keeps("codex", &codex.unwrap(), Some("1.0.0"));
        keeps("own:mine", "{}", None);
        keeps("own:web", "{}", Some("1.0.0"));
        assert!(says(&index, "own:mine").contains("for good"));
        assert!(says(&index, "codex").starts_with("Your profiles stay"));
        let back = "This forgets its settings. You can add it back.";
        assert_eq!(says(&index, "own:web"), back);
        let web = "own:web".parse().unwrap();
        index.state.accounts.insert(web, Default::default());
        assert!(says(&index, "own:web").contains("signs you out"));
    }

    #[test]
    fn whats_recommended_is_new_in_the_gateways_order_and_can_run_somewhere() {
        let offer = |id: &str, needs: Option<&str>| OfferedExtension {
            extension: id.to_owned(),
            needs: needs.map(str::to_owned),
            ..OfferedExtension::default()
        };
        let ids = ["own:web", "own:mac", "own:odd", PHONE, "own:gone"];
        let known = OfferedExtensions {
            offers: vec![
                offer("own:graph", None),
                offer(PHONE, None),
                offer("own:odd", Some("a moon")),
                offer("own:mac", Some("mac")),
                offer("own:web", None),
            ],
            recommended: ids.map(str::to_owned).into(),
        };
        let recommends = |index: &Index| {
            let all = to_recommend(index, &known).into_iter();
            all.map(|offer| offer.extension).collect::<Vec<_>>()
        };
        let mut index = Index::default();
        assert_eq!(recommends(&index), ["own:web", PHONE]);
        let mac = WorkerInfo {
            system: "macos".to_owned(),
            ..WorkerInfo::default()
        };
        index.workers.insert(DeviceId::made_at(1), mac);
        assert_eq!(recommends(&index), ["own:web", "own:mac", PHONE]);
        let kept = Kept::without_files(&Package::new("{}", ""));
        index.state.extensions.insert(PHONE.to_owned(), kept);
        assert_eq!(recommends(&index), ["own:web", "own:mac"]);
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
