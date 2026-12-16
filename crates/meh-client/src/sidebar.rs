//! What the sidebar lists, and in what order (H3 to H5).
//!
//! Rows stay where they are while threads work. Only starting, pinning and archiving
//! a thread move anything, so you never click a row that just jumped.

use crate::{project_name, words};
use meh_link::api::{Index, Listed};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::{Mark, Summary},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// `None` is the Pinned group.
    pub project: Option<ProjectId>,
    pub name: String,
    pub rows: Vec<Row>,
    pub archived: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub thread: ThreadId,
    pub title: String,
    pub mark: Mark,
    pub subthread: bool,
    /// What's said at the end of the row, such as "#482" or "needs you".
    pub detail: String,
    /// Subthreads that finished and aren't shown.
    pub folded: usize,
    pub unfolded: bool,
}

/// What this window has chosen to see.
#[derive(Clone, Debug, Default)]
pub struct Showing {
    pub open: Option<ThreadId>,
    /// Threads whose finished subthreads are listed too.
    pub unfolded: BTreeSet<ThreadId>,
    /// Projects whose archived threads are listed too.
    pub archived: BTreeSet<ProjectId>,
}

pub fn sections(index: &Index, showing: &Showing) -> Vec<Section> {
    let families = families(index);
    let mut pinned = vec![];
    let mut by_project: BTreeMap<ProjectId, Vec<ThreadId>> = BTreeMap::new();
    let mut archived: BTreeMap<ProjectId, usize> = BTreeMap::new();
    // Newest first.
    for (&top, _) in families.iter().rev() {
        let listed = &index.threads[&top];
        let summary = &listed.summary;
        if summary.archived.is_some() {
            *archived.entry(listed.project).or_default() += 1;
            if !showing.archived.contains(&listed.project) && showing.open != Some(top) {
                continue;
            }
        }
        if summary.pinned && summary.archived.is_none() {
            pinned.push(top);
        } else {
            by_project.entry(listed.project).or_default().push(top);
        }
    }

    let rows = |tops: Vec<ThreadId>, name_project: bool| -> Vec<Row> {
        let family = |top| family_rows(index, showing, top, &families[&top], name_project);
        tops.into_iter().flat_map(family).collect()
    };
    let mut sections = vec![];
    if !pinned.is_empty() {
        let rows = rows(pinned, true);
        sections.push(Section {
            project: None,
            name: "Pinned".into(),
            rows,
            archived: 0,
        });
    }
    // Every project, even an empty one, because that's where a new thread goes.
    for (&project, shared) in &index.state.projects {
        sections.push(Section {
            project: Some(project),
            name: shared.name.clone(),
            rows: rows(by_project.remove(&project).unwrap_or_default(), false),
            archived: archived.get(&project).copied().unwrap_or(0),
        });
    }
    sections
}

