use crate::{
    find::{is_many, score},
    folders, project_name,
    search::Typed,
    skills,
    system::{System, device_icon},
    words,
};
use meh_link::api::{Index, Listed, family};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::{Doing, HeldBy, Later, Mark, PausedBy, Summary, Work},
};
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Pinned,
    Project(ProjectId),
    Chats,
}

impl Group {
    pub fn project(self) -> Option<ProjectId> {
        match self {
            Self::Project(project) => Some(project),
            Self::Pinned | Self::Chats => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadState"))]
#[serde(rename_all = "snake_case")]
pub enum State {
    NeedsYou,
    Failed,
    Unread,
    Working,
    Later,
    Quiet,
}

impl State {
    pub fn of(summary: &Summary) -> Self {
        match summary.mark() {
            Mark::NeedsYou => Self::NeedsYou,
            Mark::Running => Self::Working,
            Mark::Paused | Mark::Waiting => Self::Later,
            Mark::Failed if summary.is_unread() => Self::Failed,
            _ if summary.is_unread() => Self::Unread,
            Mark::Failed | Mark::Done | Mark::Idle => Self::Quiet,
        }
    }

    pub fn is_working(summary: &Summary) -> bool {
        let now = summary.now();
        now.is_working() || now.doing == Doing::Starting
    }

    pub fn is_for_you(self) -> bool {
        matches!(self, Self::NeedsYou | Self::Failed | Self::Unread)
    }

    fn shows_when_folded(self) -> bool {
        self.is_for_you() || self == Self::Working
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub group: Group,
    pub name: String,
    pub rows: Vec<Row>,
    pub is_folded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub thread: ThreadId,
    pub title: String,
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
    pub project: Option<String>,
    pub detail: String,
    pub background: Option<InBackground>,
    pub branches_go_on: Vec<bool>,
    pub can_fold: bool,
    pub is_folded: bool,
}

impl Row {
    pub fn depth(&self) -> usize {
        self.branches_go_on.len()
    }

    pub fn project_beside_title(&self) -> Option<&str> {
        let has_time = self.background.is_some_and(|it| it.since_ms.is_some());
        let has_room = self.detail.is_empty() && !has_time;
        self.project.as_deref().filter(|_| has_room)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InBackground {
    pub since_ms: Option<u64>,
}

impl InBackground {
    pub fn lasted(self, now: u64) -> Option<String> {
        let since = self.since_ms?;
        Some(words::lasted(now.saturating_sub(since)))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Showing {
    pub open: Option<ThreadId>,
    pub folded: BTreeSet<ProjectId>,
    pub folded_threads: BTreeSet<ThreadId>,
    pub unsent: BTreeSet<ThreadId>,
}

impl Showing {
    fn state(&self, thread: ThreadId, summary: &Summary) -> State {
        match State::of(summary) {
            State::NeedsYou => State::NeedsYou,
            _ if self.unsent.contains(&thread) => State::Failed,
            state => state,
        }
    }
}

pub fn sections(index: &Index, showing: &Showing) -> Vec<Section> {
    let families = families(index);
    let (mut pinned, mut pinned_in) = (vec![], BTreeSet::new());
    let mut by_project: BTreeMap<ProjectId, Vec<ThreadId>> = BTreeMap::new();
    let mut with_threads = BTreeSet::new();
    for &top in families.keys().rev() {
        let listed = &index.threads[&top];
        with_threads.insert(listed.project);
        if listed.summary.archived.is_some() && !showing.unsent.contains(&top) {
            continue;
        }
        if listed.summary.pinned {
            pinned.push(top);
            pinned_in.insert(listed.project);
            continue;
        }
        by_project.entry(listed.project).or_default().push(top);
    }

    let rows = |tops: Vec<ThreadId>| -> Vec<Row> {
        let family = |top| family_rows(index, showing, top, &families[&top]);
        tops.into_iter().flat_map(family).collect()
    };
    let mut sections = vec![];
    if !pinned.is_empty() {
        let mut rows = rows(pinned);
        let mut within = pinned_in.iter();
        let has_chats = within.any(|its| index.state.is_for_chats(*its));
        if index.state.real_projects().count() > 1 || has_chats {
            for row in rows.iter_mut().filter(|row| row.depth() == 0) {
                let project = index.threads[&row.thread].project;
                row.project = Some(project_name(index, project));
            }
        }
        sections.push(Section {
            group: Group::Pinned,
            name: "Pinned".into(),
            rows,
            is_folded: false,
        });
    }
    let shows_when_folded = |top: &ThreadId| {
        families[top].iter().chain([top]).any(|id| {
            let summary = &index.threads[id].summary;
            let is_listed = summary.archived.is_none() || showing.unsent.contains(id);
            let shows = is_listed && showing.state(*id, summary).shows_when_folded();
            shows || showing.open == Some(*id)
        })
    };
    let only_with_threads = is_many(index.state.real_projects().count());
    for (&project, shared) in index.state.real_projects() {
        let mut threads = by_project.remove(&project).unwrap_or_default();
        if threads.is_empty() && (only_with_threads || with_threads.contains(&project)) {
            continue;
        }
        let is_folded = showing.folded.contains(&project);
        if is_folded {
            threads.retain(shows_when_folded);
        }
        sections.push(Section {
            group: Group::Project(project),
            name: shared.name.clone(),
            is_folded,
            rows: rows(threads),
        });
    }
    let chats: Vec<_> = index.state.chats().collect();
    let theirs = chats.iter().filter_map(|id| by_project.remove(id));
    let mut threads: Vec<_> = theirs.flatten().collect();
    if threads.is_empty() {
        return sections;
    }
    threads.sort_unstable_by_key(|top| Reverse(*top));
    let is_folded = chats.iter().any(|id| showing.folded.contains(id));
    if is_folded {
        threads.retain(shows_when_folded);
    }
    sections.push(Section {
        group: Group::Chats,
        name: "Chats".to_owned(),
        is_folded,
        rows: rows(threads),
    });
    sections
}

fn in_background(index: &Index, listed: &Listed) -> Option<InBackground> {
    let summary = &listed.summary;
    let first = summary.background.first()?;
    let now = summary.now();
    let only_that = now.needs.is_none() && now.doing == Doing::Working(Work::Background);
    only_that.then(|| InBackground {
        since_ms: first.since_ms.filter(|_| is_online(index, listed)),
    })
}

fn families(index: &Index) -> BTreeMap<ThreadId, Vec<ThreadId>> {
    let mut families: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for (&thread, listed) in &index.threads {
        let mut top = thread;
        let mut parent = listed.summary.parent;
        for _ in 0..16 {
            let Some(next) = parent.filter(|id| index.threads.contains_key(id)) else {
                break;
            };
            top = next;
            parent = index.threads[&next].summary.parent;
        }
        let family = families.entry(top).or_default();
        if top != thread {
            family.push(thread);
        }
    }
    families
}

fn family_rows(index: &Index, showing: &Showing, top: ThreadId, below: &[ThreadId]) -> Vec<Row> {
    let is_going = |id: &ThreadId| {
        let summary = &index.threads[id].summary;
        let state = showing.state(*id, summary);
        let finished = state == State::Quiet && summary.mark() != Mark::Failed;
        !finished || showing.open == Some(*id)
    };
    let parent = |id: &ThreadId| index.threads.get(id)?.summary.parent;
    let folds_above = |id: ThreadId| {
        let above = std::iter::successors(parent(&id), parent).take(below.len());
        above.filter(|id| showing.folded_threads.contains(id))
    };
    let stays = |id: &ThreadId| {
        let state = showing.state(*id, &index.threads[id].summary);
        showing.open == Some(*id) || state.is_for_you()
    };
    let mut shown = BTreeSet::new();
    let mut folded = BTreeSet::new();
    for &going in below.iter().filter(|id| is_going(id)) {
        let folds: Vec<_> = folds_above(going).collect();
        let is_hidden = !folds.is_empty() && !stays(&going);
        folded.extend(folds);
        let mut next = (!is_hidden).then_some(going);
        while let Some(id) = next.filter(|id| *id != top && shown.insert(*id)) {
            next = parent(&id);
        }
    }
    let mut under: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for id in shown {
        under
            .entry(parent(&id).unwrap_or(top))
            .or_default()
            .push(id);
    }
    let mut rows = vec![];
    let mut next = vec![(top, vec![])];
    while let Some((thread, branches_go_on)) = next.pop() {
        let children = under.remove(&thread).unwrap_or_default();
        for (from_last, &child) in children.iter().rev().enumerate() {
            let its = [branches_go_on.as_slice(), &[from_last > 0]].concat();
            next.push((child, its));
        }
        let is_folded = folded.contains(&thread);
        rows.push(Row {
            branches_go_on,
            can_fold: !children.is_empty() || is_folded,
            is_folded,
            ..row(index, showing, thread)
        });
    }
    rows
}

fn row(index: &Index, showing: &Showing, thread: ThreadId) -> Row {
    let listed = &index.threads[&thread];
    let summary = &listed.summary;
    Row {
        thread,
        title: summary.title.clone(),
        state: showing.state(thread, summary),
        is_working: State::is_working(summary),
        says: match showing.unsent.contains(&thread) {
            true => "message not sent",
            false => says(summary),
        },
        project: None,
        detail: detail(index, listed),
        background: in_background(index, listed),
        branches_go_on: vec![],
        can_fold: false,
        is_folded: false,
    }
}

fn says(summary: &Summary) -> &'static str {
    let now = summary.now();
    match summary.mark() {
        Mark::NeedsYou if now.is_working() => "needs you, still running",
        Mark::NeedsYou => "needs you",
        Mark::Running => match now.doing {
            Doing::Starting => "about to start",
            Doing::Working(Work::Background) => "running in the background",
            _ => "running",
        },
        Mark::Paused => "paused",
        Mark::Failed if summary.is_unread() => "failed, unread",
        Mark::Failed => "failed",
        Mark::Waiting => match now.doing {
            Doing::Later(Later::Held(HeldBy::Update)) => "waiting for an update",
            Doing::Later(Later::Held(HeldBy::Limit)) => "in line",
            _ => "waiting",
        },
        _ if summary.is_unread() => "unread",
        Mark::Done => "merged",
        Mark::Idle => "",
    }
}

fn detail(index: &Index, listed: &Listed) -> String {
    let summary = &listed.summary;
    if summary.archived.is_some() {
        return "archived".into();
    }
    let held = match summary.now().doing {
        Doing::Later(Later::Held(by)) => Some(by),
        _ => None,
    };
    let goes_on_there = held.is_some() || State::of(summary) == State::Working;
    let info = index.workers.get(&listed.worker);
    if goes_on_there && info.is_some_and(|info| info.is_restarting) {
        return "updating".into();
    }
    if goes_on_there && !is_online(index, listed) {
        return "offline".into();
    }
    if let Some(pause) = summary.pause() {
        let at = words::clock(pause.until_ms);
        return match pause.why {
            _ if !pause.goes_on => "paused".into(),
            PausedBy::CutOff => "resuming".into(),
            PausedBy::Limit | PausedBy::LimitWithoutATime => at,
        };
    }
    if let Some(by) = held {
        return match by {
            HeldBy::Update => "after update",
            HeldBy::Limit => "in line",
        }
        .into();
    }
    if summary.mark() == Mark::Waiting {
        let first = summary.goes_on_at_ms();
        return first.map_or_else(|| "later".into(), words::clock);
    }
    summary
        .pr
        .as_ref()
        .map(|pr| format!("#{}", pr.number))
        .unwrap_or_default()
}

pub fn is_online(index: &Index, listed: &Listed) -> bool {
    index
        .workers
        .get(&listed.worker)
        .is_some_and(|worker| worker.online)
}

pub fn waiting(index: &Index) -> Vec<ThreadId> {
    let since = |summary: &Summary| {
        summary
            .waiting_since_ms
            .filter(|_| summary.now().needs.is_some())
    };
    let mut waiting: Vec<_> = index
        .threads
        .iter()
        .filter_map(|(&id, listed)| Some((since(&listed.summary)?, id)))
        .collect();
    waiting.sort();
    waiting.into_iter().map(|(_, id)| id).collect()
}

pub fn unread(index: &Index) -> Vec<ThreadId> {
    let is_unread = |summary: &Summary| summary.archived.is_none() && summary.is_unread();
    let threads = index.threads.iter();
    let mut unread: Vec<_> = threads
        .filter(|(_, listed)| is_unread(&listed.summary))
        .map(|(&id, listed)| (listed.summary.last_active_ms, id))
        .collect();
    unread.sort();
    unread.into_iter().map(|(_, id)| id).collect()
}

pub fn need_you(index: &Index, besides: Option<ThreadId>) -> Option<String> {
    let waiting = waiting(index);
    let others = waiting.iter().filter(|it| Some(**it) != besides).count();
    let more = if others < waiting.len() { " more" } else { "" };
    match others {
        0 => None,
        1 => Some(format!("1{more} needs you")),
        _ => Some(format!("{others}{more} need you")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Archive {
    pub name: String,
    pub threads: Vec<Gone>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gone {
    pub thread: ThreadId,
    pub title: String,
    pub pr: Option<u64>,
    pub since_ms: u64,
    pub kept: Option<String>,
}

pub fn archived(index: &Index, typed: &str) -> Vec<Archive> {
    let mut by_project: BTreeMap<ProjectId, Vec<Gone>> = BTreeMap::new();
    for top in families(index).into_keys() {
        let listed = &index.threads[&top];
        let summary = &listed.summary;
        if summary.archived.is_none() {
            continue;
        }
        let found = Found {
            place: Place::Thread(top),
            title: summary.title.clone(),
            detail: project_name(index, listed.project),
        };
        if score(typed, &found.title, &found.detail).is_some() {
            by_project.entry(listed.project).or_default().push(Gone {
                thread: top,
                title: found.title,
                pr: summary.pr.as_ref().map(|pr| pr.number),
                since_ms: summary.archived_at_ms.unwrap_or(summary.last_active_ms),
                kept: folders::why_kept(index, &folders::kept(index, top)),
            });
        }
    }
    let mut archives: Vec<_> = by_project
        .into_iter()
        .map(|(project, mut threads)| {
            threads.sort_by_key(|gone| Reverse(gone.since_ms));
            Archive {
                name: project_name(index, project),
                threads,
            }
        })
        .collect();
    archives.sort_by_key(|archive| Reverse(archive.threads[0].since_ms));
    archives
}

pub fn is_archived(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| listed.summary.archived.is_some())
}

pub fn project_left(index: &Index, open: ThreadId, away: ThreadId) -> Option<ProjectId> {
    let goes_too = open == away || family(&index.threads, away).contains(&open);
    let listed = index.threads.get(&open).filter(|_| goes_too)?;
    Some(listed.project)
}

pub fn archiving_stops(index: &Index, thread: ThreadId) -> Option<String> {
    let stops = |id: &ThreadId| {
        let listed = index.threads.get(id);
        listed.is_some_and(|listed| listed.summary.now().is_working_or_about_to())
    };
    let below = family(&index.threads, thread);
    let below = below.iter().filter(|id| stops(id)).count() as u64;
    let subthreads = words::count(below, "subthread");
    let are = if below == 1 { "is" } else { "are" };
    let its = index.threads.get(&thread);
    let starts = its.is_some_and(|listed| !listed.summary.now().is_running());
    match (stops(&thread), below) {
        (false, 0) => None,
        (true, 0) if starts => Some("It's about to start.".into()),
        (true, 0) => Some("It's running.".into()),
        (true, _) if starts => Some(format!(
            "It's about to start, and {subthreads} {are} running."
        )),
        (true, _) => Some(format!("It's running, and so {are} {subthreads}.")),
        (false, _) => Some(format!("{subthreads} {are} running.")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub place: Place,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Thread(ThreadId),
    Project(ProjectId),
    NewThread,
    NewChat,
    Archived,
    Notifications,
    AddProject,
    NewProject,
    AddComputer,
    Keys,
    Settings(Page),
    Profile(ProfileId),
    Connector(ConnectorId),
    Skills(skills::Id),
    Device(DeviceId),
    ProjectSettings(ProjectId),
}

impl Place {
    pub fn icon(self, index: &Index) -> Option<&'static str> {
        Some(match self {
            Self::Thread(_) => return None,
            Self::Project(_) => "folder",
            Self::NewThread => "square-pen",
            Self::NewChat => "message-circle",
            Self::Archived => "archive",
            Self::Notifications => "bell",
            Self::AddProject => "folder-plus",
            Self::NewProject => "plus",
            Self::AddComputer => "server",
            Self::Keys => "keyboard",
            Self::Connector(_) => "plug",
            Self::Skills(_) => "book-open",
            Self::Device(id) => device_icon(index, id, System::of(index, id)),
            Self::Settings(_) | Self::Profile(_) | Self::ProjectSettings(_) => "settings",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Devices,
    Profiles,
    Projects,
    Connectors,
    Skills,
    Extensions,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Devices,
        Self::Profiles,
        Self::Projects,
        Self::Connectors,
        Self::Skills,
        Self::Extensions,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Devices => "Devices",
            Self::Profiles => "Profiles",
            Self::Projects => "Projects",
            Self::Connectors => "Connectors",
            Self::Skills => "Skills",
            Self::Extensions => "Extensions",
        }
    }
}

pub fn jump(index: &Index, typed: &str, now: u64) -> Vec<Found> {
    const MOST: usize = 50;
    let read = Typed::read(index, typed);
    let mut all: Vec<(u64, Found)> = vec![];
    for (&id, listed) in &index.threads {
        let summary = &listed.summary;
        let project = project_name(index, listed.project);
        let detail = match summary.archived {
            Some(_) => format!("{project}, archived"),
            None => format!("{project}, {}", words::ago(summary.last_active_ms, now)),
        };
        let found = Found {
            place: Place::Thread(id),
            title: summary.title.clone(),
            detail,
        };
        all.push((
            summary.last_active_ms / if summary.archived.is_some() { 1000 } else { 1 },
            found,
        ));
    }
    let mut add = |place, title: String, detail: &str| {
        all.push((
            0,
            Found {
                place,
                title,
                detail: detail.into(),
            },
        ));
    };
    if index.state.chats().next().is_some() {
        add(Place::NewChat, "New chat".into(), "");
    }
    for (&id, project) in index.state.real_projects() {
        add(
            Place::Project(id),
            format!("New thread in {}", project.name),
            "",
        );
        add(
            Place::ProjectSettings(id),
            format!("{} settings", project.name),
            "",
        );
    }
    add(Place::NewThread, "New thread".into(), "");
    add(Place::Archived, "Archived threads".into(), "");
    add(Place::Notifications, "Notifications".into(), "");
    add(Place::AddProject, "Add a project".into(), "");
    add(Place::NewProject, "New project".into(), "");
    add(Place::AddComputer, "Add a device".into(), "");
    add(Place::Keys, "Keyboard shortcuts".into(), "");
    for &id in index.workers.keys() {
        if let Some(device) = index.state.devices.get(&id) {
            add(Place::Device(id), device.name.clone(), "Device");
        }
    }
    for (&id, connector) in &index.state.connectors {
        add(Place::Connector(id), connector.name.clone(), "Connector");
    }
    for it in skills::repositories(index) {
        add(Place::Skills(it.id), it.name, "Skills");
    }
    for (&id, profile) in &index.state.profiles {
        let detail = "Profile, limits and usage";
        add(Place::Profile(id), profile.name.clone(), detail);
    }
    for page in Page::ALL {
        add(
            Place::Settings(page),
            format!("{} settings", page.name()),
            "",
        );
    }

    let mut matches: Vec<_> = all
        .into_iter()
        .filter(|(_, found)| read.can_list(index, found.place))
        .filter_map(|(recent, found)| {
            Some((
                score(&read.words, &found.title, &found.detail)?,
                recent,
                found,
            ))
        })
        .collect();
    matches.sort_by_key(|found| std::cmp::Reverse((found.0, found.1)));
    matches
        .into_iter()
        .map(|(_, _, found)| found)
        .take(MOST)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::{api::WorkerInfo, shared::Project};
    use meh_proto::{
        event::{
            Archived, BackgroundTask, Checks, Event, EventKind, ModelChoice, PrState, PullRequest,
            WakeUp,
        },
        id::{DeviceId, ProfileId, QuestionId},
    };
    use meh_testing::Pretend as _;

    pub fn summary(title: &str) -> Summary {
        let created = EventKind::Created {
            title: title.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
        };
        let created = Event {
            seq: 1,
            at_ms: 0,
            kind: created,
        };
        Summary::start(&created).unwrap()
    }

    pub struct Bench {
        pub index: Index,
        pub worker: DeviceId,
        pub project: ProjectId,
        next: u64,
    }

    impl Bench {
        pub fn new() -> Self {
            let (worker, project) = (DeviceId::made_at(1), ProjectId::made_at(1));
            let mut index = Index::default();
            index.workers.insert(
                worker,
                WorkerInfo {
                    online: true,
                    ..WorkerInfo::default()
                },
            );
            let shared = Project {
                name: "api-server".into(),
                ..Project::default()
            };
            index.state.projects.insert(project, shared);
            Self {
                index,
                worker,
                project,
                next: 1,
            }
        }

        pub fn another_project(&mut self, name: &str) -> ProjectId {
            self.next += 1;
            let id = ProjectId::made_at(self.next);
            let shared = Project {
                name: name.into(),
                ..Project::default()
            };
            self.index.state.projects.insert(id, shared);
            id
        }

        pub fn chats_in(&mut self, group: Option<&str>) -> ProjectId {
            let id = self.another_project("Chats");
            let its = self.index.state.projects.get_mut(&id).unwrap();
            (its.is_for_chats, its.group) = (true, group.map(str::to_owned));
            id
        }

        pub fn chat(&mut self, chats: ProjectId, title: &str) -> ThreadId {
            let id = self.thread(title, |_| {});
            self.index.threads.get_mut(&id).unwrap().project = chats;
            id
        }

        pub fn thread(&mut self, title: &str, change: impl FnOnce(&mut Summary)) -> ThreadId {
            self.next += 1;
            let id = ThreadId::made_at(self.next);
            let mut summary = summary(title);
            change(&mut summary);
            let listed = Listed {
                worker: self.worker,
                project: self.project,
                summary,
            };
            self.index.threads.insert(id, listed);
            id
        }
    }

    #[test]
    fn a_thread_with_a_message_that_wasnt_sent_stands_out_even_archived() {
        let mut bench = Bench::new();
        let quiet = bench.thread("Fix the race", |_| {});
        let archived = bench.thread("Fix the login", |summary| {
            summary.archived = Some(Archived::Merged);
        });
        let mut showing = Showing::default();
        let rows = |showing: &Showing| sections(&bench.index, showing).remove(0).rows;
        assert_eq!(rows(&showing).len(), 1);
        showing.unsent = BTreeSet::from([quiet, archived]);
        for row in rows(&showing) {
            assert_eq!((row.state, row.says), (State::Failed, "message not sent"));
        }
        assert_eq!(rows(&showing).len(), 2);
    }

    #[test]
    fn only_putting_away_the_open_thread_or_one_above_it_leaves_it() {
        let mut bench = Bench::new();
        let above = bench.thread("Fix the race", |_| {});
        let open = bench.thread("Write the test", |s| s.parent = Some(above));
        let below = bench.thread("Find the file", |s| s.parent = Some(open));
        let other = bench.thread("Bump the version", |_| {});
        let left = |away| project_left(&bench.index, open, away);
        assert_eq!(left(open), Some(bench.project));
        assert_eq!(left(above), Some(bench.project));
        assert_eq!(left(below), None);
        assert_eq!(left(other), None);
    }

    fn lines(sections: &[Section]) -> Vec<String> {
        let mut lines = vec![];
        for section in sections {
            let folded = if section.is_folded { " (folded)" } else { "" };
            lines.push(format!("{}{folded}", section.name));
            for row in &section.rows {
                let indent = "  ".repeat(row.depth() + 1);
                lines.push(
                    format!("{indent}{} {}", row.title, row.detail)
                        .trim_end()
                        .to_owned(),
                );
                let project = row.project.as_ref();
                lines.extend(project.map(|project| format!("{indent}  in {project}")));
            }
        }
        lines
    }

    fn pr(number: u64) -> PullRequest {
        let (state, checks) = (PrState::Open, Checks::Passing);
        PullRequest {
            number,
            url: String::new(),
            state,
            checks,
            changes_requested: false,
        }
    }

    #[test]
    fn threads_are_listed_under_projects() {
        let mut bench = Bench::new();
        bench.thread("Retry on 502s", |s| s.pr = Some(pr(479)));
        bench.thread("Bump sqlx", |s| s.question = Some(QuestionId::made_at(1)));
        bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        let top = bench.thread("Fix race", |s| s.pr = Some(pr(482)));
        bench.thread("Write test", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        bench.thread("Find callers", |s| s.parent = Some(top));
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(
            lines(&sections),
            [
                "api-server",
                "  Fix race #482",
                "    Write test",
                "  Bump sqlx",
                "  Retry on 502s #479",
            ],
        );
    }

    #[test]
    fn chats_of_every_group_are_one_section_below_projects_once_there_are_some() {
        let mut bench = Bench::new();
        let (own, work) = (bench.chats_in(None), bench.chats_in(Some("Work")));
        bench.thread("Fix race", |_| {});
        let listed = |bench: &Bench, showing: &Showing| lines(&sections(&bench.index, showing));
        let mut showing = Showing::default();
        assert_eq!(listed(&bench, &showing), ["api-server", "  Fix race"]);

        bench.chat(own, "Compare phones");
        let trip = bench.chat(work, "Plan a trip");
        let all = [
            "api-server",
            "  Fix race",
            "Chats",
            "  Plan a trip",
            "  Compare phones",
        ];
        assert_eq!(listed(&bench, &showing), all);
        showing.folded = [own].into();
        assert_eq!(
            listed(&bench, &showing),
            ["api-server", "  Fix race", "Chats (folded)"]
        );

        showing.folded.clear();
        let trip = bench.index.threads.get_mut(&trip).unwrap();
        trip.summary.pinned = true;
        let pinned = ["Pinned", "  Plan a trip", "    in Chats"];
        assert_eq!(listed(&bench, &showing)[..3], pinned);
    }

    #[test]
    fn what_needs_you_says_whether_its_still_running() {
        let mut bench = Bench::new();
        let asks = |s: &mut Summary| s.question = Some(QuestionId::made_at(1));
        bench.thread("Over", asks);
        bench.thread("Works on", |s| {
            asks(s);
            s.pretend("running", true);
        });
        bench.thread("Held up", |s| {
            asks(s);
            s.pretend("running", true);
            s.pretend("blocked", true);
        });
        bench.thread("About to start", |s| s.pretend("due", true));
        let sections = sections(&bench.index, &Showing::default());
        let row = |title: &str| {
            let row = sections[0].rows.iter().find(|row| row.title == title);
            row.map(|row| (row.state, row.is_working, row.says))
                .unwrap()
        };
        assert_eq!(row("Over"), (State::NeedsYou, false, "needs you"));
        let still = "needs you, still running";
        assert_eq!(row("Works on"), (State::NeedsYou, true, still));
        assert_eq!(row("Held up"), (State::NeedsYou, false, "needs you"));
        assert_eq!(
            row("About to start"),
            (State::Working, true, "about to start")
        );
    }

    #[test]
    fn archiving_asks_only_when_it_would_stop_something() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        assert_eq!(archiving_stops(&bench.index, top), None);
        let starting = bench.thread("About to start", |s| s.pretend("due", true));
        let asks = archiving_stops(&bench.index, starting);
        assert_eq!(asks.unwrap(), "It's about to start.");
        bench.thread("Below it", |s| {
            s.parent = Some(starting);
            s.pretend("running", true);
        });
        let asks = archiving_stops(&bench.index, starting).unwrap();
        assert_eq!(asks, "It's about to start, and 1 subthread is running.");

        let child = bench.thread("Child", |s| s.parent = Some(top));
        bench.thread("Grandchild", |s| {
            s.parent = Some(child);
            s.pretend("running", true);
        });
        bench.thread("Another", |s| s.pretend("running", true));
        let stops = |bench: &Bench| archiving_stops(&bench.index, top).unwrap();
        assert_eq!(stops(&bench), "1 subthread is running.");

        let mut change = |thread, change: fn(&mut Summary)| {
            change(&mut bench.index.threads.get_mut(&thread).unwrap().summary);
        };
        change(top, |s| {
            s.background = vec![BackgroundTask {
                id: "b1".into(),
                subject: "Run the tests".into(),
                since_ms: None,
            }]
        });
        assert_eq!(stops(&bench), "It's running, and so is 1 subthread.");
        bench
            .index
            .threads
            .get_mut(&child)
            .unwrap()
            .summary
            .pretend("running", true);
        assert_eq!(stops(&bench), "It's running, and so are 2 subthreads.");
    }

    #[test]
    fn a_finished_subthread_shows_only_while_its_open() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| s.parent = Some(top));
        let mut showing = Showing::default();
        let titles = |showing: &Showing| lines(&sections(&bench.index, showing));
        assert_eq!(titles(&showing), ["api-server", "  Top"]);
        showing.open = Some(child);
        assert_eq!(titles(&showing), ["api-server", "  Top", "    Child"]);
    }

    #[test]
    fn a_subthread_is_under_the_thread_that_started_it() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let under = |parent| {
            move |s: &mut Summary| {
                s.parent = Some(parent);
                s.pretend("running", true);
            }
        };
        let first = bench.thread("First", under(top));
        let last = bench.thread("Last", under(top));
        bench.thread("Under last", under(last));
        bench.thread("Under first", under(first));
        bench.thread("Also under first", under(first));
        bench.thread("Finished", |s| s.parent = Some(top));
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(
            lines(&sections),
            [
                "api-server",
                "  Top",
                "    First",
                "      Under first",
                "      Also under first",
                "    Last",
                "      Under last",
            ],
        );
        let rows = sections[0].rows.iter();
        let branches: Vec<_> = rows.map(|row| row.branches_go_on.as_slice()).collect();
        assert_eq!(
            branches,
            [
                &[][..],
                &[true],
                &[true, true],
                &[true, false],
                &[false],
                &[false, false],
            ],
        );
    }

    #[test]
    fn a_finished_subthread_stays_while_one_it_started_goes_on() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| s.parent = Some(top));
        let below = bench.thread("Grandchild", |s| {
            s.parent = Some(child);
            s.pretend("running", true);
        });
        let titles = |bench: &Bench| lines(&sections(&bench.index, &Showing::default()));
        assert_eq!(
            titles(&bench),
            ["api-server", "  Top", "    Child", "      Grandchild"]
        );
        let summary = &mut bench.index.threads.get_mut(&below).unwrap().summary;
        summary.pretend("running", false);
        assert_eq!(titles(&bench), ["api-server", "  Top"]);
    }

    #[test]
    fn folding_a_thread_hides_its_subthreads_but_not_what_needs_you_or_is_open() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let under = |parent| {
            move |s: &mut Summary| {
                s.parent = Some(parent);
                s.pretend("running", true);
            }
        };
        let child = bench.thread("Child", under(top));
        let below = bench.thread("Grandchild", under(child));
        bench.thread("Beside", under(top));
        let other = bench.thread("Other", |_| {});
        bench.thread("Under other", under(other));
        let shown = |bench: &Bench, open, folded: &[ThreadId]| {
            let showing = Showing {
                open: Some(open),
                folded_threads: folded.iter().copied().collect(),
                ..Showing::default()
            };
            let rows = sections(&bench.index, &showing).remove(0).rows;
            let row = |row: Row| {
                assert!(row.can_fold || !row.is_folded);
                let folded = if row.is_folded { " (folded)" } else { "" };
                format!("{}{}{folded}", "  ".repeat(row.depth()), row.title)
            };
            rows.into_iter().map(row).collect::<Vec<_>>()
        };
        let others = ["Other", "  Under other"];
        let with_others = |rows: &[&'static str]| [&others, rows].concat();
        assert_eq!(
            shown(&bench, top, &[top]),
            with_others(&["Top (folded)"]),
            "all below it goes"
        );
        assert_eq!(
            shown(&bench, child, &[child]),
            with_others(&["Top", "  Child (folded)", "  Beside"]),
            "a subthread folds too"
        );
        assert_eq!(
            shown(&bench, below, &[top]),
            with_others(&["Top (folded)", "  Child", "    Grandchild"]),
            "not what you're reading"
        );
        let summary = &mut bench.index.threads.get_mut(&below).unwrap().summary;
        summary.question = Some(QuestionId::made_at(1));
        assert_eq!(
            shown(&bench, other, &[top]),
            with_others(&["Top (folded)", "  Child", "    Grandchild"]),
            "nor what needs you"
        );
        for listed in bench.index.threads.values_mut() {
            listed.summary.pretend("running", false);
            listed.summary.question = None;
        }
        assert_eq!(
            shown(&bench, top, &[top]),
            ["Other", "Top"],
            "with nothing under it, there's nothing to unfold"
        );
    }

    #[test]
    fn a_project_shows_until_all_it_has_is_archived() {
        let mut bench = Bench::new();
        let quiet = bench.another_project("quiet");
        bench.another_project("new");
        bench.thread("Fix race", |_| {});
        let old = bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        bench.index.threads.get_mut(&old).unwrap().project = quiet;
        let mut showing = Showing::default();
        let expected = ["api-server", "  Fix race", "new"];
        assert_eq!(lines(&sections(&bench.index, &showing)), expected);
        showing.open = Some(old);
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
            expected,
            "reading one doesn't bring it back"
        );
    }

    #[test]
    fn with_many_projects_only_those_with_threads_show() {
        let mut bench = Bench::new();
        bench.thread("Fix race", |_| {});
        for at in 2..=8 {
            bench.another_project(&format!("new-{at}"));
        }
        let shown = |bench: &Bench| sections(&bench.index, &Showing::default()).len();
        assert_eq!(shown(&bench), 8);
        bench.another_project("one more");
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(lines(&sections), ["api-server", "  Fix race"]);
    }

    #[test]
    fn folding_a_project_hides_only_what_is_quiet() {
        let mut bench = Bench::new();
        let quiet = bench.thread("Quiet", |_| {});
        bench.thread("Merged", |s| s.pr = Some(pr(9)));
        bench.thread("Working", |s| s.pretend("running", true));
        let mut showing = Showing {
            folded: [bench.project].into(),
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
            ["api-server (folded)", "  Working"]
        );
        showing.open = Some(quiet);
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
            ["api-server (folded)", "  Working", "  Quiet"],
            "nor what you're reading"
        );
    }

    #[test]
    fn pinned_threads_come_first_and_stay_put() {
        let mut bench = Bench::new();
        bench.thread("Hunt", |s| {
            s.pinned = true;
            s.pretend("failed", true);
        });
        bench.thread("Notes", |s| (s.pinned, s.pr) = (true, Some(pr(7))));
        bench.thread("Other", |_| {});
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["Pinned", "  Notes #7", "  Hunt", "api-server", "  Other"],
            "with one project there's nothing to tell apart"
        );
        bench.another_project("web-app");
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            [
                "Pinned",
                "  Notes #7",
                "    in api-server",
                "  Hunt",
                "    in api-server",
                "api-server",
                "  Other",
                "web-app"
            ]
        );
    }

    #[test]
    fn a_pinned_thread_names_its_project_unless_it_has_more_to_say() {
        let mut bench = Bench::new();
        bench.another_project("web-app");
        bench.thread("Tests", |s| {
            s.pinned = true;
            s.background = vec![BackgroundTask {
                id: "1".into(),
                subject: "Tests".into(),
                since_ms: Some(1),
            }];
        });
        bench.thread("Notes", |s| (s.pinned, s.pr) = (true, Some(pr(7))));
        bench.thread("Hunt", |s| s.pinned = true);
        let pinned = sections(&bench.index, &Showing::default()).remove(0);
        let beside: Vec<_> = pinned
            .rows
            .iter()
            .map(|row| (row.title.as_str(), row.project_beside_title()))
            .collect();
        assert_eq!(
            beside,
            [
                ("Hunt", Some("api-server")),
                ("Notes", None),
                ("Tests", None)
            ]
        );
    }

    #[test]
    fn the_archive_has_what_was_archived_last_on_top() {
        let mut bench = Bench::new();
        let other = bench.another_project("web-app");
        let archived_at = |at| {
            move |s: &mut Summary| {
                (s.archived, s.archived_at_ms) = (Some(Archived::Merged), Some(at));
            }
        };
        bench.thread("Fix race", archived_at(10));
        bench.thread("Bump sqlx", archived_at(20));
        bench.thread("Still here", |_| {});
        let last = bench.thread("Dark mode", archived_at(30));
        bench.index.threads.get_mut(&last).unwrap().project = other;
        let found = |typed: &str| -> Vec<(String, Vec<String>)> {
            let title = |gone: Gone| gone.title;
            archived(&bench.index, typed)
                .into_iter()
                .map(|it| (it.name, it.threads.into_iter().map(title).collect()))
                .collect()
        };
        let web = ("web-app".to_owned(), vec!["Dark mode".to_owned()]);
        let api = |titles: &[&str]| {
            let titles = titles.iter().map(|&title| title.to_owned()).collect();
            ("api-server".to_owned(), titles)
        };
        assert_eq!(found(""), [web.clone(), api(&["Bump sqlx", "Fix race"])]);
        assert_eq!(found("race"), [api(&["Fix race"])]);
        assert_eq!(found("Web"), [web], "a project's name finds all of it");
        assert_eq!(found("zebra"), []);
    }

    #[test]
    fn a_thread_without_its_parent_still_shows() {
        let mut bench = Bench::new();
        bench.thread("Orphan", |s| s.parent = Some(ThreadId::made_at(999)));
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Orphan"]
        );
    }

    #[test]
    fn running_on_a_lost_computer_says_so() {
        let mut bench = Bench::new();
        bench.thread("Working", |s| s.pretend("running", true));
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Working offline",]
        );
    }

    #[test]
    fn in_a_project_the_newest_is_first_whatever_it_does() {
        let mut bench = Bench::new();
        let other = bench.another_project("web-app");
        let ask = |at| {
            move |s: &mut Summary| {
                (s.question, s.waiting_since_ms) = (Some(QuestionId::made_at(1)), Some(at));
            }
        };
        bench.thread("Early", ask(10));
        bench.thread("Late", ask(20));
        bench.thread("Testing", |s| {
            s.background = vec![BackgroundTask {
                id: "b1".into(),
                subject: "Run the tests".into(),
                since_ms: None,
            }];
        });
        bench.thread("Talking", |s| {
            s.pretend("running", true);
        });
        bench.thread("Answered", |s| s.unread = Some(2));
        bench.thread("Red", |s| {
            let checks = Checks::Failing;
            s.pr = Some(PullRequest { checks, ..pr(91) });
            s.unread = Some(2);
        });
        bench.thread("Seen", |s| s.pretend("failed", true));
        let elsewhere = bench.thread("Elsewhere", ask(5));
        bench.index.threads.get_mut(&elsewhere).unwrap().project = other;
        bench.thread("Quiet", |_| {});
        bench.thread("Gone", |s| {
            s.pretend("failed", true);
            s.archived = Some(Archived::ByHand);
        });
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            [
                "api-server",
                "  Quiet",
                "  Seen",
                "  Red #91",
                "  Answered",
                "  Talking",
                "  Testing",
                "  Late",
                "  Early",
                "web-app",
                "  Elsewhere",
            ]
        );
    }

