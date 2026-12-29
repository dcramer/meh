use crate::{compose, sidebar::Place, views::places};
use meh_link::{
    api::{Index, views::Inside},
    shared::State,
};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ProjectId,
    ui::{PageKey, PageUnread},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub extension: ExtensionId,
    pub page: Option<PageId>,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageOfAccount {
    pub id: ExtensionId,
    pub page: Option<PageId>,
    pub by: String,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, Default)]
pub struct Pages {
    pub all: Vec<Page>,
    pub of_accounts: Vec<PageOfAccount>,
    pub here: Option<ProjectId>,
}

impl Pages {
    pub fn of(index: &Index, here: Option<ProjectId>) -> Self {
        let of_accounts = places(index, Inside::Account).filter_map(|its| {
            Some(PageOfAccount {
                id: its.extension.parse().ok()?,
                page: its.page,
                by: index.state.extension_name(&its.extension),
                name: its.name.clone(),
                icon: its.icon.clone(),
            })
        });
        let all = places(index, Inside::Project).filter_map(|its| {
            Some(Page {
                extension: its.extension.parse().ok()?,
                page: its.page,
                name: its.name.clone(),
                icon: its.icon.clone(),
            })
        });
        Self {
            all: all.collect(),
            of_accounts: of_accounts.collect(),
            here,
        }
    }

    pub fn get(&self, id: ExtensionId, page: Option<PageId>) -> Option<&Page> {
        self.all
            .iter()
            .find(|its| its.extension == id && its.page == page)
    }

    pub fn of_account(&self, id: ExtensionId, page: Option<PageId>) -> Option<&PageOfAccount> {
        self.of_accounts
            .iter()
            .find(|its| its.id == id && its.page == page)
    }