/// Top-level threads, each with everything under it, however deep (H3).
fn families(index: &Index) -> BTreeMap<ThreadId, Vec<ThreadId>> {
    let mut families: BTreeMap<ThreadId, Vec<ThreadId>> = BTreeMap::new();
    for (&thread, listed) in &index.threads {
        // A thread whose parent was deleted stands on its own.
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

fn family_rows(
    index: &Index,
    showing: &Showing,
    top: ThreadId,
    below: &[ThreadId],
    name_project: bool,
) -> Vec<Row> {
    let unfolded = showing.unfolded.contains(&top);
    let is_going = |id: &ThreadId| {
        let mark = index.threads[id].summary.mark();
        let finished = matches!(mark, Mark::Idle | Mark::Done);
        unfolded || !finished || showing.open == Some(*id)
    };
    let shown: Vec<_> = below.iter().copied().filter(is_going).collect();
    let folded = below.len() - shown.len();
    let mut first = row(index, top, false);
    (first.folded, first.unfolded) = (folded, unfolded && !below.is_empty());
    if name_project && first.detail.is_empty() {
        first.detail = project_name(index, index.threads[&top].project);
    }
    let mut rows = vec![first];
    rows.extend(shown.into_iter().map(|id| row(index, id, true)));
    rows
}

fn row(index: &Index, thread: ThreadId, subthread: bool) -> Row {
    let listed = &index.threads[&thread];
    let summary = &listed.summary;
    Row {
        thread,
        title: summary.title.clone(),
        mark: summary.mark(),
        subthread,
        detail: detail(index, listed),
        folded: 0,
        unfolded: false,
    }
}

/// The one thing most worth saying about a thread (H4).
fn detail(index: &Index, listed: &Listed) -> String {
    let summary = &listed.summary;
    if summary.question.is_some() {
        return "needs you".into();
    }
    if summary.archived.is_some() {
        return "archived".into();
    }
    if summary.running && !is_online(index, listed) {
        return "offline".into();
    }
    if let Some(until) = summary.paused_until_ms {
        return if summary.auto_resume {
            format!("until {}", words::clock(until))
        } else {
            "paused".into()
        };
    }
    if summary.mark() == Mark::Waiting {
        let first = summary.waits.iter().map(|wait| wait.until_ms).min();
        return format!("until {}", words::clock(first.unwrap_or_default()));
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

/// Threads waiting for you, longest first (NV3).
pub fn waiting(index: &Index) -> Vec<ThreadId> {
    let since = |summary: &Summary| {
        summary
            .waiting_since_ms
            .filter(|_| summary.question.is_some())
    };
    let mut waiting: Vec<_> = index
        .threads
        .iter()
        .filter_map(|(&id, listed)| Some((since(&listed.summary)?, id)))
        .collect();
    waiting.sort();
    waiting.into_iter().map(|(_, id)| id).collect()
}

/// Everything ⌘K can go to that has this text in it, best first (NV4).
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub place: Place,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Thread(ThreadId),
    /// A new thread there.
    Project(ProjectId),
    NewThread,
    AddProject,
    AddComputer,
    Usage,
    Settings(Page),
    ProjectSettings(ProjectId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Profiles,
    Projects,
    Devices,
    GitHub,
}

impl Page {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::Profiles,
        Self::Projects,
        Self::Devices,
        Self::GitHub,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Profiles => "Profiles",
            Self::Projects => "Projects",
            Self::Devices => "Devices",
            Self::GitHub => "GitHub",
        }
    }
}

pub fn jump(index: &Index, typed: &str, now: u64) -> Vec<Found> {
    const MOST: usize = 50;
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
        // Archived threads can still be found, after the rest.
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
    for (&id, project) in &index.state.projects {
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
    add(Place::AddProject, "Add a project".into(), "");
    add(Place::AddComputer, "Add a computer".into(), "");
    add(Place::Usage, "Usage".into(), "By profile and project");
    for page in Page::ALL {
        add(
            Place::Settings(page),
            format!("{} settings", page.name()),
            "",
        );
    }

    let typed = typed.trim().to_lowercase();
    let mut matches: Vec<_> = all
        .into_iter()
        .filter_map(|(recent, found)| Some((score(&typed, &found)?, recent, found)))
        .collect();
    matches.sort_by_key(|found| std::cmp::Reverse((found.0, found.1)));
    matches
        .into_iter()
        .map(|(_, _, found)| found)
        .take(MOST)
        .collect()
}

/// Every word typed has to be somewhere. Starting a word counts for more.
fn score(typed: &str, found: &Found) -> Option<u32> {
    let title = found.title.to_lowercase();
    let detail = found.detail.to_lowercase();
    let starts = |text: &str, word: &str| {
        text.match_indices(word).any(|(at, _)| {
            text[..at]
                .chars()
                .next_back()
                .is_none_or(|before| !before.is_alphanumeric())
        })
    };
    let mut score = if !typed.is_empty() && title.starts_with(typed) {
        10
    } else {
        0
    };
    for word in typed.split_whitespace() {
        score += match () {
            () if starts(&title, word) => 4,
            () if title.contains(word) => 2,
            () if starts(&detail, word) => 1,
            () => return None,
        };
    }
    Some(score)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_link::{api::WorkerInfo, shared::Project};
    use meh_proto::{
        event::{Archived, Checks, ModelChoice, PrState, PullRequest, Usage},
        id::{DeviceId, ProfileId, QuestionId},
    };

    pub fn summary(title: &str) -> Summary {
        Summary {
            seq: 1,
            title: title.into(),
            profile: ProfileId::new(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
            running: false,
            question: None,
            waiting_since_ms: None,
            paused_until_ms: None,
            auto_resume: false,
            failed: false,
            pr: None,
            usage: Usage::default(),
            last_active_ms: 0,
            pinned: false,
            archived: None,
            archived_at_ms: None,
            restored: false,
            due: false,
            waits: vec![],
        }
    }

    pub struct Bench {
        pub index: Index,
        pub worker: DeviceId,
        pub project: ProjectId,
        next: u64,
    }

    impl Bench {
        pub fn new() -> Self {
            let (worker, project) = (DeviceId::new(1), ProjectId::new(1));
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

        pub fn thread(&mut self, title: &str, change: impl FnOnce(&mut Summary)) -> ThreadId {
            self.next += 1;
            let id = ThreadId::new(self.next);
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

    fn lines(sections: &[Section]) -> Vec<String> {
        let mut lines = vec![];
        for section in sections {
            let archived = if section.archived > 0 {
                format!(" ({} archived)", section.archived)
            } else {
                String::new()
            };
            lines.push(format!("{}{archived}", section.name));
            for row in &section.rows {
                let indent = if row.subthread { "    " } else { "  " };
                lines.push(
                    format!("{indent}{} {}", row.title, row.detail)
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
            number,
            url: String::new(),
            state,
            checks,
            changes_requested: false,
        }
    }

    #[test]
    fn threads_are_listed_under_projects_with_the_one_thing_worth_saying() {
        let mut bench = Bench::new();
        bench.thread("Retry on 502s", |s| s.pr = Some(pr(479)));
        bench.thread("Bump sqlx", |s| s.question = Some(QuestionId::new(1)));
        bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        let top = bench.thread("Fix race", |s| s.pr = Some(pr(482)));
        bench.thread("Write test", |s| (s.parent, s.running) = (Some(top), true));
        bench.thread("Find callers", |s| s.parent = Some(top));
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(
            lines(&sections),
            [
                "api-server (1 archived)",
                "  Fix race #482",
                "    Write test",
                "  Bump sqlx needs you",
                "  Retry on 502s #479"
            ],
        );
        assert_eq!(
            sections[0].rows[0].folded, 1,
            "a finished subthread is out of the way"
        );
    }

    #[test]
    fn finished_and_archived_threads_come_back_when_asked_for() {
        let mut bench = Bench::new();
        let old = bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Child", |s| s.parent = Some(top));
        bench.thread("Grandchild", |s| s.parent = Some(child));
        let mut showing = Showing {
            unfolded: [top].into(),
            ..Showing::default()
        };
        let expected = [
            "api-server (1 archived)",
            "  Top",
            "    Child",
            "    Grandchild",
        ];
        assert_eq!(
            lines(&sections(&bench.index, &showing)),
            expected,
            "deeper ones indent no further"
        );
        showing.open = Some(old);
        assert!(lines(&sections(&bench.index, &showing)).contains(&"  Old archived".to_owned()));
    }

    #[test]
    fn pinned_threads_come_first_with_their_project() {
        let mut bench = Bench::new();
        bench.thread("Hunt", |s| s.pinned = true);
        bench.thread("Other", |_| {});
        let shown = lines(&sections(&bench.index, &Showing::default()));
        assert_eq!(
            shown,
            ["Pinned", "  Hunt api-server", "api-server", "  Other"]
        );
    }

    #[test]
    fn a_thread_without_its_parent_still_shows() {
        let mut bench = Bench::new();
        bench.thread("Orphan", |s| s.parent = Some(ThreadId::new(999)));
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Orphan"]
        );
    }

    #[test]
    fn running_on_a_lost_computer_says_so() {
        let mut bench = Bench::new();
        bench.thread("Working", |s| s.running = true);
        bench.index.workers.get_mut(&bench.worker).unwrap().online = false;
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            ["api-server", "  Working offline"]
        );
    }

    #[test]
    fn whoever_waited_longest_is_first() {
        let mut bench = Bench::new();
        let ask = |at| {
            move |s: &mut Summary| {
                (s.question, s.waiting_since_ms) = (Some(QuestionId::new(1)), Some(at))
            }
        };
        let late = bench.thread("late", ask(20));
        let early = bench.thread("early", ask(10));
        assert_eq!(waiting(&bench.index), [early, late]);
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
        assert_eq!(places("usage"), [Place::Usage]);
        assert_eq!(places("zebra"), []);
        assert_eq!(
            jump(&bench.index, "", 10)[0].title,
            "Refactor",
            "most recent first"
        );
    }
}
