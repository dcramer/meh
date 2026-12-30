use super::{Looking, MOST_THREADS, Quoted, Typed};
use crate::{
    extensions::{Page, PageOfAccount, Pages},
    formatting, project_name,
    sidebar::{self, Place},
    skills, spaces,
    spaces::can_create,
    views,
};
use meh_link::{
    api::{Index, Listed, views::Inside},
    thread_search::{SearchMatch, score, title_fits},
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::State,
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

const MOST_PLACES: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: &'static str,
    pub found: Vec<Found>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub place: Place,
    pub title: String,
    pub icon: Option<String>,
    pub is: Is,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Is {
    Thread(Thread),
    Elsewhere { kind: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub within: String,
    pub age: String,
    pub is_archived: bool,
    pub mark: State,
    pub said: Option<Quoted>,
}

struct Match {
    score: u32,
    recent: (bool, u64),
    found: Found,
}

pub fn groups(
    index: &Index,
    typed: &str,
    looking: &Looking,
    pages: &Pages,
    now: u64,
) -> Vec<Group> {
    groups_of(index, typed, looking, pages, now, |_| true)
}

pub fn groups_of(
    index: &Index,
    typed: &str,
    looking: &Looking,
    pages: &Pages,
    now: u64,
    opens: impl Fn(Place) -> bool,
) -> Vec<Group> {
    if typed.trim().is_empty() {
        return before_you_type(index, pages, now, opens);
    }
    let read = Typed::read(index, typed);
    let threads = threads_named(index, looking, &read, now);
    let threads = best(threads, read.most_threads());
    let mut places = places_named(index, &read, pages);
    places.retain(|its| opens(its.found.place));
    let places = best(places, MOST_PLACES);
    let mut artifacts = artifacts_named(index, &read);
    artifacts.retain(|its| opens(its.found.place));
    let artifacts = best(artifacts, MOST_PLACES);
    let listed: BTreeSet<_> = threads
        .iter()
        .filter_map(|its| thread(&its.found))
        .collect();
    let said = looking.said(index, &listed, now);
    let score = |of: &[Match]| of.first().map(|its| its.score);
    let mut groups = [("Threads", threads), ("Go to", places)];
    if score(&groups[1].1) > score(&groups[0].1) {
        groups.reverse();
    }
    let named = groups.map(|(name, matches)| Group {
        name,
        found: matches.into_iter().map(|its| its.found).collect(),
    });
    let artifacts = Group {
        name: "Artifacts",
        found: artifacts.into_iter().map(|its| its.found).collect(),
    };
    let said = Group {
        name: "In the conversation",
        found: said,
    };
    let all = named.into_iter().chain([artifacts, said]);
    all.filter(|group| !group.found.is_empty()).collect()
}

fn before_you_type(
    index: &Index,
    pages: &Pages,
    now: u64,
    opens: impl Fn(Place) -> bool,
) -> Vec<Group> {
    let open = index.threads.iter();
    let mut open: Vec<_> = open
        .filter(|(_, listed)| listed.summary.archived.is_none())
        .filter(|(_, listed)| spaces::is_shown(index, listed.target))
        .filter(|(_, listed)| !crate::automations::is_unpromoted_run(listed))
        .collect();
    open.sort_unstable_by_key(|(id, listed)| Reverse((listed.summary.last_active_ms, **id)));
    let recent = open.into_iter().take(MOST_THREADS);
    let nothing = Looking::default();
    let recent = recent.map(|(id, listed)| found_thread(index, &nothing, *id, listed, None, now));
    let has_chats = !index.state.chats.is_empty();
    let places = [
        Some(Place::NewThread),
        has_chats.then_some(Place::NewChat),
        can_create(index).then_some(Place::NewSpace),
        crate::automations::is_enabled(index).then_some(Place::Automations),
        Some(Place::Notifications),
        Some(Place::Activity),
        Some(Place::AddComputer),
        Some(Place::Keys),
    ];
    let places = places.into_iter().flatten();
    let places = places.map(|place| elsewhere(index, place, ""));
    let here = pages.here.into_iter();
    let here = here.flat_map(|project| {
        let pages = pages.all.iter();
        pages.map(move |page| of_a_project(index, project, page))
    });
    let of_accounts = pages.of_accounts.iter().map(of_an_account);
    let places = here.chain(of_accounts).chain(places);
    let groups = [
        Group {
            name: "Recent",
            found: recent.collect(),
        },
        Group {
            name: "Go to",
            found: places.filter(|its| opens(its.place)).collect(),
        },
    ];
    let groups = groups.into_iter();
    groups.filter(|group| !group.found.is_empty()).collect()
}

fn best(mut matches: Vec<Match>, most: usize) -> Vec<Match> {
    matches.sort_by_key(|its| Reverse((its.score, its.recent)));
    matches.truncate(most);
    matches
}

fn threads_named(index: &Index, looking: &Looking, read: &Typed, now: u64) -> Vec<Match> {
    if !read.names_things() {
        return vec![];
    }
    let all = looking.knows(index).all();
    let all = all.filter(|(_, its)| spaces::is_shown(index, its.target));
    let all = all.filter(|(_, its)| !crate::automations::is_unpromoted_run(its));
    let all = all.filter(|(_, its)| read.target.is_none_or(|only| its.target == only));
    let matches = all.filter_map(|(id, listed)| {
        let SearchMatch { score, recent } = title_fits(&index.state, &read.words, listed)?;
        Some(Match {
            score,
            recent,
            found: found_thread(index, looking, id, listed, None, now),
        })
    });
    matches.collect()
}

pub(super) fn found_thread(
    index: &Index,
    looking: &Looking,
    id: ThreadId,
    listed: &Listed,
    said: Option<Quoted>,
    now: u64,
) -> Found {
    let summary = &listed.summary;
    let is_archived = summary.archived.is_some();
    Found {
        place: Place::Thread(id),
        title: summary.title.clone(),
        icon: is_archived.then(|| "archive".to_owned()),
        is: Is::Thread(Thread {
            within: looking
                .knows(index)
                .parent(id)
                .map_or_else(|| project_name(index, listed.target), |(_, title)| title),
            age: formatting::age(summary.last_active_ms, now),
            is_archived,
            mark: listed.status.state(),
            said,
        }),
    }
}

fn thread(found: &Found) -> Option<ThreadId> {
    match found.place {
        Place::Thread(thread) => Some(thread),
        _ => None,
    }
}

fn elsewhere(index: &Index, place: Place, kind: &str) -> Found {
    Found {
        place,
        title: name(index, place),
        icon: place.icon(index).map(str::to_owned),
        is: Is::Elsewhere { kind: kind.into() },
    }
}

fn of_a_project(index: &Index, project: ProjectId, page: &Page) -> Found {
    Found {
        place: Place::Extension(project, page.extension, page.page),
        title: page.name.clone(),
        icon: Some(page.icon.clone()),
        is: Is::Elsewhere {
            kind: project_name(index, project),
        },
    }
}

fn of_an_account(page: &PageOfAccount) -> Found {
    Found {
        place: Place::PageOfAccount(page.id, page.page),
        title: page.name.clone(),
        icon: Some(page.icon.clone()),
        is: Is::Elsewhere {
            kind: page.by.clone(),
        },
    }
}

fn pages_named(index: &Index, read: &Typed, pages: &Pages) -> Vec<Match> {
    let mut last_active = BTreeMap::<_, u64>::new();
    for listed in index.threads.values().filter(|_| !pages.all.is_empty()) {
        let its = last_active.entry(listed.target).or_default();
        *its = (*its).max(listed.summary.last_active_ms);
    }
    let of_each = index.state.projects.iter().flat_map(|(&project, shared)| {
        let is_here = pages.here == Some(project);
        let recent = (
            is_here,
            last_active
                .get(&project.into())
                .copied()
                .unwrap_or_default(),
        );
        pages.all.iter().filter_map(move |page| {
            let found = of_a_project(index, project, page);
            let is_listed = read.can_list(index, found.place);
            Some(Match {
                score: score(&read.words, &found.title, &shared.name).filter(|_| is_listed)?,
                recent,
                found,
            })
        })
    });
    let of_accounts = pages.of_accounts.iter().filter_map(|page| {
        let found = of_an_account(page);
        let is_listed = read.can_list(index, found.place);
        Some(Match {
            score: score(&read.words, &page.name, &page.by).filter(|_| is_listed)?,
            recent: (false, 0),
            found,
        })
    });
    of_each.chain(of_accounts).collect()
}

fn places_named(index: &Index, read: &Typed, pages: &Pages) -> Vec<Match> {
    let state = &index.state;
    let plain = |place| match place {
        Place::Notifications => (place, "", "notifications security"),
        _ => (place, "", ""),
    };
    let chat = (!state.chats.is_empty()).then_some(Place::NewChat);
    let space = can_create(index).then_some(Place::NewSpace);
    let automations = crate::automations::is_enabled(index).then_some(Place::Automations);
    let projects = state.projects.keys();
    let projects = projects.flat_map(|&id| [Place::Project(id), Place::ProjectSettings(id)]);
    let doing = [
        Place::NewThread,
        Place::Notifications,
        Place::Activity,
        Place::AddProject,
        Place::NewProject,
        Place::AddComputer,
        Place::Keys,
    ];
    let devices = state.devices.iter().map(|(&id, device)| {
        let label = if index.workers.contains_key(&id)
            || device.kind == meh_link::pairing::DeviceKind::Computer
        {
            "Device"
        } else {
            crate::devices::client_kind_label(device.kind)
        };
        (Place::Device(id), label, "")
    });
    let connectors = state.connectors.keys().copied();
    let connectors = connectors.map(|id| (Place::Connector(id), "Connector", ""));
    let skills = skills::sources(index).into_iter();
    let skills = skills.filter(|it| it.repository().is_some());
    let skills = skills.map(|it| (Place::Skills(it.source_mark()), "Skills", ""));
    let profiles = state.once_for_each_key();
    let profiles = profiles.map(|(id, _)| (Place::Profile(*id), "Profile", "limits usage"));
    let all = chat
        .into_iter()
        .chain(space)
        .chain(automations)
        .chain(projects)
        .chain(doing)
        .map(plain);
    let all = all.chain(devices).chain(connectors).chain(skills);
    let all = all
        .chain(profiles)
        .chain(sidebar::Page::ALL.map(Place::Settings).map(plain));
    let listed = all.filter(|(place, ..)| read.can_list(index, *place));
    let matches = listed.filter_map(|(place, kind, also)| {
        let found = elsewhere(index, place, kind);
        Some(Match {
            score: score(&read.words, &found.title, &format!("{kind} {also}"))?,
            recent: (false, 0),
            found,
        })
    });
    matches.chain(pages_named(index, read, pages)).collect()
}

fn artifacts_named(index: &Index, read: &Typed) -> Vec<Match> {
    index
        .artifacts
        .values()
        .filter(|summary| summary.archived_at_ms.is_none())
        .filter(|summary| match summary.scope {
            meh_proto::artifact::ArtifactScope::Space(space) => {
                spaces::is_shown(index, meh_proto::thread::ThreadTarget::Space(space))
                    && index.spaces.get(&space).is_some_and(|s| !s.deleting)
            }
            meh_proto::artifact::ArtifactScope::Thread(thread) => index
                .threads
                .get(&thread)
                .is_some_and(|listed| spaces::is_shown(index, listed.target)),
            meh_proto::artifact::ArtifactScope::Project(project) => {
                index.state.projects.contains_key(&project)
            }
            meh_proto::artifact::ArtifactScope::Global => true,
        })
        .filter_map(|summary| {
            let place = Place::Artifact(summary.id);
            if !read.can_list(index, place) {
                return None;
            }
            let kind = crate::artifact_mentions::scope_label(index, summary.scope);
            let matched = score(&read.words, &summary.name, &format!("{kind} artifact"))?;
            Some(Match {
                score: matched,
                recent: (true, summary.updated_at_ms),
                found: Found {
                    place,
                    title: summary.name.clone(),
                    icon: Some(
                        summary
                            .icon
                            .clone()
                            .unwrap_or_else(|| "layout-grid".to_owned()),
                    ),
                    is: Is::Elsewhere { kind },
                },
            })
        })
        .collect()
}

pub(super) fn name(index: &Index, place: Place) -> String {
    let state = &index.state;
    match place {
        Place::Thread(_) => String::new(),
        Place::Project(id) => format!("New thread in {}", project_name(index, id)),
        Place::ProjectSettings(id) => format!("{} settings", project_name(index, id)),
        Place::NewThread => "New thread".into(),
        Place::NewChat => "New chat".into(),
        Place::NewSpace => "New space".into(),
        Place::Notifications => "Inbox".into(),
        Place::Automations => "Automations".into(),
        Place::Activity => "Activity".into(),
        Place::AddProject => "Add a project".into(),
        Place::NewProject => "New project".into(),
        Place::AddComputer => "Add a device".into(),
        Place::Keys => "Keyboard shortcuts".into(),
        Place::Settings(page) => format!("{} settings", page.name()),
        Place::Device(id) => named(state.devices.get(&id).map(|its| &its.name)),
        Place::Connector(id) => named(state.connectors.get(&id).map(|its| &its.name)),
        Place::Profile(id) => named(state.profiles.get(&id).map(|its| &its.name)),
        Place::Extension(project, ..) => project_name(index, project),
        Place::PageOfAccount(id, page) => {
            let page = views::place(index, id.as_str(), page, Inside::Account);
            named(page.map(|page| &page.name))
        }
        Place::Skills(mark) => named(skills::marked(index, mark).map(|its| its.is.name).as_ref()),
        Place::Artifact(id) => named(index.artifacts.get(&id).map(|its| &its.name)),
    }
}

fn named(name: Option<&String>) -> String {
    name.cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests;