    pub fn all_of_account(&self, id: ExtensionId) -> impl Iterator<Item = &PageOfAccount> {
        self.of_accounts.iter().filter(move |its| its.id == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub extension: ExtensionId,
    pub page: Option<PageId>,
    pub place: Place,
    pub name: String,
    pub by: String,
    pub icon: String,
    pub is_pinned: bool,
    pub unread: Option<PageUnread>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InSidebar {
    pub of_accounts: Vec<Listed>,
    pub of_a_project: Vec<Listed>,
    pub project: Option<ProjectId>,
}

impl InSidebar {
    pub fn new(index: &Index, pages: &Pages, last: Option<ProjectId>) -> Self {
        let state = &index.state;
        let is_real = |id: &ProjectId| state.real_projects().any(|(its, _)| its == id);
        let project = pages.here.filter(is_real).or(last.filter(is_real));
        let project = project.or_else(|| Some(compose::projects(index).first()?.id));
        let listed = |extension: ExtensionId,
                      page: Option<PageId>,
                      place,
                      key: PageKey,
                      name: &String,
                      icon: &String| {
            let by = state.extension_name(extension.as_str());
            Listed {
                extension,
                page,
                place,
                name: name.clone(),
                by: if by == *name { String::new() } else { by },
                icon: icon.clone(),
                is_pinned: state.is_page_pinned(extension, page),
                unread: index.pages_unread.get(&key).copied(),
            }
        };
        let of_accounts = pages.of_accounts.iter();
        let of_accounts =
            of_accounts.filter(|its| state.has_use_for_a_page(its.id, Inside::Account));
        let of_accounts = of_accounts.map(|its| {
            listed(
                its.id,
                its.page,
                Place::PageOfAccount(its.id, its.page),
                PageKey::Account {
                    extension: its.id,
                    page: its.page,
                },
                &its.name,
                &its.icon,
            )
        });
        let of_a_project = project.into_iter().flat_map(|project| {
            let all = pages.all.iter();
            all.map(move |its| {
                (
                    project,
                    its,
                    Place::Extension(project, its.extension, its.page),
                )
            })
        });
        let of_a_project = of_a_project.map(|(project, its, place)| {
            listed(
                its.extension,
                its.page,
                place,
                PageKey::Project {
                    project,
                    extension: its.extension,
                    page: its.page,
                },
                &its.name,
                &its.icon,
            )
        });
        Self {
            of_accounts: by_name(of_accounts),
            of_a_project: by_name(of_a_project),
            project,
        }
    }

    pub fn all(&self) -> impl Iterator<Item = &Listed> {
        self.of_accounts.iter().chain(&self.of_a_project)
    }

    pub fn pinned(&self) -> impl Iterator<Item = &Listed> {
        self.all().filter(|its| its.is_pinned)
    }

    pub fn has_more(&self) -> bool {
        self.all().any(|its| !its.is_pinned)
    }

    pub fn unpinned_unread(&self) -> Option<PageUnread> {
        PageUnread::most_urgent(
            self.all()
                .filter(|its| !its.is_pinned)
                .filter_map(|its| its.unread),
        )
    }
}

fn by_name(all: impl Iterator<Item = Listed>) -> Vec<Listed> {
    let mut all: Vec<_> = all.collect();
    all.sort_by_cached_key(|its| (its.name.to_lowercase(), its.extension, its.page));
    all
}

pub fn icon_of(state: &State, id: &str) -> String {
    let icon = state.about(id).and_then(|its| its.icon.clone());
    icon.unwrap_or_else(|| "puzzle".to_owned())
}

pub fn one_needs_setup(index: &Index) -> bool {
    let mut all = index.state.extension_ids();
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
        shared::{Device, SignedIn},
    };
    use meh_proto::{
        event::Archived,
        extension::{Fix, InstalledExtension, Package, Runs, Works},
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
        let mut kept = InstalledExtension::without_files(&Package::new(manifest, ""));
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
    fn the_sidebar_lists_each_page_once_and_only_those_of_use() {
        let mut bench = Bench::new();
        let (api, web) = (bench.project, bench.another_project("web"));
        let (graph, errors) = ("graph".parse().unwrap(), "errors".parse().unwrap());
        let pages = |here| Pages {
            all: vec![Page {
                extension: graph,
                page: None,
                name: "Graph".to_owned(),
                icon: "network".to_owned(),
            }],
            of_accounts: vec![PageOfAccount {
                id: errors,
                page: None,
                by: "Acme".to_owned(),
                name: "Errors".to_owned(),
                icon: "bug".to_owned(),
            }],
            here,
        };
        let shown = |index: &Index, here, last| {
            let all = InSidebar::new(index, &pages(here), last);
            all.all().map(|its| its.place).collect::<Vec<_>>()
        };
        let of = |project| Place::Extension(project, graph, None);
        assert_eq!(shown(&bench.index, Some(web), Some(api)), [of(web)]);
        assert_eq!(shown(&bench.index, None, Some(api)), [of(api)]);
        assert_eq!(shown(&bench.index, None, Some(web)), [of(web)]);
        let gone = ProjectId::made_at(9);
        assert_eq!(shown(&bench.index, None, Some(gone)).len(), 1);
        bench.chats_in(None);
        let chats = bench.index.state.chats().next();
        assert_eq!(shown(&bench.index, chats, Some(web)), [of(web)]);

        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        let state = &mut bench.index.state;
        state.extensions.insert("errors".to_owned(), kept);
        state.accounts.insert(errors, SignedIn::default());
        state.pages_pinned.insert(errors, true);
        let all = InSidebar::new(&bench.index, &pages(None), Some(web));
        let pinned: Vec<_> = all.pinned().map(|its| its.place).collect();
        assert_eq!(pinned, [Place::PageOfAccount(errors, None)]);
        assert!(all.has_more());
        bench.index.state.pages_pinned.insert(graph, true);
        let all = InSidebar::new(&bench.index, &pages(None), Some(web));
        assert!(!all.has_more(), "nothing is left for the list");
    }

    #[test]
    fn sidebar_pages_surface_unread_and_rollup_unpinned_severity() {
        use meh_proto::ui::{PageKey, PageUnread, Tone};

        let mut bench = Bench::new();
        let project = bench.project;
        let (a, b, c, d): (ExtensionId, ExtensionId, ExtensionId, ExtensionId) = (
            "alpha".parse().unwrap(),
            "beta".parse().unwrap(),
            "gamma".parse().unwrap(),
            "delta".parse().unwrap(),
        );
        let kept = InstalledExtension::without_files(&Package::new("{}", ""));
        for ext in [a, b, c, d] {
            bench
                .index
                .state
                .extensions
                .insert(ext.as_str().to_owned(), kept.clone());
            bench.index.state.accounts.insert(ext, SignedIn::default());
        }
        bench.index.state.pages_pinned.insert(a, true);
        let pages = Pages {
            all: vec![Page {
                extension: d,
                page: None,
                name: "Delta".to_owned(),
                icon: "box".to_owned(),
            }],
            of_accounts: vec![
                PageOfAccount {
                    id: a,
                    page: None,
                    by: "A".to_owned(),
                    name: "Alpha".to_owned(),
                    icon: "bell".to_owned(),
                },
                PageOfAccount {
                    id: b,
                    page: None,
                    by: "B".to_owned(),
                    name: "Beta".to_owned(),
                    icon: "bug".to_owned(),
                },
                PageOfAccount {
                    id: c,
                    page: None,
                    by: "C".to_owned(),
                    name: "Gamma".to_owned(),
                    icon: "activity".to_owned(),
                },
            ],
            here: Some(project),
        };

        let good = PageUnread {
            tone: Some(Tone::Good),
        };
        let news = PageUnread { tone: None };
        let warn = PageUnread {
            tone: Some(Tone::Warn),
        };
        let bad = PageUnread {
            tone: Some(Tone::Bad),
        };

        bench.index.pages_unread.insert(
            PageKey::Account {
                extension: a,
                page: None,
            },
            bad,
        );
        let sidebar = InSidebar::new(&bench.index, &pages, Some(project));
        assert_eq!(sidebar.pinned().next().unwrap().unread, Some(bad));
        assert_eq!(sidebar.unpinned_unread(), None);

        bench.index.pages_unread.insert(
            PageKey::Account {
                extension: b,
                page: None,
            },
            good,
        );
        let sidebar = InSidebar::new(&bench.index, &pages, Some(project));
        assert_eq!(sidebar.unpinned_unread(), Some(good));

        bench.index.pages_unread.insert(
            PageKey::Project {
                project,
                extension: d,
                page: None,
            },
            news,
        );
        let sidebar = InSidebar::new(&bench.index, &pages, Some(project));
        assert_eq!(sidebar.unpinned_unread(), Some(news));

        bench.index.pages_unread.insert(
            PageKey::Account {
                extension: c,
                page: None,
            },
            warn,
        );
        let sidebar = InSidebar::new(&bench.index, &pages, Some(project));
        assert_eq!(sidebar.unpinned_unread(), Some(warn));

        bench.index.pages_unread.insert(
            PageKey::Project {
                project,
                extension: d,
                page: None,
            },
            bad,
        );
        let sidebar = InSidebar::new(&bench.index, &pages, Some(project));
        assert_eq!(sidebar.unpinned_unread(), Some(bad));
    }
}
