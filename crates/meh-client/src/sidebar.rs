use crate::{
    project_icon::{self, ProjectIcon},
    project_name,
    pull_request::Together,
    subthreads,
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
    collections::{BTreeMap, BTreeSet},
    iter::once,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Pinned,
    ForYou,
    Recent,
    Other,
}

impl Group {
    pub fn id(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::ForYou => "for_you",
            Self::Recent => "recent",
            Self::Other => "other",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Pinned | Self::ForYou | Self::Recent => "",
            Self::Other => "Other threads",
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
    pub hidden_count: usize,
}

impl Section {
    fn new(group: Group, rows: Vec<Row>) -> Self {
        Self {
            group,
            name: group.name().to_owned(),
            rows,
            is_folded: false,
            hides: None,
            hidden_count: 0,
        }
    }

    fn folded(mut self, open: Option<ThreadId>) -> Self {
        let (kept, hidden): (Vec<_>, Vec<_>) = self
            .rows
            .into_iter()
            .partition(|row| open == Some(row.thread));
        self.rows = kept;
        self.is_folded = true;
        self.hidden_count = hidden.len();
        self.hides = Hidden::most_urgent(&hidden);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hidden {
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
}

impl Hidden {
    fn most_urgent(rows: &[Row]) -> Option<Self> {
        let marked = rows.iter().filter(|row| row.state != State::Quiet);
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
    pub project_id: ProjectId,
    pub project_name: String,
    pub project_icon: ProjectIcon,
    pub title: String,
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
    pub asks: Option<String>,
    pub active_subthreads: usize,
    pub detail: String,
    pub pr: Option<Together>,
}

#[derive(Clone, Debug, Default)]
pub struct Showing {
    pub open: Option<ThreadId>,
    pub other_expanded: bool,
    pub show_working: bool,
    pub unsent: BTreeSet<ThreadId>,
}

impl Showing {
    pub fn state(&self, thread: ThreadId, listed: &Listed) -> State {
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

pub fn top_of(index: &Index, showing: &Showing, thread: ThreadId) -> Option<ThreadId> {
    let parent = |id| index.threads.get(&id)?.summary.parent;
    let shows = |id: &ThreadId| {
        let listed = index.threads.get(id);
        listed.is_some_and(|listed| !showing.is_put_away(*id, listed))
    };
    once(thread)
        .chain(ancestors(thread, parent))
        .filter(shows)
        .last()
}

pub fn sections(index: &Index, showing: &Showing, now: u64) -> Vec<Section> {
    let families = families(index, showing);
    let icons = project_icon::all(&index.state.projects);
    let selected = showing.open.and_then(|id| top_of(index, showing, id));
    let hide_after_ms = index.state.advanced.hide_read_after_ms();
    let mut pinned = vec![];
    let mut for_you = vec![];
    let mut recent = vec![];
    let mut other = vec![];

    for (&top, below) in families.iter().rev() {
        let listed = &index.threads[&top];
        let row = family_row(index, showing, top, below, &icons, now);
        if listed.summary.pinned {
            pinned.push(row);
            continue;
        }
        let was_allowed = listed.permission.is_some_and(|its| its.was_allowed());
        if row.state.is_for_you() || was_allowed {
            for_you.push(row);
            continue;
        }
        let is_working_like = matches!(row.state, State::Working | State::Later);
        let in_other = if is_working_like {
            !showing.show_working
        } else {
            is_family_older(index, showing, top, below, now, hide_after_ms)
        };
        if in_other {
            other.push(row);
        } else {
            recent.push(row);
        }
    }

    let mut sections = vec![];
    if !pinned.is_empty() {
        sections.push(Section::new(Group::Pinned, pinned));
    }
    if !for_you.is_empty() {
        sections.push(Section::new(Group::ForYou, for_you));
    }
    if !recent.is_empty() {
        sections.push(Section::new(Group::Recent, recent));
    }
    if !other.is_empty() {
        let section = Section::new(Group::Other, other);
        sections.push(match showing.other_expanded {
            true => section,
            false => section.folded(selected),
        });
    }
    sections
}

fn is_family_older(
    index: &Index,
    showing: &Showing,
    top: ThreadId,
    below: &[ThreadId],
    now: u64,
    hide_after_ms: Option<u64>,
) -> bool {
    let Some(after) = hide_after_ms.filter(|_| now > 0) else {
        return false;
    };
    let mut since = 0u64;
    for id in once(top).chain(below.iter().copied()) {
        let Some(listed) = index.threads.get(&id) else {
            continue;
        };
        if showing.is_put_away(id, listed) {
            continue;
        }
        if listed.summary.pinned || (id != top && showing.state(id, listed).is_for_you()) {
            return false;
        }
        let member_since = listed
            .summary
            .last_active_ms
            .max(listed.read_at_ms.unwrap_or(0));
        since = since.max(member_since);
    }
    since > 0 && now.saturating_sub(since) >= after
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
}

pub fn next(sections: &[Section], open: Option<ThreadId>, way: Way) -> Option<ThreadId> {
    let rows: Vec<_> = sections.iter().flat_map(|section| &section.rows).collect();
    let here = rows.iter().position(|row| open == Some(row.thread));
    let (above, below) = match here {
        Some(here) => (&rows[..here], &rows[here + 1..]),
        None => (&rows[..0], &rows[..0]),
    };
    let found = match way {
        Way::Up => above.last().or_else(|| rows.last()),
        Way::Down => below.first().or_else(|| rows.first()),
    };
    found.map(|row| row.thread)
}

fn families(index: &Index, showing: &Showing) -> BTreeMap<ThreadId, Vec<ThreadId>> {
    let mut families: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for &thread in index.threads.keys() {
        let Some(top) = top_of(index, showing, thread) else {
            continue;
        };
        let family = families.entry(top).or_default();
        if top != thread {
            family.push(thread);
        }
    }
    families
}

struct Promoted {
    state: State,
    is_working: bool,
    says: &'static str,
    asks: Option<String>,
}

fn promoted(index: &Index, showing: &Showing, thread: ThreadId) -> Option<Promoted> {
    let listed = index.threads.get(&thread)?;
    if showing.is_put_away(thread, listed) {
        return None;
    }
    if listed.status.is == State::NeedsYou {
        return Some(Promoted {
            state: State::NeedsYou,
            is_working: listed.status.moves(),
            says: says(&listed.status),
            asks: subthreads::asks(index, thread, listed),
        });
    }
    if showing.unsent.contains(&thread) {
        return Some(Promoted {
            state: State::Failed,
            is_working: false,
            says: "message not sent",
            asks: None,
        });
    }
    match listed.status.is {
        State::Working => Some(Promoted {
            state: State::Working,
            is_working: listed.status.moves(),
            says: says(&listed.status),
            asks: None,
        }),
        State::Later => Some(Promoted {
            state: State::Later,
            is_working: false,
            says: says(&listed.status),
            asks: None,
        }),
        State::NeedsYou | State::Failed | State::Unread | State::Quiet => None,
    }
}

fn active_subthread_count(index: &Index, showing: &Showing, below: &[ThreadId]) -> usize {
    below
        .iter()
        .filter(|&&id| {
            let Some(listed) = index.threads.get(&id) else {
                return false;
            };
            if showing.is_put_away(id, listed) {
                return false;
            }
            matches!(
                listed.status.is,
                State::NeedsYou | State::Working | State::Later
            )
        })
        .count()
}

fn family_row(
    index: &Index,
    showing: &Showing,
    top: ThreadId,
    below: &[ThreadId],
    icons: &BTreeMap<ProjectId, ProjectIcon>,
    now: u64,
) -> Row {
    let mut first = row(index, showing, top, icons, now);
    first.active_subthreads = active_subthread_count(index, showing, below);
    let hidden = below
        .iter()
        .filter_map(|id| promoted(index, showing, *id))
        .min_by_key(|it| (it.state, !it.is_working));
    if let Some(hidden) =
        hidden.filter(|it| (it.state, !it.is_working) < (first.state, !first.is_working))
    {
        (first.state, first.is_working, first.says) =
            (hidden.state, hidden.is_working, hidden.says);
        if first.state == State::NeedsYou && first.asks.is_none() {
            first.asks = hidden.asks;
        }
        if first.state == State::Working
            && more_urgent_than_its_pr(&index.threads[&top].status).is_none()
        {
            first.detail.clear();
        }
    }
    if first.state != State::NeedsYou {
        first.asks = None;
    }
    first
}

fn row(
    index: &Index,
    showing: &Showing,
    thread: ThreadId,
    icons: &BTreeMap<ProjectId, ProjectIcon>,
    now: u64,
) -> Row {
    let listed = &index.threads[&thread];
    let summary = &listed.summary;
    let state = showing.state(thread, listed);
    let pr = Together::of(summary);
    let age = || {
        (state != State::Working && summary.last_active_ms > 0)
            .then(|| words::age(summary.last_active_ms, now))
    };
    let detail = more_urgent_than_its_pr(&listed.status).or_else(age);
    let project_icon = icons
        .get(&listed.project)
        .cloned()
        .unwrap_or(ProjectIcon::Chat);
    let asks = (state == State::NeedsYou)
        .then(|| subthreads::asks(index, thread, listed))
        .flatten();
    Row {
        thread,
        project_id: listed.project,
        project_name: project_name(index, listed.project),
        project_icon,
        title: summary.title.clone(),
        state,
        is_working: listed.status.moves(),
        says: match showing.unsent.contains(&thread) {
            true => "message not sent",
            false => says(&listed.status),
        },
        asks,
        active_subthreads: 0,
        detail: detail.unwrap_or_default(),
        pr,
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

pub(crate) fn says(status: &Status) -> &'static str {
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
    Extension(ProjectId, ExtensionId, Option<meh_proto::extension::PageId>),
    PageOfAccount(ExtensionId, Option<meh_proto::extension::PageId>),
}

impl Place {
    pub fn icon(self, index: &Index) -> Option<&'static str> {
        Some(match self {
            Self::Thread(_) | Self::Extension(..) | Self::PageOfAccount(..) => return None,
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
        api::{
            Line, News, WorkerInfo,
            permissions::{PermissionRequest, PermissionState},
        },
        shared::Project,
    };
    use meh_proto::pr::drawn::Tone;
    use meh_proto::{
        event::{
            Archived, Awaited, BackgroundTask, Checks, CutOff, PrState, PrStatus, PullRequest,
            Wait, WakeUp,
        },
        extension::{Kept, Package},
        id::{DeviceId, PermissionId, ProfileId, QuestionId, WaitId},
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

    fn single_row(index: &Index, showing: &Showing, thread: ThreadId, now: u64) -> Row {
        let icons = project_icon::all(&index.state.projects);
        row(index, showing, thread, &icons, now)
    }

    fn lines(sections: &[Section]) -> Vec<String> {
        let mut lines = vec![];
        for section in sections {
            let folded = if section.is_folded { " (folded)" } else { "" };
            lines.push(format!("{}{folded}", section.group.id()));
            for row in &section.rows {
                lines.push(
                    format!("  {} {}", row.title, row.detail)
                        .trim_end()
                        .to_owned(),
                );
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
    fn threads_are_unclustered_across_projects_without_subthreads() {
        let mut bench = Bench::new();
        bench.thread("Retry on 502s", |s| s.pr = Some(pr(479)));
        bench.thread("Bump sqlx", |s| s.question = Some(QuestionId::made_at(1)));
        bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        let top = bench.thread("Fix race", |s| s.pr = Some(pr(482)));
        let child = bench.thread("Write test", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        bench.thread("Find callers", |s| s.parent = Some(top));
        for open in [None, Some(top), Some(child)] {
            let showing = Showing {
                open,
                other_expanded: true,
                ..Showing::default()
            };
            let sections = sections(&bench.index, &showing, 0);
            assert_eq!(
                lines(&sections),
                [
                    "for_you",
                    "  Bump sqlx",
                    "recent",
                    "  Retry on 502s",
                    "other",
                    "  Fix race",
                ],
            );
            let working = &sections[2].rows[0];
            assert_eq!((working.state, working.is_working), (State::Working, true));
            assert_eq!(working.active_subthreads, 1);
            assert_eq!(working.pr.as_ref().map(|pr| pr.each[0].number), Some(482));
        }
        assert_eq!(top_of(&bench.index, &Showing::default(), child), Some(top));
    }

    #[test]
    fn chats_and_projects_share_the_flat_list_with_project_icons() {
        let mut bench = Bench::new();
        let (own, work) = (bench.chats_in(None), bench.chats_in(Some("Work")));
        bench.thread("Fix race", |_| {});
        let showing = Showing::default();
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["recent", "  Fix race"]
        );

        bench.chat(own, "Compare phones");
        let trip = bench.chat(work, "Plan a trip");
        let list = sections(&bench.index, &showing, 0);
        assert_eq!(
            lines(&list),
            ["recent", "  Plan a trip", "  Compare phones", "  Fix race"]
        );
        assert_eq!(list[0].rows[0].project_icon, ProjectIcon::Chat);
        assert_eq!(list[0].rows[0].project_name, "Chats");
        assert!(matches!(
            list[0].rows[2].project_icon,
            ProjectIcon::Monogram { .. }
        ));
        assert_eq!(list[0].rows[2].project_name, "api-server");

        bench.index.threads.get_mut(&trip).unwrap().summary.pinned = true;
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            [
                "pinned",
                "  Plan a trip",
                "recent",
                "  Compare phones",
                "  Fix race"
            ]
        );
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
        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
        let row = |title: &str| {
            let row = sections
                .iter()
                .flat_map(|s| &s.rows)
                .find(|row| row.title == title);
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
    fn a_subthread_never_shows_in_the_sidebar_even_when_open() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        let below = bench.thread("Grandchild", |s| {
            s.parent = Some(child);
            s.question = Some(QuestionId::made_at(1));
        });
        for open in [None, Some(top), Some(child), Some(below)] {
            let showing = Showing {
                open,
                ..Showing::default()
            };
            assert_eq!(
                lines(&sections(&bench.index, &showing, 0)),
                ["for_you", "  Top"]
            );
            assert_eq!(top_of(&bench.index, &showing, below), Some(top));
        }
    }

    #[test]
    fn going_up_and_down_goes_around_top_level_threads() {
        let mut bench = Bench::new();
        let last = bench.thread("Last", |_| {});
        let middle = bench.thread("Middle", |_| {});
        bench.thread("Under middle", |s| {
            s.parent = Some(middle);
            s.pretend("running", true);
        });
        let first = bench.thread("First", |_| {});
        let pinned = bench.thread("Pinned", |s| s.pinned = true);
        let away = bench.thread("Away", |s| s.archived = Some(Archived::ByHand));
        let showing = Showing {
            open: Some(middle),
            show_working: true,
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
        let top = |open, way| next(&sections, open, way).unwrap();
        assert_eq!(top(Some(first), Way::Down), middle);
        assert_eq!(top(Some(middle), Way::Down), last);
        assert_eq!(top(Some(last), Way::Up), middle);
        assert_eq!(top(Some(last), Way::Down), pinned);
        assert_eq!(top(Some(pinned), Way::Up), last);
        for not_listed in [None, Some(away)] {
            assert_eq!(top(not_listed, Way::Down), pinned);
            assert_eq!(top(not_listed, Way::Up), last);
        }
        assert_eq!(next(&[], Some(first), Way::Down), None);
    }

    #[test]
    fn subthreads_promote_needs_you_unsent_and_working_but_never_unread_or_failed() {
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
            s.said = Some("Ship the migration?".into());
        });
        let unread_child = bench.thread("Unread child", |s| {
            s.parent = Some(top);
            s.unread = Some(1);
        });
        let failed_child = bench.thread("Failed child", |s| {
            s.parent = Some(top);
            s.pretend("failed", true);
            s.unread = Some(1);
        });

        let row_of = |bench: &Bench, showing: &Showing| {
            let mut showing = showing.clone();
            showing.other_expanded = true;
            sections(&bench.index, &showing, now)
                .remove(0)
                .rows
                .remove(0)
        };
        let row = row_of(&bench, &Showing::default());
        assert_eq!(
            (
                row.state,
                row.is_working,
                row.detail.as_str(),
                row.asks.as_deref(),
                row.active_subthreads,
            ),
            (State::NeedsYou, false, "5m", Some("Ship the migration?"), 2,)
        );

        bench.index.threads.get_mut(&below).unwrap().changes(|s| {
            s.question = None;
            s.said = None;
        });
        let row = row_of(&bench, &Showing::default());
        assert_eq!(
            (
                row.state,
                row.is_working,
                row.detail.as_str(),
                row.asks.as_deref(),
                row.active_subthreads,
            ),
            (State::Working, true, "", None, 1)
        );

        bench
            .index
            .threads
            .get_mut(&child)
            .unwrap()
            .changes(|s| s.pretend("running", false));
        let row = row_of(&bench, &Showing::default());
        assert_eq!(
            row.state,
            State::Quiet,
            "unread and failed subthreads leave main row quiet"
        );
        assert_eq!(row.active_subthreads, 0);

        let unsent = Showing {
            unsent: [failed_child].into(),
            ..Showing::default()
        };
        let row = row_of(&bench, &unsent);
        assert_eq!((row.state, row.says), (State::Failed, "message not sent"));
        assert_eq!(row.active_subthreads, 0);

        bench
            .index
            .threads
            .get_mut(&top)
            .unwrap()
            .changes(|s| s.unread = Some(1));
        bench
            .index
            .threads
            .get_mut(&child)
            .unwrap()
            .changes(|s| s.pretend("running", true));
        let row = row_of(&bench, &Showing::default());
        assert_eq!(
            row.state,
            State::Unread,
            "main thread keeps its own more urgent mark"
        );
        let _ = unread_child;
    }

    #[test]
    fn an_unread_or_failed_subthread_leaves_its_parent_unmarked() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Child", |s| (s.parent, s.unread) = (Some(top), Some(1)));
        bench.thread("Failed", |s| {
            s.parent = Some(top);
            s.pretend("failed", true);
            s.unread = Some(1);
        });
        let rows = sections(&bench.index, &Showing::default(), 0)
            .remove(0)
            .rows;
        let top_row = rows.iter().find(|row| row.thread == top).unwrap();
        assert_eq!(top_row.state, State::Quiet);
    }

    #[test]
    fn empty_blocks_are_omitted_and_archived_stays_hidden() {
        let mut bench = Bench::new();
        let quiet = bench.another_project("quiet");
        bench.thread("Fix race", |_| {});
        let old = bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        bench.index.threads.get_mut(&old).unwrap().project = quiet;
        let mut showing = Showing::default();
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["recent", "  Fix race"]
        );
        showing.open = Some(old);
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["recent", "  Fix race"],
            "reading an archived thread does not bring it back"
        );
    }

    #[test]
    fn other_threads_holds_working_by_default_and_older_idle_threads() {
        let mut bench = Bench::new();
        let day = 24 * 60 * 60 * 1000;
        let now = 20 * day;
        let older = bench.thread("Older", |s| {
            s.last_active_ms = now - day - 60_000;
        });
        let working = bench.thread("Working", |s| {
            s.last_active_ms = now - 60_000;
            s.pretend("running", true);
        });
        let fresh = bench.thread("Fresh", |s| {
            s.last_active_ms = now - 60_000;
        });
        let pinned_working = bench.thread("Pinned working", |s| {
            s.pinned = true;
            s.last_active_ms = now - 60_000;
            s.pretend("running", true);
        });
        let _ = (older, fresh, pinned_working);

        let folded = sections(&bench.index, &Showing::default(), now);
        assert_eq!(
            lines(&folded),
            [
                "pinned",
                "  Pinned working",
                "recent",
                "  Fresh 1m",
                "other (folded)",
            ]
        );
        assert_eq!(folded[2].hidden_count, 2);
        assert_eq!(folded[2].hides.map(|h| h.state), Some(State::Working));

        let open_working = Showing {
            open: Some(working),
            ..Showing::default()
        };
        let with_open = sections(&bench.index, &open_working, now);
        assert_eq!(
            lines(&with_open),
            [
                "pinned",
                "  Pinned working",
                "recent",
                "  Fresh 1m",
                "other (folded)",
                "  Working",
            ]
        );
        assert_eq!(with_open[2].hidden_count, 1);
        assert_eq!(with_open[2].hides, None);

        let show_working = Showing {
            show_working: true,
            ..Showing::default()
        };
        let with_working = sections(&bench.index, &show_working, now);
        assert_eq!(
            lines(&with_working),
            [
                "pinned",
                "  Pinned working",
                "recent",
                "  Fresh 1m",
                "  Working",
                "other (folded)",
            ]
        );
        assert_eq!(with_working[2].hidden_count, 1);

        let expanded = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        let older_age = words::age(now - day - 60_000, now);
        assert_eq!(
            lines(&sections(&bench.index, &expanded, now)),
            [
                "pinned",
                "  Pinned working",
                "recent",
                "  Fresh 1m",
                "other",
                "  Working",
                &format!("  Older {older_age}"),
            ]
        );
    }

    #[test]
    fn read_aging_counts_from_when_read_and_respects_advanced_limit() {
        let hour = 60 * 60 * 1000;
        let day = 24 * hour;
        let now = 20 * day;
        let mut bench = Bench::new();

        let unread = bench.thread("Old unread", |s| {
            s.last_active_ms = now - 5 * day;
            s.unread = Some(1);
        });
        let failed = bench.thread("Old failed", |s| {
            s.last_active_ms = now - 5 * day;
            s.pretend("failed", true);
            s.unread = Some(1);
        });
        let asks = bench.thread("Old asks", |s| {
            s.last_active_ms = now - 5 * day;
            s.question = Some(QuestionId::made_at(1));
        });
        let pinned = bench.thread("Old pinned", |s| {
            s.pinned = true;
            s.last_active_ms = now - 5 * day;
        });
        let read_recently = bench.thread("Read recently", |s| {
            s.last_active_ms = now - 3 * day;
        });
        bench
            .index
            .threads
            .get_mut(&read_recently)
            .unwrap()
            .read_at_ms = Some(now - 23 * hour);

        let read_exact = bench.thread("Read 24h ago", |s| {
            s.last_active_ms = now - 3 * day;
        });
        bench.index.threads.get_mut(&read_exact).unwrap().read_at_ms = Some(now - day);

        let restored = bench.thread("Restored", |s| {
            s.last_active_ms = now - 2 * hour;
        });
        bench.index.threads.get_mut(&restored).unwrap().read_at_ms = Some(now - 5 * day);

        let _ = (unread, failed, asks, pinned);
        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing, now)),
            [
                "pinned",
                "  Old pinned 5d",
                "for_you",
                "  Old asks 5d",
                "  Old failed 5d",
                "  Old unread 5d",
                "recent",
                "  Restored 2h",
                "  Read recently 3d",
                "other",
                "  Read 24h ago 3d",
            ]
        );

        bench.index.state.advanced.hide_read_hours = Some(12);
        assert_eq!(
            lines(&sections(&bench.index, &showing, now)),
            [
                "pinned",
                "  Old pinned 5d",
                "for_you",
                "  Old asks 5d",
                "  Old failed 5d",
                "  Old unread 5d",
                "recent",
                "  Restored 2h",
                "other",
                "  Read 24h ago 3d",
                "  Read recently 3d",
            ]
        );

        bench.index.state.advanced.hide_read_hours = None;
        assert_eq!(
            lines(&sections(&bench.index, &showing, now)),
            [
                "pinned",
                "  Old pinned 5d",
                "for_you",
                "  Old asks 5d",
                "  Old failed 5d",
                "  Old unread 5d",
                "recent",
                "  Restored 2h",
                "  Read 24h ago 3d",
                "  Read recently 3d",
            ]
        );
    }

    #[test]
    fn family_stays_in_recent_for_unread_or_recently_read_subthread() {
        let hour = 60 * 60 * 1000;
        let day = 24 * hour;
        let now = 20 * day;
        let mut bench = Bench::new();

        let unread_parent = bench.thread("Has unread child", |s| {
            s.last_active_ms = now - 3 * day;
        });
        bench.thread("Unread child", |s| {
            s.parent = Some(unread_parent);
            s.last_active_ms = now - 3 * day;
            s.unread = Some(1);
        });

        let fresh_child_parent = bench.thread("Has freshly read child", |s| {
            s.last_active_ms = now - 3 * day;
        });
        let fresh_child = bench.thread("Fresh child", |s| {
            s.parent = Some(fresh_child_parent);
            s.last_active_ms = now - 3 * day;
        });
        bench
            .index
            .threads
            .get_mut(&fresh_child)
            .unwrap()
            .read_at_ms = Some(now - 2 * hour);

        let pinned_child_parent = bench.thread("Has pinned child", |s| {
            s.last_active_ms = now - 3 * day;
        });
        bench.thread("Pinned child", |s| {
            s.parent = Some(pinned_child_parent);
            s.last_active_ms = now - 3 * day;
            s.pinned = true;
        });

        let archived_child_parent = bench.thread("Has archived child", |s| {
            s.last_active_ms = now - 3 * day;
        });
        let archived_child = bench.thread("Archived child", |s| {
            s.parent = Some(archived_child_parent);
            s.last_active_ms = now - hour;
            s.archived = Some(Archived::ByHand);
        });
        let _ = archived_child;

        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        let shown = sections(&bench.index, &showing, now);
        assert_eq!(
            lines(&shown),
            [
                "recent",
                "  Has pinned child 3d",
                "  Has freshly read child 3d",
                "  Has unread child 3d",
                "other",
                "  Has archived child 3d",
            ]
        );
        let unread_row = shown[0]
            .rows
            .iter()
            .find(|row| row.thread == unread_parent)
            .unwrap();
        assert_eq!(unread_row.state, State::Quiet);
    }

    #[test]
    fn folding_other_keeps_parent_visible_when_its_subthread_is_open() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        let open = bench.thread("Open", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        let showing = Showing {
            open: Some(open),
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["other (folded)", "  Top"]
        );
    }

    #[test]
    fn pinned_threads_come_first_and_keep_working_threads_visible() {
        let mut bench = Bench::new();
        bench.thread("Hunt", |s| {
            s.pinned = true;
            s.pretend("failed", true);
        });
        bench.thread("Notes", |s| (s.pinned, s.pr) = (true, Some(pr(7))));
        bench.thread("Build", |s| {
            s.pinned = true;
            s.pretend("running", true);
        });
        bench.thread("Other", |_| {});
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default(), 0)),
            [
                "pinned", "  Build", "  Notes", "  Hunt", "recent", "  Other",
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
        let expected = ["other (folded)", "  Restored"];
        assert_eq!(titles(&showing), expected);
        showing.unsent = [unsent].into();
        let expected = [
            "for_you",
            "  Not sent archived",
            "other (folded)",
            "  Restored",
        ];
        assert_eq!(titles(&showing), expected);
    }

    #[test]
    fn a_thread_without_its_parent_still_shows() {
        let mut bench = Bench::new();
        bench.thread("Orphan", |s| s.parent = Some(ThreadId::made_at(999)));
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default(), 0)),
            ["recent", "  Orphan"]
        );
    }

