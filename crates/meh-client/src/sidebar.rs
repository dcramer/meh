use crate::{
    extensions, project_name,
    pull_request::Together,
    subthreads,
    system::{System, device_icon},
    words,
};
use meh_link::{
    api::{Index, Listed, family},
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
            kept.push(Row {
                can_fold: false,
                is_folded: false,
                ..row
            });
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
    pub title: String,
    pub state: State,
    pub is_working: bool,
    pub says: &'static str,
    pub project: Option<String>,
    pub detail: String,
    pub pr: Option<Together>,
    pub depth: usize,
    pub goes_on: bool,
    pub can_fold: bool,
    pub is_folded: bool,
}

impl Row {
    pub fn is_top(&self) -> bool {
        self.depth == 0
    }

    pub fn project_beside_title(&self) -> Option<&str> {
        let has_room = self.detail.is_empty();
        self.project.as_deref().filter(|_| has_room)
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

pub fn sections(index: &Index, showing: &Showing) -> Vec<Section> {
    let families = families(index, showing);
    let (mut pinned, mut pinned_in) = (vec![], BTreeSet::new());
    let mut by_project: BTreeMap<ProjectId, Vec<ThreadId>> = BTreeMap::new();
    for &top in families.keys().rev() {
        let listed = &index.threads[&top];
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
            for row in rows.iter_mut().filter(|row| row.is_top()) {
                let project = index.threads[&row.thread].project;
                row.project = Some(project_name(index, project));
            }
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
    for &thread in index.threads.keys() {
        let mut top = None;
        let mut next = Some(thread);
        for _ in 0..=16 {
            let Some((id, listed)) = next.and_then(|id| Some((id, index.threads.get(&id)?))) else {
                break;
            };
            if !showing.is_put_away(id, listed) {
                top = Some(id);
            }
            next = listed.summary.parent;
        }
        let Some(top) = top else {
            continue;
        };
        let family = families.entry(top).or_default();
        if top != thread {
            family.push(thread);
        }
    }
    families
}

fn family_rows(index: &Index, showing: &Showing, top: ThreadId, below: &[ThreadId]) -> Vec<Row> {
    let is_going = |id: &ThreadId| {
        let listed = &index.threads[id];
        let went_wrong = matches!(listed.status.went, Went::Failed | Went::NeedsAFix);
        let finished = showing.state(*id, listed) == State::Quiet && !went_wrong;
        let is_over = finished || showing.is_put_away(*id, listed);
        !is_over || showing.open == Some(*id)
    };
    let parent = |id: &ThreadId| index.threads.get(id)?.summary.parent;
    let stays = |id: &ThreadId| {
        let state = showing.state(*id, &index.threads[id]);
        showing.open == Some(*id) || state.is_for_you()
    };
    let is_folded = showing.folded_threads.contains(&top);
    let (mut shown, mut hidden) = (BTreeSet::new(), vec![]);
    for &going in below.iter().filter(|id| is_going(id)) {
        if is_folded && !stays(&going) {
            hidden.push(going);
            continue;
        }
        let mut next = Some(going);
        while let Some(id) = next.filter(|id| *id != top && shown.insert(*id)) {
            next = parent(&id);
        }
    }
    hidden.retain(|id| !shown.contains(id));
    let hidden: Vec<_> = hidden.iter().map(|id| row(index, showing, *id)).collect();
    let can_fold = !shown.is_empty() || !hidden.is_empty();
    let mut under: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for id in shown {
        under
            .entry(parent(&id).unwrap_or(top))
            .or_default()
            .push(id);
    }
    let mut rows = vec![];
    let mut next = vec![(top, 0)];
    while let Some((thread, depth)) = next.pop() {
        let children = under.remove(&thread).unwrap_or_default();
        next.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        rows.push(Row {
            depth,
            ..row(index, showing, thread)
        });
    }
    let first = &mut rows[0];
    first.can_fold = can_fold;
    first.is_folded = is_folded && can_fold;
    if let Some(hidden) = Hidden::most_urgent(&hidden).filter(|it| it.state < first.state) {
        (first.state, first.is_working, first.says) =
            (hidden.state, hidden.is_working, hidden.says);
    }
    rows
}

fn row(index: &Index, showing: &Showing, thread: ThreadId) -> Row {
    let listed = &index.threads[&thread];
    let summary = &listed.summary;
    let pr = Together::of(summary);
    let its_words = || pr.as_ref().map(|pr| pr.words.clone());
    let detail = more_urgent_than_its_pr(&listed.status).or_else(its_words);
    Row {
        thread,
        title: summary.title.clone(),
        state: showing.state(thread, listed),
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
        can_fold: false,
        is_folded: false,
    }
}

pub fn in_a_box(index: &Index, showing: &Showing, thread: ThreadId) -> Option<Row> {
    let listed = index.threads.get(&thread)?;
    let its = row(index, showing, thread);
    let step = || listed.summary.step.clone().filter(|_| its.is_working);
    let detail = subthreads::asks(listed)
        .or_else(|| more_urgent_than_its_pr(&listed.status))
        .or_else(step);
    Some(Row {
        detail: detail.unwrap_or_default(),
        ..its
    })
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

pub fn is_online(index: &Index, listed: &Listed) -> bool {
    index.device(listed.worker).is_online()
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
    Extension(ProjectId, extensions::Id),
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
            Archived, Awaited, BackgroundTask, Checks, CutOff, Event, EventKind, ModelChoice,
            PrState, PrStatus, PullRequest, Wait, WakeUp,
        },
        extension::{Kept, Package},
        id::{DeviceId, ProfileId, QuestionId, WaitId},
        profile::Harness,
        thread::Summary,
    };
    use meh_testing::Pretend as _;
    use serde_json::json;

    pub fn summary(title: &str) -> Summary {
        let created = EventKind::Created {
            title: title.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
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
        let rows = |showing: &Showing| sections(&bench.index, showing).remove(0).rows;
        assert_eq!(rows(&showing).len(), 1);
        showing.unsent = BTreeSet::from([quiet, archived]);
        for row in rows(&showing) {
            assert_eq!((row.state, row.says), (State::Failed, "message not sent"));
        }
        assert_eq!(rows(&showing).len(), 2);
    }

    #[test]
    fn a_box_says_what_a_thread_asks_else_what_it_does_and_keeps_its_pull_request() {
        let mut bench = Bench::new();
        let asks = bench.thread("Cart page", |summary| {
            summary.question = Some(QuestionId::made_at(1));
            summary.said = Some("Which empty state?".into());
            summary.pr = Some(pr(7));
        });
        let works = bench.thread("Cart API", |summary| {
            summary.pretend("running", true);
            summary.said = Some("Looking.".into());
            summary.step = Some("Editing prices.ts".into());
        });
        let is_over = bench.thread("Footer", |summary| {
            summary.said = Some("Done.".into());
            summary.step = Some("Editing footer.ts".into());
        });
        let showing = Showing::default();
        let its = |thread| in_a_box(&bench.index, &showing, thread).unwrap();
        assert_eq!(its(asks).detail, "Which empty state?");
        assert_eq!(its(asks).pr.unwrap().words, "#7");
        assert_eq!(its(works).detail, "Editing prices.ts");
        assert_eq!(its(is_over).detail, "");
        assert_eq!(
            in_a_box(&bench.index, &showing, ThreadId::made_at(99)),
            None
        );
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
        let titles = |showing: &Showing| lines(&sections(&bench.index, showing));
        assert_eq!(titles(&showing), ["api-server", "  Top"]);
        showing.open = Some(child);
        assert_eq!(titles(&showing), ["api-server", "  Top", "    Child"]);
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
                sections(&bench.index, showing).remove(0).rows.len()
            };
            let mut showing = Showing::default();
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
        let sections = sections(&bench.index, &Showing::default());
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
        let listed = bench.index.threads.get_mut(&below).unwrap();
        listed.changes(|s| s.pretend("running", false));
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
                format!("{}{}{folded}", "  ".repeat(row.depth), row.title)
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
            with_others(&["Top", "  Child", "    Grandchild", "  Beside"]),
            "a family folds as one"
        );
        assert_eq!(
            shown(&bench, below, &[top]),
            with_others(&["Top (folded)", "  Child", "    Grandchild"]),
            "not what you're reading"
        );
        let listed = bench.index.threads.get_mut(&below).unwrap();
        listed.changes(|s| s.question = Some(QuestionId::made_at(1)));
        assert_eq!(
            shown(&bench, other, &[top]),
            with_others(&["Top (folded)", "  Child", "    Grandchild"]),
            "nor what needs you"
        );
        for listed in bench.index.threads.values_mut() {
            listed.changes(|s| {
                s.pretend("running", false);
                s.question = None;
            });
        }
        assert_eq!(
            shown(&bench, top, &[top]),
            ["Other", "Top"],
            "with nothing under it, there's nothing to unfold"
        );
    }

    #[test]
    fn a_folded_thread_has_the_most_urgent_mark_it_hides() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Child", |s| {
            s.parent = Some(top);
            s.pretend("running", true);
        });
        let mut showing = Showing::default();
        let first = |bench: &Bench, showing: &Showing| {
            sections(&bench.index, showing).remove(0).rows.remove(0)
        };
        assert_eq!(first(&bench, &showing).state, State::Quiet);
        showing.folded_threads = [top].into();
        let folded = first(&bench, &showing);
        assert_eq!((folded.state, folded.is_working), (State::Working, true));
        assert_eq!(folded.says, "running");
        assert!(!folded.goes_on, "nothing hangs from it");
        let listed = bench.index.threads.get_mut(&top).unwrap();
        listed.changes(|s| s.question = Some(QuestionId::made_at(1)));
        assert_eq!(first(&bench, &showing).state, State::NeedsYou);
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
        assert_eq!(lines(&sections(&bench.index, &showing)), expected);
        showing.open = Some(old);
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
            expected,
            "reading one doesn't bring it back"
        );
        showing.folded = [bench.project, new].into();
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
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
        let folded = |showing: &Showing| sections(&bench.index, showing);
        assert_eq!(lines(&folded(&showing)), ["api-server (folded)"]);

        showing.open = Some(top);
        let sections = folded(&showing);
        assert_eq!(lines(&sections), ["api-server (folded)", "  Top"]);
        assert!(
            !sections[0].rows[0].can_fold,
            "its subthreads are away already"
        );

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
            let hidden = sections(&bench.index, showing).remove(0).hides;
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
                "  Other"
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
                is_left: false,
                helper: None,
            }];
        });
        bench.thread("Out", |s| {
            s.pinned = true;
            s.pretend("paused_until_ms", 1);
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
                ("Out", None),
                ("Tests", Some("api-server"))
            ]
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
        let mut showing = Showing::default();
        let titles = |showing: &Showing| lines(&sections(&bench.index, showing));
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
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Orphan"]
        );
    }

    #[test]
    fn running_on_a_lost_computer_says_so() {
        let mut bench = Bench::new();
        bench.thread("Working", |s| s.pretend("running", true));
        bench.device_is(|info| info.online = false);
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
            let row = row(&bench.index, &Showing::default(), thread);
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
            row(&bench.index, &Showing::default(), thread).detail
        };
        assert_eq!(says(Awaited::Time), words::clock(9));
        assert_eq!(says(Awaited::Checks { pr: None }), "");
        assert_eq!(says(Awaited::Threads { threads: vec![] }), "");
    }

    #[test]
    fn a_row_keeps_its_pull_requests_and_a_word_only_takes_the_place_of_the_number() {
        let mut bench = Bench::new();
        let mut shown = |change: &dyn Fn(&mut Summary)| {
            let thread = bench.thread("t", |s| {
                s.pr = Some(pr(239));
                change(s);
            });
            let row = row(&bench.index, &Showing::default(), thread);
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
        let its = (Some(239), "#239".to_owned());
        assert_eq!(shown(&|_| {}), its);
        assert_eq!(shown(&|s| s.pretend("running", true)), its);
        assert_eq!(shown(&waits(Awaited::Checks { pr: None })), its);
        assert_eq!(shown(&waits(Awaited::Review { pr: None })), its);
        assert_eq!(shown(&waits(Awaited::Threads { threads: vec![] })), its);
        let tries_again = |s: &mut Summary| {
            s.pretend("paused_until_ms", 9);
            s.pretend("auto_resume", true);
            s.pretend("cut_off", CutOff::Meh);
        };
        assert_eq!(shown(&tries_again), its);
        assert_eq!(shown(&waits(Awaited::Time)), (Some(239), words::clock(9)));
        let had_another = |s: &mut Summary| s.other_prs = vec![pr(7)];
        assert_eq!(shown(&had_another), (Some(239), "2".to_owned()));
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
            let row = row(&bench.index, &Showing::default(), red);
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
            bench.index.threads.get_mut(&turn).unwrap().changes(change);
            assert_eq!(
                lines(&sections(&bench.index, &Showing::default())),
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
            let row = row(&bench.index, &Showing::default(), thread);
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
            let row = row(&bench.index, &Showing::default(), thread);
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
}
