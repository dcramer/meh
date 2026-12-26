use crate::{
    project_elsewhere, project_name,
    pull_request::Together,
    system::{System, device_icon},
    words,
};
use meh_link::{
    api::{Index, Listed, ancestors, family},
    shared::SourceMark,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::{Does, State, Status, Went},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    iter::once,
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

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub group: Group,
    pub name: String,
    pub rows: Vec<Row>,
    pub is_folded: bool,
    pub hides: Option<Hidden>,
}

impl Section {
    fn new(group: Group, name: String, rows: Vec<Row>) -> Self {
        Self {
            group,
            name,
            rows: joined(rows),
            is_folded: false,
            hides: None,
        }
    }

    fn folded(mut self, open: Option<ThreadId>) -> Self {
        let mut kept_depth = None;
        let (mut kept, mut hidden) = (vec![], vec![]);
        for row in self.rows.into_iter().rev() {
            let depth = row.depth;
            if open != Some(row.thread) && kept_depth != Some(depth + 1) {
                hidden.push(row);
                continue;
            }
            kept_depth = Some(depth);
            kept.push(row);
        }
        kept.reverse();
        self.rows = joined(kept);
        self.is_folded = true;
        self.hides = Hidden::most_urgent(&hidden);
        self
    }
}

fn joined(mut rows: Vec<Row>) -> Vec<Row> {
    let below = rows.iter().skip(1).map(|row| !row.is_top());
    let below: Vec<_> = below.chain([false]).collect();
    for (row, goes_on) in rows.iter_mut().zip(below) {
        row.goes_on = goes_on;
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hidden {
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
}

impl Hidden {
    fn most_urgent(rows: &[Row]) -> Option<Self> {
        let marked = rows.iter().filter(|row| match row.state {
            State::Unread => row.is_top(),
            state => state != State::Quiet,
        });
        let row = marked.min_by_key(|row| (row.state, !row.is_working))?;
        Some(Self {
            state: row.state,
            is_working: row.is_working,
            says: row.says,
        })
    }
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
    pub pr: Option<Together>,
    pub depth: usize,
    pub goes_on: bool,
}

impl Row {
    pub fn is_top(&self) -> bool {
        self.depth == 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Showing {
    pub open: Option<ThreadId>,
    pub folded: BTreeSet<ProjectId>,
    pub unsent: BTreeSet<ThreadId>,
}

impl Showing {
    fn state(&self, thread: ThreadId, listed: &Listed) -> State {
        match listed.status.is {
            State::NeedsYou => State::NeedsYou,
            _ if self.unsent.contains(&thread) => State::Failed,
            state => state,
        }
    }

    fn is_put_away(&self, thread: ThreadId, listed: &Listed) -> bool {
        listed.summary.archived.is_some() && !self.unsent.contains(&thread)
    }
}

pub fn sections(index: &Index, showing: &Showing, now: u64) -> Vec<Section> {
    let families = families(index, showing);
    let mut pinned = vec![];
    let mut by_project: BTreeMap<ProjectId, Vec<ThreadId>> = BTreeMap::new();
    for &top in families.keys().rev() {
        let listed = &index.threads[&top];
        if listed.summary.pinned {
            pinned.push(top);
            continue;
        }
        by_project.entry(listed.project).or_default().push(top);
    }

    let rows = |tops: Vec<ThreadId>| -> Vec<Row> {
        let family = |top| family_rows(index, showing, top, &families[&top], now);
        tops.into_iter().flat_map(family).collect()
    };
    let mut sections = vec![];
    if !pinned.is_empty() {
        let mut rows = rows(pinned);
        for row in rows.iter_mut().filter(|row| row.is_top()) {
            let project = index.threads[&row.thread].project;
            row.project = Some(project_name(index, project));
        }
        sections.push(Section::new(Group::Pinned, "Pinned".into(), rows));
    }
    for (&project, shared) in index.state.real_projects() {
        let Some(threads) = by_project.remove(&project) else {
            continue;
        };
        let section = Section::new(Group::Project(project), shared.name.clone(), rows(threads));
        sections.push(match showing.folded.contains(&project) {
            true => section.folded(showing.open),
            false => section,
        });
    }
    let chats: Vec<_> = index.state.chats().collect();
    let theirs = chats.iter().filter_map(|id| by_project.remove(id));
    let mut threads: Vec<_> = theirs.flatten().collect();
    if threads.is_empty() {
        return sections;
    }
    threads.sort_unstable_by_key(|top| Reverse(*top));
    let section = Section::new(Group::Chats, "Chats".to_owned(), rows(threads));
    sections.push(match chats.iter().any(|id| showing.folded.contains(id)) {
        true => section.folded(showing.open),
        false => section,
    });
    sections
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
}

pub fn next(
    sections: &[Section],
    open: Option<ThreadId>,
    way: Way,
    stops_at: impl Fn(&Row) -> bool,
) -> Option<ThreadId> {
    let rows: Vec<_> = sections.iter().flat_map(|section| &section.rows).collect();
    let here = rows.iter().position(|row| open == Some(row.thread));
    let (above, below) = match here {
        Some(here) => (&rows[..here], &rows[here + 1..]),
        None => (&rows[..0], &rows[..0]),
    };
    let mut stops = |row: &&&Row| stops_at(row);
    let found = match way {
        Way::Up => above.iter().rfind(&mut stops),
        Way::Down => below.iter().find(&mut stops),
    };
    let found = found.or_else(|| match way {
        Way::Up => rows.iter().rfind(stops),
        Way::Down => rows.iter().find(stops),
    });
    found.map(|row| row.thread)
}

pub fn top_threads(sections: &[Section]) -> impl Iterator<Item = ThreadId> {
    let rows = sections.iter().flat_map(|section| &section.rows);
    rows.filter(|row| row.is_top()).map(|row| row.thread)
}

fn families(index: &Index, showing: &Showing) -> BTreeMap<ThreadId, Vec<ThreadId>> {
    let mut families: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    let parent = |id| index.threads.get(&id)?.summary.parent;
    let shows = |id: &ThreadId| {
        let listed = index.threads.get(id);
        listed.is_some_and(|listed| !showing.is_put_away(*id, listed))
    };
    for &thread in index.threads.keys() {
        let line = once(thread).chain(ancestors(thread, parent));
        let Some(top) = line.filter(shows).last() else {
            continue;
        };
        let family = families.entry(top).or_default();
        if top != thread {
            family.push(thread);
        }
    }
    families
}

fn family_rows(
    index: &Index,
    showing: &Showing,
    top: ThreadId,
    below: &[ThreadId],
    now: u64,
) -> Vec<Row> {
    let family_is_open =
        showing.open == Some(top) || below.iter().any(|id| showing.open == Some(*id));
    let is_put_away = |id: &ThreadId| showing.is_put_away(*id, &index.threads[id]);
    if !family_is_open {
        let mut first = row(index, showing, top, now);
        let hidden: Vec<_> = below
            .iter()
            .filter(|id| !is_put_away(id))
            .map(|id| Row {
                depth: 1,
                ..row(index, showing, *id, now)
            })
            .collect();
        if let Some(hidden) = Hidden::most_urgent(&hidden)
            .filter(|it| (it.state, !it.is_working) < (first.state, !first.is_working))
        {
            (first.state, first.is_working, first.says) =
                (hidden.state, hidden.is_working, hidden.says);
            if first.state == State::Working
                && more_urgent_than_its_pr(&index.threads[&top].status).is_none()
            {
                first.detail.clear();
            }
        }
        return vec![first];
    }

    let parent = |id| index.threads.get(&id)?.summary.parent;
    let is_active = |id: &ThreadId| {
        let listed = &index.threads[id];
        let went_wrong = matches!(listed.status.went, Went::Failed | Went::NeedsAFix);
        let finished = showing.state(*id, listed) == State::Quiet && !went_wrong;
        showing.open == Some(*id) || !(finished || is_put_away(id))
    };
    let mut shown = BTreeSet::new();
    for &active in below.iter().filter(|id| is_active(id)) {
        let above = ancestors(active, parent).take_while(|id| *id != top);
        shown.extend(once(active).chain(above.filter(|id| !is_put_away(id))));
    }
    let mut under: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for &id in &shown {
        let up = ancestors(id, parent)
            .find(|ancestor| *ancestor == top || shown.contains(ancestor))
            .unwrap_or(top);
        under.entry(up).or_default().push(id);
    }
    let mut rows = vec![];
    let mut next = vec![(top, 0)];
    while let Some((thread, depth)) = next.pop() {
        let children = under.remove(&thread).unwrap_or_default();
        next.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        let elsewhere = project_elsewhere(index, thread).filter(|_| depth > 0);
        rows.push(Row {
            depth,
            project: elsewhere.map(|project| project_name(index, project)),
            ..row(index, showing, thread, now)
        });
    }
    rows
}

fn row(index: &Index, showing: &Showing, thread: ThreadId, now: u64) -> Row {
    let listed = &index.threads[&thread];
    let summary = &listed.summary;
    let state = showing.state(thread, listed);
    let pr = Together::of(summary);
    let age = || {
        (state != State::Working && summary.last_active_ms > 0)
            .then(|| words::age(summary.last_active_ms, now))
    };
    let detail = more_urgent_than_its_pr(&listed.status).or_else(age);
    Row {
        thread,
        title: summary.title.clone(),
        state,
        is_working: listed.status.moves(),
        says: match showing.unsent.contains(&thread) {
            true => "message not sent",
            false => says(&listed.status),
        },
        project: None,
        detail: detail.unwrap_or_default(),
        pr,
        depth: 0,
        goes_on: false,
    }
}

pub const RING_SIZE: f32 = 9.0;
pub const RING_DIAMETER: f32 = 7.4;
pub const RING_STROKE: f32 = 1.3;
pub const RING_REST_OPACITY: f32 = 0.55;
pub const RING_REST_SCALE: f32 = 0.9;
pub const RING_PEAK_SCALE: f32 = 1.12;
pub const RING_TURN_MS: u64 = 2100;
pub const RING_STEP_MS: u64 = 850;
pub const RING_MIN_ROUND_MS: u64 = 4600;
const RING_PEAK_AT: f32 = 0.42;

pub fn ring_turn(elapsed_ms: u64, index: usize, count: usize) -> (f32, f32) {
    if count == 0 {
        return (RING_REST_SCALE, RING_REST_OPACITY);
    }
    let round = (count as u64 * RING_STEP_MS).max(RING_MIN_ROUND_MS);
    let offset = (index as u64 * RING_STEP_MS) % round;
    let phase = (elapsed_ms + round - offset) % round;
    if phase >= RING_TURN_MS {
        return (RING_REST_SCALE, RING_REST_OPACITY);
    }
    let frac = phase as f32 / RING_TURN_MS as f32;
    let raw = if frac < RING_PEAK_AT {
        frac / RING_PEAK_AT
    } else {
        1.0 - (frac - RING_PEAK_AT) / (1.0 - RING_PEAK_AT)
    };
    let eased = 0.5 - 0.5 * (std::f32::consts::PI * raw.clamp(0.0, 1.0)).cos();
    let scale = RING_REST_SCALE + (RING_PEAK_SCALE - RING_REST_SCALE) * eased;
    let opacity = RING_REST_OPACITY + (1.0 - RING_REST_OPACITY) * eased;
    (scale, opacity)
}

pub fn ring_next_ms(elapsed_ms: u64, index: usize, count: usize) -> Option<u64> {
    if count == 0 {
        return None;
    }
    let round = (count as u64 * RING_STEP_MS).max(RING_MIN_ROUND_MS);
    let offset = (index as u64 * RING_STEP_MS) % round;
    let phase = (elapsed_ms + round - offset) % round;
    if phase < RING_TURN_MS {
        Some(33)
    } else {
        Some((round - phase).max(1))
    }
}

fn says(status: &Status) -> &'static str {
    match (status.is, status.does, status.went) {
        (State::NeedsYou, ..) if status.works() && !status.is_away => "needs you, still running",
        (State::NeedsYou, ..) => "needs you",
        _ if status.is_away => "offline",
        (_, Does::Starting, _) => "about to start",
        (_, Does::Background, _) => "running in the background",
        (_, Does::Turn | Does::HeldUp, _) => "running",
        (_, Does::InLine, _) => "waiting for another thread",
        (_, Does::Paused | Does::CutOff, _) => "paused",
        (_, _, Went::Failed) if status.is_unread => "failed, unread",
        (_, _, Went::Failed) => "failed",
        (_, Does::Waits, _) => "waiting",
        (_, _, Went::NeedsAFix) if status.is_unread => "pull request needs a fix, unread",
        (_, _, Went::NeedsAFix) => "pull request needs a fix",
        _ if status.is_unread => "unread",
        (_, _, Went::Merged) => "merged",
        (_, _, Went::Fine) => "",
    }
}

fn more_urgent_than_its_pr(status: &Status) -> Option<String> {
    let at = || status.goes_on_ms.map(words::clock);
    match status.does {
        Does::Archived => Some("archived".into()),
        _ if status.is_away => Some("offline".into()),
        Does::InLine => Some("queued".into()),
        Does::Paused => Some(at().unwrap_or_else(|| "paused".into())),
        Does::CutOff if status.goes_on_ms.is_none() => Some("paused".into()),
        Does::Waits if status.is == State::Later => at(),
        _ => None,
    }
}

pub fn waiting(index: &Index) -> Vec<ThreadId> {
    let threads = index.threads.iter();
    let mut waiting: Vec<_> = threads
        .filter_map(|(&id, listed)| Some((listed.status.needs_since_ms?, id)))
        .collect();
    waiting.sort();
    waiting.into_iter().map(|(_, id)| id).collect()
}

pub fn unread(index: &Index) -> Vec<ThreadId> {
    let threads = index.threads.iter();
    let mut unread: Vec<_> = threads
        .filter(|(_, listed)| listed.summary.archived.is_none() && listed.status.is_unread)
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marks {
    Read,
    Unread,
}

impl Marks {
    pub fn of(listed: &Listed) -> Option<Self> {
        let summary = &listed.summary;
        if summary.unread.is_some() {
            return Some(Self::Read);
        }
        let is_quiet = listed.status.is == State::Quiet && summary.archived.is_none();
        is_quiet.then_some(Self::Unread)
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Read => "Mark as read",
            Self::Unread => "Mark as unread",
        }
    }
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
        listed.is_some_and(|listed| listed.status.is_busy())
    };
    let below = family(&index.threads, thread);
    let below = below.iter().filter(|id| stops(id)).count() as u64;
    let subthreads = words::count(below, "subthread");
    let are = if below == 1 { "is" } else { "are" };
    let its = index.threads.get(&thread);
    let starts = its.is_some_and(|listed| !listed.status.is_running);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Thread(ThreadId),
    Project(ProjectId),
    NewThread,
    NewChat,
    Notifications,
    Activity,
    AddProject,
    NewProject,
    AddComputer,
    Keys,
    Settings(Page),
    Profile(ProfileId),
    Connector(ConnectorId),
    Skills(SourceMark),
    Device(DeviceId),
    ProjectSettings(ProjectId),
    Extension(ProjectId, ExtensionId),
    PageOfAccount(ExtensionId),
}

impl Place {
    pub fn icon(self, index: &Index) -> Option<&'static str> {
        Some(match self {
            Self::Thread(_) | Self::Extension(..) | Self::PageOfAccount(_) => return None,
            Self::Project(_) => "folder",
            Self::NewThread => "square-pen",
            Self::NewChat => "message-circle",
            Self::Notifications => "bell",
            Self::Activity => "chart-column",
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
    Advanced,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Devices,
        Self::Profiles,
        Self::Projects,
        Self::Connectors,
        Self::Skills,
        Self::Extensions,
        Self::Advanced,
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
            Self::Advanced => "Advanced",
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::{
        api::{Line, WorkerInfo},
        shared::Project,
    };
    use meh_proto::pr::drawn::Tone;
    use meh_proto::{
        event::{
            Archived, Awaited, BackgroundTask, Checks, CutOff, PrState, PrStatus, PullRequest,
            Wait, WakeUp,
        },
        extension::{Kept, Package},
        id::{DeviceId, ProfileId, QuestionId, WaitId},
        profile::Harness,
        thread::Summary,
    };
    use meh_testing::Pretend as _;
    use serde_json::json;

    pub fn summary(title: &str) -> Summary {
        meh_testing::summary(title, ProfileId::made_at(1), 0)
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

        pub fn turn_off(&mut self, agent: Harness) {
            let its =
                json!({"api": 11, "agent": {"in_meh": agent.slug(), "speaks": ["responses"]}});
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            let kept = Kept::without_files(&Package::new(manifest, ""));
            let state = &mut self.index.state;
            state.extensions.insert(agent.slug().to_owned(), kept);
            state.extensions_off.insert(agent.slug().to_owned());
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

        pub fn device_is(&mut self, change: impl FnOnce(&mut WorkerInfo)) {
            let info = self.index.workers.get_mut(&self.worker).unwrap();
            change(info);
            for (thread, listed) in &mut self.index.threads {
                if listed.worker == self.worker {
                    *listed = listed.clone().on(*thread, Some(info));
                }
            }
        }

        pub fn thread(&mut self, title: &str, change: impl FnOnce(&mut Summary)) -> ThreadId {
            self.next += 1;
            let id = ThreadId::made_at(self.next);
            let mut summary = summary(title);
            change(&mut summary);
            let listed = Listed::new(self.worker, self.project, summary);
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
        let rows = |showing: &Showing| sections(&bench.index, showing, 0).remove(0).rows;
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
                let indent = "  ".repeat(row.depth + 1);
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
            node: String::new(),
            title: String::new(),
            number,
            url: String::new(),
            state,
            checks,
            changes_requested: false,
            status: PrStatus::of(state, checks, false),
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
        let sections = sections(&bench.index, &Showing::default(), 0);
        assert_eq!(
            lines(&sections),
            ["api-server", "  Fix race", "  Bump sqlx", "  Retry on 502s"],
        );
        let first = &sections[0].rows[0];
        assert_eq!((first.state, first.is_working), (State::Working, true));
        assert_eq!(first.pr.as_ref().map(|pr| pr.each[0].number), Some(482));
        let open = Showing {
            open: Some(top),
            ..Showing::default()
        };
        assert_eq!(
            lines(&super::sections(&bench.index, &open, 0)),
            [
                "api-server",
                "  Fix race",
                "    Write test",
                "  Bump sqlx",
                "  Retry on 502s",
            ],
        );
    }

    #[test]
    fn chats_of_every_group_are_one_section_below_projects_once_there_are_some() {
        let mut bench = Bench::new();
        let (own, work) = (bench.chats_in(None), bench.chats_in(Some("Work")));
        bench.thread("Fix race", |_| {});
        let listed = |bench: &Bench, showing: &Showing| lines(&sections(&bench.index, showing, 0));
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
    fn a_subthread_names_its_project_only_when_its_parents_is_another() {
        let mut bench = Bench::new();
        let web = bench.another_project("web");
        let top = bench.thread("Ship it", |_| {});
        let runs = |parent| {
            move |s: &mut Summary| {
                s.parent = Some(parent);
                s.pretend("running", true);
            }
        };
        bench.thread("Fix the API", runs(top));
        let page = bench.thread("Fix the page", |s| {
            runs(top)(s);
            s.pr = Some(pr(91));
        });
        let test = bench.thread("Test the page", runs(page));
        for id in [page, test] {
            bench.index.threads.get_mut(&id).unwrap().project = web;
        }
        let showing = Showing {
            open: Some(top),
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
        assert_eq!(
            lines(&sections),
            [
                "api-server",
                "  Ship it",
                "    Fix the API",
                "    Fix the page",
                "      in web",
                "      Test the page",
            ]
        );
        assert_eq!(sections[0].rows[2].project.as_deref(), Some("web"));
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
        let sections = sections(&bench.index, &Showing::default(), 0);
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
    fn a_thread_can_be_marked_as_what_it_isnt() {
        let mut bench = Bench::new();
        let mut marks = |change: fn(&mut Summary)| {
            let thread = bench.thread("Fix the race", change);
            Marks::of(&bench.index.threads[&thread])
        };
        assert_eq!(marks(|_| {}), Some(Marks::Unread));
        assert_eq!(marks(|s| s.unread = Some(1)), Some(Marks::Read));
        assert_eq!(marks(|s| s.pretend("running", true)), None);
        assert_eq!(marks(|s| s.archived = Some(Archived::ByHand)), None);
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
            bench
                .index
                .threads
                .get_mut(&thread)
                .unwrap()
                .changes(change);
        };
        change(top, |s| {
            s.background = vec![BackgroundTask {
                id: "b1".into(),
                subject: "Run the tests".into(),
                since_ms: None,
                is_left: false,
                helper: None,
            }]
        });
        assert_eq!(stops(&bench), "It's running, and so is 1 subthread.");
        bench
            .index
            .threads
            .get_mut(&child)
            .unwrap()
            .changes(|s| s.pretend("running", true));
        assert_eq!(stops(&bench), "It's running, and so are 2 subthreads.");
    }

    #[test]
    fn a_finished_subthread_shows_only_while_its_open() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| s.parent = Some(top));
        let mut showing = Showing::default();
        let titles = |showing: &Showing| lines(&sections(&bench.index, showing, 0));
        assert_eq!(titles(&showing), ["api-server", "  Top"]);
        showing.open = Some(child);
        assert_eq!(titles(&showing), ["api-server", "  Top", "    Child"]);
        showing.open = Some(top);
        assert_eq!(titles(&showing), ["api-server", "  Top"]);
    }

    #[test]
    fn a_finished_subthread_stays_while_one_it_started_is_active() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| s.parent = Some(top));
        let below = bench.thread("Grandchild", |s| {
            s.parent = Some(child);
            s.pretend("running", true);
        });
        let showing = Showing {
            open: Some(top),
            ..Showing::default()
        };
        let titles = |bench: &Bench| lines(&sections(&bench.index, &showing, 0));
        assert_eq!(
            titles(&bench),
            ["api-server", "  Top", "    Child", "      Grandchild"]
        );
        let listed = bench.index.threads.get_mut(&below).unwrap();
        listed.changes(|s| s.pretend("running", false));
        assert_eq!(titles(&bench), ["api-server", "  Top"]);
    }

    #[test]
    fn an_archived_subthread_goes_however_it_went() {
        type Went = (&'static str, fn(&mut Summary));
        let how: [Went; 3] = [
            ("failed", |s| s.pretend("failed", true)),
            ("unread", |s| s.unread = Some(1)),
            ("needs a fix", |s| {
                let (state, checks) = (PrState::Open, Checks::Failing);
                s.pr = Some(PullRequest {
                    checks,
                    status: PrStatus::of(state, checks, false),
                    ..pr(482)
                });
            }),
        ];
        for (name, went) in how {
            let mut bench = Bench::new();
            let top = bench.thread("Top", |_| {});
            let child = bench.thread("Child", |s| {
                s.parent = Some(top);
                went(s);
            });
            let rows = |bench: &Bench, showing: &Showing| {
                sections(&bench.index, showing, 0).remove(0).rows.len()
            };
            let mut showing = Showing {
                open: Some(top),
                ..Showing::default()
            };
            assert_eq!(rows(&bench, &showing), 2, "{name}");
            let listed = bench.index.threads.get_mut(&child).unwrap();
            listed.summary.archived = Some(Archived::ByHand);
            assert_eq!(rows(&bench, &showing), 1, "{name}, archived");
            showing.unsent = [child].into();
            assert_eq!(rows(&bench, &showing), 2, "{name}, with a message not sent");
            showing.unsent.clear();
            showing.open = Some(child);
            assert_eq!(rows(&bench, &showing), 2, "{name}, open");
        }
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
        let showing = Showing {
            open: Some(top),
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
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
        let goes_on: Vec<_> = rows.map(|row| row.goes_on).collect();
        assert_eq!(goes_on, [true, true, true, true, true, false]);
    }

    #[test]
    fn going_up_and_down_goes_around_and_can_skip_subthreads() {
        let mut bench = Bench::new();
        let last = bench.thread("Last", |_| {});
        let middle = bench.thread("Middle", |_| {});
        let under = bench.thread("Under middle", |s| {
            s.parent = Some(middle);
            s.pretend("running", true);
        });
        let first = bench.thread("First", |_| {});
        let pinned = bench.thread("Pinned", |s| s.pinned = true);
        let away = bench.thread("Away", |s| s.archived = Some(Archived::ByHand));
        let showing = Showing {
            open: Some(middle),
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
        let tops: Vec<_> = top_threads(&sections).collect();
        assert_eq!(tops, [pinned, first, middle, last]);

        let top = |open, way| next(&sections, open, way, Row::is_top).unwrap();
        let any = |open, way| next(&sections, open, way, |_| true).unwrap();
        assert_eq!(top(Some(first), Way::Down), middle);
        assert_eq!(top(Some(middle), Way::Down), last);
        assert_eq!(any(Some(middle), Way::Down), under);
        assert_eq!(top(Some(last), Way::Up), middle);
        assert_eq!(any(Some(last), Way::Up), under);
        assert_eq!(top(Some(under), Way::Up), middle);
        assert_eq!(top(Some(under), Way::Down), last);
        assert_eq!(top(Some(last), Way::Down), pinned);
        assert_eq!(top(Some(pinned), Way::Up), last);
        for not_listed in [None, Some(away)] {
            assert_eq!(top(not_listed, Way::Down), pinned);
            assert_eq!(top(not_listed, Way::Up), last);
        }
        assert_eq!(next(&[], Some(first), Way::Down, Row::is_top), None);
    }

    #[test]
    fn subthreads_are_hidden_until_the_family_is_open_and_promote_their_mark() {
        let mut bench = Bench::new();
        let now = 10 * 60_000;
        let top = bench.thread("Top", |s| s.last_active_ms = now - 5 * 60_000);
        let child = bench.thread("Child", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        let below = bench.thread("Grandchild", |s| {
            s.parent = Some(child);
            s.question = Some(QuestionId::made_at(1));
        });
        bench.thread("Quiet child", |s| s.parent = Some(top));

        let closed = sections(&bench.index, &Showing::default(), now);
        assert_eq!(lines(&closed), ["api-server", "  Top 5m"]);
        let row = &closed[0].rows[0];
        assert_eq!(
            (row.state, row.is_working, row.goes_on),
            (State::NeedsYou, false, false)
        );

        bench
            .index
            .threads
            .get_mut(&below)
            .unwrap()
            .changes(|s| s.question = None);
        let closed = sections(&bench.index, &Showing::default(), now);
        assert_eq!(lines(&closed), ["api-server", "  Top"]);
        let row = &closed[0].rows[0];
        assert_eq!((row.state, row.is_working), (State::Working, true));
        assert_eq!(row.detail, "", "working hides age");

        let listed = bench.index.threads.get_mut(&below).unwrap();
        listed.changes(|s| s.question = Some(QuestionId::made_at(2)));
        for open in [top, child, below] {
            let showing = Showing {
                open: Some(open),
                ..Showing::default()
            };
            assert_eq!(
                lines(&sections(&bench.index, &showing, now)),
                ["api-server", "  Top 5m", "    Child", "      Grandchild",]
            );
        }
    }

    #[test]
    fn an_unread_subthread_leaves_its_parent_and_project_unmarked() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Child", |s| (s.parent, s.unread) = (Some(top), Some(1)));
        let other = bench.thread("Other", |_| {});
        let listed = |showing: &Showing| sections(&bench.index, showing, 0).remove(0);
        let rows = listed(&Showing::default()).rows;
        let top_row = rows.iter().find(|row| row.thread == top).unwrap();
        assert_eq!(top_row.state, State::Quiet);

        let mut showing = Showing {
            open: Some(top),
            ..Showing::default()
        };
        assert_eq!(listed(&showing).rows[2].state, State::Unread);
        showing.folded = [bench.index.threads[&top].project].into();
        assert_eq!(listed(&showing).hides, None);
        showing.open = Some(other);
        assert_eq!(listed(&showing).hides, None);
    }

    #[test]
    fn a_project_shows_only_while_it_lists_a_thread() {
        let mut bench = Bench::new();
        let quiet = bench.another_project("quiet");
        let new = bench.another_project("new");
        bench.thread("Fix race", |_| {});
        let old = bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        bench.index.threads.get_mut(&old).unwrap().project = quiet;
        let mut showing = Showing::default();
        let expected = ["api-server", "  Fix race"];
        assert_eq!(lines(&sections(&bench.index, &showing, 0)), expected);
        showing.open = Some(old);
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            expected,
            "reading one doesn't bring it back"
        );
        showing.folded = [bench.project, new].into();
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["api-server (folded)"],
            "a folded one stays, to unfold it"
        );
    }

    #[test]
    fn folding_a_project_hides_all_but_the_open_thread() {
        let mut bench = Bench::new();
        bench.thread("Asks", |s| s.question = Some(QuestionId::made_at(1)));
        let top = bench.thread("Top", |_| {});
        let working = |s: &mut Summary| {
            s.parent = Some(top);
            s.pretend("running", true);
        };
        let open = bench.thread("Open", working);
        bench.thread("Beside", working);
        let mut showing = Showing {
            folded: [bench.project].into(),
            ..Showing::default()
        };
        let folded = |showing: &Showing| sections(&bench.index, showing, 0);
        assert_eq!(lines(&folded(&showing)), ["api-server (folded)"]);

        showing.open = Some(top);
        let sections = folded(&showing);
        assert_eq!(lines(&sections), ["api-server (folded)", "  Top"]);

        showing.open = Some(open);
        let sections = folded(&showing);
        assert_eq!(
            lines(&sections),
            ["api-server (folded)", "  Top", "    Open"],
            "what it's under stays with it"
        );
        assert_eq!(sections[0].rows[1].depth, 1);
    }

    #[test]
    fn a_folded_project_has_the_most_urgent_mark_it_hides() {
        let mut bench = Bench::new();
        let mut showing = Showing {
            folded: [bench.project].into(),
            ..Showing::default()
        };
        let hides = |bench: &Bench, showing: &Showing| {
            let hidden = sections(&bench.index, showing, 0).remove(0).hides;
            hidden.map(|it| (it.state, it.is_working, it.says))
        };
        bench.thread("Quiet", |_| {});
        assert_eq!(hides(&bench, &showing), None);
        bench.thread("Working", |s| s.pretend("running", true));
        let working = Some((State::Working, true, "running"));
        assert_eq!(hides(&bench, &showing), working);
        let asks = bench.thread("Asks", |s| s.question = Some(QuestionId::made_at(1)));
        let needs_you = Some((State::NeedsYou, false, "needs you"));
        assert_eq!(hides(&bench, &showing), needs_you);
        showing.open = Some(asks);
        assert_eq!(
            hides(&bench, &showing),
            working,
            "the open thread has its own mark"
        );
        showing.folded.clear();
        assert_eq!(hides(&bench, &showing), None);
    }

    #[test]
    fn pinned_threads_come_first_and_always_name_their_project() {
        let mut bench = Bench::new();
        bench.thread("Hunt", |s| {
            s.pinned = true;
            s.pretend("failed", true);
        });
        bench.thread("Notes", |s| (s.pinned, s.pr) = (true, Some(pr(7))));
        bench.thread("Other", |_| {});
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default(), 0)),
            [
                "Pinned",
                "  Notes",
                "    in api-server",
                "  Hunt",
                "    in api-server",
                "api-server",
                "  Other"
            ]
        );
    }

    #[test]
    fn ring_turns_stagger_on_screen_and_rest_between_rounds() {
        assert_eq!(ring_turn(0, 0, 0), (RING_REST_SCALE, RING_REST_OPACITY));
        let (scale0, op0) = ring_turn(0, 0, 3);
        assert!((scale0 - RING_REST_SCALE).abs() < 1e-4);
        assert!((op0 - RING_REST_OPACITY).abs() < 1e-4);
        let peak_ms = (RING_TURN_MS as f32 * RING_PEAK_AT).round() as u64;
        let (scale_peak, op_peak) = ring_turn(peak_ms, 0, 3);
        assert!((scale_peak - RING_PEAK_SCALE).abs() < 1e-3);
        assert!((op_peak - 1.0).abs() < 1e-3);
        let (scale_next, op_next) = ring_turn(peak_ms + RING_STEP_MS, 1, 3);
        assert!((scale_next - RING_PEAK_SCALE).abs() < 1e-3);
        assert!((op_next - 1.0).abs() < 1e-3);
        let (scale_rest, op_rest) = ring_turn(RING_TURN_MS + 100, 0, 3);
        assert_eq!((scale_rest, op_rest), (RING_REST_SCALE, RING_REST_OPACITY));
        assert_eq!(ring_next_ms(0, 0, 0), None);
        assert_eq!(ring_next_ms(100, 0, 1), Some(33));
        assert_eq!(
            ring_next_ms(RING_TURN_MS + 100, 0, 1),
            Some(RING_MIN_ROUND_MS - RING_TURN_MS - 100)
        );
    }

    #[test]
    fn an_open_subthread_below_an_archived_thread_still_shows() {
        let mut bench = Bench::new();
        let archived = |parent| {
            move |s: &mut Summary| {
                s.parent = parent;
                s.archived = Some(Archived::ByHand);
            }
        };
        let top = bench.thread("Top", archived(None));
        let middle = bench.thread("Middle", archived(Some(top)));
        let restored = bench.thread("Restored", |s| s.parent = Some(top));
        bench.thread("Its own", |s| {
            s.parent = Some(restored);
            s.pretend("running", true);
        });
        let unsent = bench.thread("Not sent", archived(Some(middle)));
        let mut showing = Showing {
            open: Some(restored),
            ..Showing::default()
        };
        let titles = |showing: &Showing| lines(&sections(&bench.index, showing, 0));
        let expected = ["api-server", "  Restored", "    Its own"];
        assert_eq!(titles(&showing), expected);
        showing.unsent = [unsent].into();
        let expected = [
            "api-server",
            "  Not sent archived",
            "  Restored",
            "    Its own",
        ];
        assert_eq!(titles(&showing), expected);
    }

    #[test]
    fn a_thread_without_its_parent_still_shows() {
        let mut bench = Bench::new();
        bench.thread("Orphan", |s| s.parent = Some(ThreadId::made_at(999)));
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default(), 0)),
            ["api-server", "  Orphan"]
        );
    }

    #[test]
    fn running_on_a_lost_computer_says_so() {
        let mut bench = Bench::new();
        bench.thread("Working", |s| s.pretend("running", true));
        bench.device_is(|info| info.online = false);
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default(), 0)),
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
                is_left: false,
                helper: None,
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
            lines(&sections(&bench.index, &Showing::default(), 0)),
            [
                "api-server",
                "  Quiet",
                "  Seen",
                "  Red",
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
    fn only_an_agent_at_work_flashes_and_not_what_it_left_running() {
        let mut bench = Bench::new();
        let mut shown = |change: fn(&mut Summary)| {
            let thread = bench.thread("t", |s| {
                s.background = vec![BackgroundTask {
                    id: "b1".into(),
                    subject: "Run the tests".into(),
                    since_ms: Some(60_000),
                    is_left: false,
                    helper: None,
                }];
                change(s);
            });
            let row = row(&bench.index, &Showing::default(), thread, 0);
            (row.state, row.is_working, row.detail)
        };
        let left = shown(|_| {});
        assert_eq!(left, (State::Working, false, String::new()));
        let beside = shown(|s| s.pretend("running", true));
        assert_eq!(beside, (State::Working, true, String::new()));
        let asks = shown(|s| s.question = Some(QuestionId::made_at(1)));
        assert_eq!(asks, (State::NeedsYou, false, String::new()));
    }

    #[test]
    fn a_wait_for_something_else_has_no_time_as_thats_when_it_gives_up() {
        let mut bench = Bench::new();
        let mut says = |what| {
            let thread = bench.thread("t", |s| {
                s.waits = vec![Wait {
                    id: WaitId::made_at(1),
                    what,
                    text: String::new(),
                    until_ms: 9,
                }];
            });
            row(&bench.index, &Showing::default(), thread, 0).detail
        };
        assert_eq!(says(Awaited::Time), words::clock(9));
        assert_eq!(says(Awaited::Checks { pr: None }), "");
        assert_eq!(says(Awaited::Threads { threads: vec![] }), "");
    }

    #[test]
    fn a_row_keeps_its_pull_requests_and_shows_age_unless_working_or_urgent() {
        let mut bench = Bench::new();
        let now = 20 * 60_000;
        let mut shown = |change: &dyn Fn(&mut Summary)| {
            let thread = bench.thread("t", |s| {
                s.pr = Some(pr(239));
                s.last_active_ms = now - 5 * 60_000;
                change(s);
            });
            let row = row(&bench.index, &Showing::default(), thread, now);
            (row.pr.map(|pr| pr.each[0].number), row.detail)
        };
        let waits = |what: Awaited| {
            move |s: &mut Summary| {
                s.waits = vec![Wait {
                    id: WaitId::made_at(1),
                    what: what.clone(),
                    text: String::new(),
                    until_ms: 9,
                }];
            }
        };
        assert_eq!(shown(&|_| {}), (Some(239), "5m".to_owned()));
        assert_eq!(
            shown(&|s| s.pretend("running", true)),
            (Some(239), String::new())
        );
        assert_eq!(
            shown(&waits(Awaited::Checks { pr: None })),
            (Some(239), "5m".to_owned())
        );
        assert_eq!(
            shown(&waits(Awaited::Review { pr: None })),
            (Some(239), "5m".to_owned())
        );
        assert_eq!(
            shown(&waits(Awaited::Threads { threads: vec![] })),
            (Some(239), "5m".to_owned())
        );
        let tries_again = |s: &mut Summary| {
            s.pretend("paused_until_ms", 9);
            s.pretend("auto_resume", true);
            s.pretend("cut_off", CutOff::Meh);
        };
        assert_eq!(shown(&tries_again), (Some(239), "5m".to_owned()));
        assert_eq!(shown(&waits(Awaited::Time)), (Some(239), words::clock(9)));
        let had_another = |s: &mut Summary| s.other_prs = vec![pr(7)];
        assert_eq!(shown(&had_another), (Some(239), "5m".to_owned()));
    }

    #[test]
    fn a_pull_request_that_needs_a_fix_is_red_and_its_thread_didnt_fail() {
        let mut bench = Bench::new();
        let mut shown = |is_unread: bool| {
            let red = bench.thread("Red", |s| {
                let status = PrStatus::ChecksFail;
                s.pr = Some(PullRequest { status, ..pr(91) });
                s.unread = is_unread.then_some(2);
            });
            let row = row(&bench.index, &Showing::default(), red, 0);
            (row.state, row.pr.unwrap().tone, row.says)
        };
        let (failed, says) = (Tone::Failed, "pull request needs a fix");
        assert_eq!(shown(false), (State::Quiet, failed, says));
        let says = "pull request needs a fix, unread";
        assert_eq!(shown(true), (State::Unread, failed, says));
    }

    #[test]
    fn a_subthread_that_needs_you_leaves_its_family_in_place() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Other", |_| {});
        bench.thread("Child", |s| {
            (s.parent, s.question) = (Some(top), Some(QuestionId::made_at(1)));
        });
        let showing = Showing {
            open: Some(top),
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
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
            bench.index.threads.get_mut(&turn).unwrap().changes(change);
            assert_eq!(
                lines(&sections(&bench.index, &Showing::default(), 0)),
                ["api-server", "  Newer", "  Turn", "  Older"]
            );
        }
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
            let row = row(&bench.index, &Showing::default(), thread, 0);
            (row.says, row.state, row.detail)
        };
        assert_eq!(says(Some(9)), ("waiting", State::Later, words::clock(9)));
        assert_eq!(says(None), ("waiting", State::Later, String::new()));
    }

    #[test]
    fn a_thread_that_cant_start_yet_waits_and_says_for_what() {
        let mut bench = Bench::new();
        let mut shown = |online, is_restarting| {
            let thread = bench.thread("t", |s| {
                s.pretend("due", true);
                s.background = vec![BackgroundTask {
                    id: "b".into(),
                    subject: "./dev test".into(),
                    since_ms: Some(1),
                    is_left: false,
                    helper: None,
                }];
            });
            bench.device_is(|info| {
                (info.online, info.update.is_restarting) = (online, is_restarting);
                info.threads.line = Some(Line {
                    most: 1,
                    threads: vec![thread],
                });
            });
            let row = row(&bench.index, &Showing::default(), thread, 0);
            assert!(!row.is_working, "nothing flashes");
            (row.state, row.says, row.detail)
        };
        let queued = "waiting for another thread";
        let later = |says, detail: &str| (State::Later, says, detail.to_owned());
        assert_eq!(shown(true, false), later(queued, "queued"));
        assert_eq!(shown(true, true), later(queued, "queued"));
        assert_eq!(shown(false, true), later(queued, "queued"));
        assert_eq!(shown(false, false), later("offline", "offline"));
    }

    #[test]
    fn a_subthread_that_hasnt_started_isnt_finished() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Child", |s| {
            s.parent = Some(top);
            s.pretend("due", true);
        });
        let sections = sections(&bench.index, &Showing::default(), 0);
        assert_eq!(lines(&sections), ["api-server", "  Top"]);
        assert_eq!(sections[0].rows[0].state, State::Working);
        let open = Showing {
            open: Some(top),
            ..Showing::default()
        };
        assert_eq!(
            lines(&super::sections(&bench.index, &open, 0)),
            ["api-server", "  Top", "    Child"]
        );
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
}