    #[test]
    fn running_on_a_lost_computer_says_so() {
        let mut bench = Bench::new();
        bench.thread("Working", |s| s.pretend("running", true));
        bench.device_is(|info| info.online = false);
        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            ["other", "  Working offline"]
        );
    }

    #[test]
    fn within_each_block_the_newest_is_first() {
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
        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        assert_eq!(
            lines(&sections(&bench.index, &showing, 0)),
            [
                "for_you",
                "  Elsewhere",
                "  Red",
                "  Answered",
                "  Late",
                "  Early",
                "recent",
                "  Quiet",
                "  Seen",
                "other",
                "  Talking",
                "  Testing",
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
            let row = single_row(&bench.index, &Showing::default(), thread, 0);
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
                    has_deadline: false,
                    is_automatic: false,
                    auto_track: Default::default(),
                }];
            });
            single_row(&bench.index, &Showing::default(), thread, 0).detail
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
            let row = single_row(&bench.index, &Showing::default(), thread, now);
            (row.pr.map(|pr| pr.each[0].number), row.detail)
        };
        let waits = |what: Awaited| {
            move |s: &mut Summary| {
                s.waits = vec![Wait {
                    id: WaitId::made_at(1),
                    what: what.clone(),
                    text: String::new(),
                    until_ms: 9,
                    has_deadline: false,
                    is_automatic: false,
                    auto_track: Default::default(),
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
            let row = single_row(&bench.index, &Showing::default(), red, 0);
            (row.state, row.pr.unwrap().tone, row.says)
        };
        let (failed, says) = (Tone::Failed, "pull request needs a fix");
        assert_eq!(shown(false), (State::Quiet, failed, says));
        let says = "pull request needs a fix, unread";
        assert_eq!(shown(true), (State::Unread, failed, says));
    }

    #[test]
    fn a_subthread_that_needs_you_promotes_its_parent_to_for_you() {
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
            ["for_you", "  Top", "recent", "  Other"]
        );
    }

    #[test]
    fn a_pinned_thread_stays_put_through_a_turn() {
        let mut bench = Bench::new();
        bench.thread("Older", |s| s.pinned = true);
        let turn = bench.thread("Turn", |s| s.pinned = true);
        bench.thread("Newer", |s| s.pinned = true);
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
                ["pinned", "  Newer", "  Turn", "  Older"]
            );
        }
    }

    #[test]
    fn a_thread_keeps_its_place_while_what_you_allowed_is_done() {
        let mut bench = Bench::new();
        let asks = bench.thread("Asks", |_| {});
        bench.thread("Works", |s| s.pretend("running", true));
        let permission = PermissionId::made_at(1);
        let mut shown = |state: PermissionState| {
            let request = PermissionRequest {
                thread: asks,
                state,
                scopes: Default::default(),
                format: 1,
                title: "Add Toy".into(),
                says: String::new(),
                trouble: None,
                where_to_answer: String::new(),
                asked_ms: 1,
            };
            bench.index.apply(News::Permission {
                permission,
                request: Some(Box::new(request)),
            });
            let open = bench.index.open_permission(asks);
            let listed = bench.index.threads.get_mut(&asks).unwrap();
            listed.asks_permission(open);
            let sections = sections(&bench.index, &Showing::default(), 0);
            let place = |its: &&Section| its.rows.iter().any(|row| row.thread == asks);
            let section = sections.iter().find(place)?;
            Some((section.group, section.rows[0].state))
        };
        let waits = Some((Group::ForYou, State::NeedsYou));
        assert_eq!(shown(PermissionState::Waiting), waits);
        let is_done = Some((Group::ForYou, State::Later));
        assert_eq!(shown(PermissionState::Approved), is_done);
        assert_eq!(shown(PermissionState::Done), is_done);
        assert_eq!(shown(PermissionState::Declined), None, "it's folded away");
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
            let row = single_row(&bench.index, &Showing::default(), thread, 0);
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
            let row = single_row(&bench.index, &Showing::default(), thread, 0);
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
        let showing = Showing {
            other_expanded: true,
            ..Showing::default()
        };
        let sections = sections(&bench.index, &showing, 0);
        assert_eq!(lines(&sections), ["other", "  Top"]);
        assert_eq!(sections[0].rows[0].state, State::Working);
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
