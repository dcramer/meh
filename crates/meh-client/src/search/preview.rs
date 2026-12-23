use super::{Looking, Quoted, results::name};
use crate::{
    connectors::{self, WayIn},
    devices,
    limits::{capital, meters},
    paying, project_name,
    provider_keys::agents_on,
    sidebar::{Page, Place},
    skills,
    system::{System, device_icon},
    words::{age, ago},
};
use meh_link::api::{Index, Listed};
use meh_proto::{id::ThreadId, thread::State, words::when};
use std::cmp::Reverse;

const MOST_THREADS: usize = 5;
const MOST_NAMES: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub title: String,
    pub facts: Vec<(&'static str, String)>,
    pub says: &'static str,
    pub said: Vec<Quoted>,
    pub left: Vec<(String, f64, bool)>,
    pub near_is: &'static str,
    pub near: Vec<Near>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Near {
    pub icon: Option<&'static str>,
    pub mark: Option<(State, bool)>,
    pub name: String,
    pub detail: String,
}

pub fn preview(index: &Index, place: Place, looking: &Looking, now: u64) -> Preview {
    let state = &index.state;
    let about = match place {
        Place::Thread(id) => of_thread(index, id, looking, now),
        Place::Project(id) => Preview {
            near_is: "Latest threads",
            near: latest(index, |its| its.project == id, now),
            ..Preview::default()
        },
        Place::Extension(id, _) => Preview {
            near_is: "Latest threads",
            near: latest(index, |its| its.project == id, now),
            ..Preview::default()
        },
        Place::PageOfAccount(_) => says("Across all your projects."),
        Place::ProjectSettings(id) => {
            let remote = state.projects.get(&id).and_then(|its| its.remote.clone());
            Preview {
                facts: remote.map(|it| ("Repository", it)).into_iter().collect(),
                ..says("Its worktrees and connectors.")
            }
        }
        Place::Device(id) => Preview {
            facts: vec![("State", devices::in_a_word(index.device(id).is).into())],
            near_is: "Latest threads",
            near: latest(index, |its| its.worker == id, now),
            ..Preview::default()
        },
        Place::Connector(id) => {
            let connector = state.connectors.get(&id);
            let row = connector.map(|its| connectors::row(index, id, its));
            let facts = row.map(|row| {
                let host = row.host.map(|host| ("Host", host));
                host.into_iter()
                    .chain([("State", in_a_list(&row.way_in))])
                    .collect()
            });
            Preview {
                facts: facts.unwrap_or_default(),
                ..Preview::default()
            }
        }
        Place::Profile(id) => {
            let agent = state.profiles.get(&id).map(|its| its.harness.name());
            Preview {
                facts: agent.map(|it| ("Agent", it.into())).into_iter().collect(),
                left: meters(&index.profile(id, now), now),
                ..Preview::default()
            }
        }
        Place::Skills(id) => {
            let its = skills::repository(index, id);
            let source = skills::source(index, skills::Origin::Repository(id));
            let facts = its.zip(source).map(|(its, source)| {
                let standing = its.standing(now).map(|it| ("State", it.title));
                let how_many = Some(source.how_many()).filter(|words| !words.is_empty());
                let how_many = how_many.map(|words| ("Skills", words));
                how_many.into_iter().chain(standing).collect()
            });
            Preview {
                facts: facts.unwrap_or_default(),
                ..Preview::default()
            }
        }
        Place::Settings(page) => of_page(index, page),
        Place::NewThread => says("Pick a project, then say what you want."),
        Place::NewChat => says("A thread without a project."),
        Place::Notifications => says("What came of your threads."),
        Place::Activity => says("What your agents did, and how much of it."),
        Place::AddProject => says("One you already have."),
        Place::NewProject => says("An empty one, from just a name."),
        Place::AddComputer => says("Another computer to run threads on."),
        Place::Keys => says("All of them, in one list."),
    };
    let title = match place {
        Place::Thread(id) => looking
            .knows(index)
            .get(id)
            .map_or_else(String::new, |its| its.summary.title.clone()),
        place => name(index, place),
    };
    Preview { title, ..about }
}

fn says(says: &'static str) -> Preview {
    Preview {
        says,
        ..Preview::default()
    }
}

fn of_thread(index: &Index, id: ThreadId, looking: &Looking, now: u64) -> Preview {
    let named = looking.knows(index);
    let Some(listed) = named.get(id) else {
        return Preview::default();
    };
    let summary = &listed.summary;
    let device = index.state.devices.get(&listed.worker);
    let device = device.filter(|_| index.workers.len() > 1);
    let archived = summary.archived.and(summary.archived_at_ms);
    let facts = [
        named.parent(id).map(|(_, title)| ("Parent", title)),
        Some(("Project", project_name(index, listed.project))),
        device.map(|its| ("Device", its.name.clone())),
        Some(("Started", capital(&when(id.created_ms(), now)))),
        Some(("Last active", capital(&ago(summary.last_active_ms, now)))),
        archived.map(|at| ("Archived", capital(&ago(at, now)))),
    ];
    let hit = looking.hit(id);
    let lines = hit
        .into_iter()
        .flat_map(|hit| [&hit.best].into_iter().chain(&hit.more));
    let mut said: Vec<_> = lines
        .map(|its| Quoted::of(index, listed, its, now))
        .collect();
    if said.is_empty() && !looking.is_waiting() {
        said.extend(last_said(index, listed, now));
    }
    Preview {
        facts: facts.into_iter().flatten().collect(),
        said,
        ..Preview::default()
    }
}

fn last_said(index: &Index, listed: &Listed, now: u64) -> Option<Quoted> {
    let summary = &listed.summary;
    Some(Quoted {
        seq: summary.seq,
        by: super::whose(index, listed, super::By::Agent),
        icon: None,
        age: age(summary.last_active_ms, now),
        line: summary.said.clone()?,
        found: vec![],
    })
}

fn latest(index: &Index, is_there: impl Fn(&Listed) -> bool, now: u64) -> Vec<Near> {
    let threads = index.threads.iter();
    let mut threads: Vec<_> = threads
        .filter(|(_, its)| its.summary.archived.is_none() && is_there(its))
        .map(|(id, its)| (its.summary.last_active_ms, *id, its))
        .collect();
    threads.sort_unstable_by_key(|(active, id, _)| Reverse((*active, *id)));
    let latest = threads.into_iter().take(MOST_THREADS);
    let near = latest.map(|(active, _, its)| Near {
        icon: None,
        mark: Some((its.status.is, its.status.moves())),
        name: its.summary.title.clone(),
        detail: age(active, now),
    });
    near.collect()
}

fn of_page(index: &Index, page: Page) -> Preview {
    let state = &index.state;
    let near = |icon, name: &str, detail: String| Near {
        icon: Some(icon),
        mark: None,
        name: name.to_owned(),
        detail,
    };
    let list: Vec<_> = match page {
        Page::General => return says("The theme, notifications and telemetry."),
        Page::Extensions => return says("Your agents, and what else is on."),
        Page::Advanced => {
            return says("How much is kept on disk, how far agents go, and exports.");
        }
        Page::Devices => {
            let devices = index.workers.keys();
            let devices = devices.filter_map(|id| Some((*id, state.devices.get(id)?)));
            let devices = devices.map(|(id, its)| {
                let icon = device_icon(index, id, System::of(index, id));
                near(
                    icon,
                    &its.name,
                    devices::in_a_word(index.device(id).is).into(),
                )
            });
            devices.collect()
        }
        Page::Profiles => {
            let profiles = state.once_for_each_key();
            let profiles = profiles.map(|(_, its)| {
                let key = its.account.provider_key();
                let agents = key.map(|key| paying::names(&agents_on(state, key)));
                let agents = agents.unwrap_or_else(|| its.harness.name().to_owned());
                near("settings", &its.name, agents)
            });
            profiles.collect()
        }
        Page::Projects => {
            let projects = state.real_projects();
            let projects = projects.map(|(_, its)| near("folder", &its.name, String::new()));
            projects.collect()
        }
        Page::Connectors => {
            let connectors = connectors::rows(index).into_iter();
            let connectors = connectors.map(|its| near("plug", &its.name, in_a_list(&its.way_in)));
            connectors.collect()
        }
        Page::Skills => {
            let skills = skills::sources(index).into_iter();
            let skills = skills.map(|its| {
                let icon = match its.origin {
                    skills::Origin::Repository(_) => "book-open",
                    skills::Origin::Connector(_) => "plug",
                };
                near(icon, &its.name, its.how_many())
            });
            skills.collect()
        }
    };
    let nothing_yet = match page {
        Page::Devices => "The computers your threads run on.",
        Page::Profiles => "The accounts your agents use.",
        Page::Projects => "The code your threads work on.",
        Page::Connectors => "What your agents may use, such as an issue tracker.",
        _ => "Instructions from your repositories, for every agent.",
    };
    match list.is_empty() {
        true => says(nothing_yet),
        false => Preview {
            near: list.into_iter().take(MOST_NAMES).collect(),
            ..Preview::default()
        },
    }
}

fn in_a_list(way_in: &WayIn) -> String {
    let short = way_in.in_a_list.map(str::to_owned);
    short.unwrap_or_else(|| way_in.words.clone())
}

#[cfg(test)]
mod tests;