    #[test]
    fn a_row_says_how_long_something_has_run_in_the_background() {
        let mut bench = Bench::new();
        let tests = BackgroundTask {
            id: "b1".into(),
            subject: "Run the tests".into(),
            since_ms: Some(60_000),
        };
        let left = bench.thread("Left", |s| s.background = vec![tests.clone()]);
        let beside = bench.thread("Beside", |s| {
            s.pretend("running", true);
            s.background = vec![tests.clone()];
        });
        let asks = bench.thread("Asks", |s| {
            s.question = Some(QuestionId::made_at(1));
            s.background = vec![tests.clone()];
        });
        let behind = |index: &Index, id| row(index, &Showing::default(), id).background;
        let left_running = behind(&bench.index, left).unwrap();
        assert_eq!(left_running.lasted(17 * 60_000).unwrap(), "16m");
        assert_eq!(left_running.lasted(0).unwrap(), "<1m", "clocks can differ");
        assert_eq!(behind(&bench.index, beside), None, "the agent works too");
        assert_eq!(behind(&bench.index, asks), None, "it needs you first");
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        let lost = behind(&bench.index, left).unwrap();
        assert_eq!(lost.since_ms, None, "nobody knows whether it still runs");
    }

    #[test]
    fn a_subthread_that_needs_you_leaves_its_family_in_place() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Other", |_| {});
        bench.thread("Child", |s| {
            (s.parent, s.question) = (Some(top), Some(QuestionId::made_at(1)));
        });
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Other", "  Top", "    Child"]
        );
    }

    #[test]
    fn a_thread_stays_put_through_a_turn() {
        let mut bench = Bench::new();
        bench.thread("Older", |_| {});
        let turn = bench.thread("Turn", |_| {});
        bench.thread("Newer", |_| {});
        let changes: [fn(&mut Summary); 5] = [
            |s| s.pretend("running", true),
            |s| s.question = Some(QuestionId::made_at(1)),
            |s| {
                s.pretend("running", false);
                (s.question, s.unread) = (None, Some(1));
            },
            |s| s.pretend("failed", true),
            |s| s.unread = None,
        ];
        for change in changes {
            change(&mut bench.index.threads.get_mut(&turn).unwrap().summary);
            assert_eq!(
                lines(&sections(&bench.index, &Showing::default())),
                ["api-server", "  Newer", "  Turn", "  Older"]
            );
        }
    }

    #[test]
    fn a_mark_says_whose_turn_it_is() {
        let state = |change: fn(&mut Summary)| {
            let mut summary = summary("t");
            change(&mut summary);
            State::of(&summary)
        };
        let unread = |s: &mut Summary| s.unread = Some(1);
        assert_eq!(state(|_| {}), State::Quiet);
        assert_eq!(state(unread), State::Unread);
        assert_eq!(
            state(|s| s.pretend("failed", true)),
            State::Quiet,
            "you know"
        );
        let failed = |s: &mut Summary| {
            s.pretend("failed", true);
            s.unread = Some(1);
        };
        assert_eq!(state(failed), State::Failed);
        let goes_on = |s: &mut Summary| {
            s.pretend("running", true);
            s.unread = Some(1);
        };
        assert_eq!(state(goes_on), State::Working, "there's more to come");
        assert_eq!(state(|s| s.pretend("paused_until_ms", 1)), State::Later);
        assert_eq!(
            state(|s| s.pretend("due", true)),
            State::Working,
            "it's starting"
        );
    }

    #[test]
    fn a_thread_that_goes_on_by_itself_says_when_if_that_is_known() {
        let mut bench = Bench::new();
        let mut says = |at_ms| {
            let thread = bench.thread("t", |s| {
                s.wake_ups = vec![WakeUp {
                    id: "c".into(),
                    text: String::new(),
                    at_ms,
                }];
            });
            let listed = &bench.index.threads[&thread];
            (
                says(&listed.summary),
                State::of(&listed.summary),
                detail(&bench.index, listed),
            )
        };
        assert_eq!(says(Some(9)), ("waiting", State::Later, words::clock(9)));
        assert_eq!(says(None), ("waiting", State::Later, "later".into()));
    }

    #[test]
    fn a_thread_that_cant_start_yet_waits_and_says_for_what() {
        let mut bench = Bench::new();
        let mut shown = |held, online, is_restarting| {
            let info = bench.index.workers.entry(bench.worker).or_default();
            (info.online, info.is_restarting) = (online, is_restarting);
            let thread = bench.thread("t", |s| {
                s.pretend("due", true);
                s.pretend("held", held);
            });
            let listed = &bench.index.threads[&thread];
            let state = State::of(&listed.summary);
            assert!(!State::is_working(&listed.summary), "nothing flashes");
            (state, detail(&bench.index, listed))
        };
        let later = |detail: &str| (State::Later, detail.to_owned());
        let (update, limit) = (HeldBy::Update, HeldBy::Limit);
        assert_eq!(shown(update, true, false), later("after update"));
        assert_eq!(shown(update, true, true), later("updating"));
        assert_eq!(shown(update, false, true), later("updating"));
        assert_eq!(shown(update, false, false), later("offline"));
        assert_eq!(shown(limit, true, false), later("in line"));
    }

    #[test]
    fn a_subthread_that_hasnt_started_isnt_finished() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Child", |s| {
            s.parent = Some(top);
            s.pretend("due", true);
        });
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(lines(&sections), ["api-server", "  Top", "    Child"]);
    }

    #[test]
    fn whoever_waited_longest_is_first() {
        let mut bench = Bench::new();
        let ask = |at| {
            move |s: &mut Summary| {
                (s.question, s.waiting_since_ms) = (Some(QuestionId::made_at(1)), Some(at))
            }
        };
        let late = bench.thread("late", ask(20));
        let early = bench.thread("early", ask(10));
        assert_eq!(waiting(&bench.index), [early, late]);
        let say = |besides| need_you(&bench.index, besides);
        assert_eq!(say(None).unwrap(), "2 need you");
        assert_eq!(say(Some(late)).unwrap(), "1 more needs you");
        bench.index.threads.remove(&early);
        let say = |besides| need_you(&bench.index, besides);
        assert_eq!(say(None).unwrap(), "1 needs you");
        assert_eq!(say(Some(late)), None);
    }

    #[test]
    fn jump_finds_threads_projects_and_settings() {
        let mut bench = Bench::new();
        let race = bench.thread("Fix token refresh race", |s| s.last_active_ms = 5);
        bench.thread("Refactor", |s| s.last_active_ms = 9);
        let places = |typed: &str| -> Vec<Place> {
            jump(&bench.index, typed, 10)
                .into_iter()
                .map(|found| found.place)
                .collect()
        };
        assert_eq!(places("race tok"), [Place::Thread(race)]);
        assert_eq!(places("devices")[0], Place::Settings(Page::Devices));
        assert_eq!(
            places("api-server settings")[0],
            Place::ProjectSettings(bench.project)
        );
        assert_eq!(places("usage"), []);
        assert_eq!(places("zebra"), []);
        assert_eq!(places("in:api race"), [Place::Thread(race)]);
        assert_eq!(
            jump(&bench.index, "", 10)[0].title,
            "Refactor",
            "most recent first"
        );
    }
}
