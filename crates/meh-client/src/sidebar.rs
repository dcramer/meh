use crate::{project_name, words};
use meh_link::api::{Index, Listed};
use meh_proto::{
    event::{BackgroundTask, Checks},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::{Mark, Summary},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Now,
    Pinned,
    Project(ProjectId),
}

impl Group {
    pub fn project(self) -> Option<ProjectId> {
        match self {
            Self::Project(project) => Some(project),
            Self::Now | Self::Pinned => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub group: Group,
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
    pub detail: String,
    pub news: Option<String>,
    pub background: Option<InBackground>,
    pub folded: usize,
    pub unfolded: bool,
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
    pub unfolded: BTreeSet<ThreadId>,
    pub archived: BTreeSet<ProjectId>,
}

pub fn sections(index: &Index, showing: &Showing) -> Vec<Section> {
    let families = families(index);
    let mut now = vec![];
    let mut pinned = vec![];
    let mut by_project: BTreeMap<ProjectId, Vec<ThreadId>> = BTreeMap::new();
    let mut archived: BTreeMap<ProjectId, usize> = BTreeMap::new();
    for (&top, below) in families.iter().rev() {
        let listed = &index.threads[&top];
        let summary = &listed.summary;
        if summary.archived.is_some() {
            *archived.entry(listed.project).or_default() += 1;
            if !showing.archived.contains(&listed.project) && showing.open != Some(top) {
                continue;
            }
        }
        let urgency = below.iter().chain([&top]).filter_map(|id| {
            let summary = &index.threads[id].summary;
            urgency(summary).filter(|_| summary.archived.is_none())
        });
        if summary.archived.is_some() {
            by_project.entry(listed.project).or_default().push(top);
        } else if let Some(most) = urgency.min() {
            now.push((most, top));
        } else if summary.pinned {
            pinned.push(top);
        } else {
            by_project.entry(listed.project).or_default().push(top);
        }
    }

    now.sort_by_key(|(urgency, _)| *urgency);
    let now = now.into_iter().map(|(_, top)| top).collect();
    let rows = |tops: Vec<ThreadId>, group: Group| -> Vec<Row> {
        let family = |top| family_rows(index, showing, top, &families[&top], group);
        tops.into_iter().flat_map(family).collect()
    };
    let mut sections = vec![];
    for (group, name, tops) in [(Group::Now, "Now", now), (Group::Pinned, "Pinned", pinned)] {
        let rows = rows(tops, group);
        if !rows.is_empty() {
            sections.push(Section {
                group,
                name: name.into(),
                rows,
                archived: 0,
            });
        }
    }
    for (&project, shared) in &index.state.projects {
        let group = Group::Project(project);
        sections.push(Section {
            group,
            name: shared.name.clone(),
            rows: rows(by_project.remove(&project).unwrap_or_default(), group),
            archived: archived.get(&project).copied().unwrap_or(0),
        });
    }
    sections
}

fn urgency(summary: &Summary) -> Option<(u8, u64)> {
    match summary.mark() {
        Mark::NeedsYou => Some((0, summary.waiting_since_ms.unwrap_or_default())),
        Mark::Failed => Some((1, 0)),
        Mark::Running => Some((2, 0)),
        Mark::Done | Mark::Paused | Mark::Waiting | Mark::Idle => None,
    }
}

fn news(index: &Index, listed: &Listed) -> Option<String> {
    let summary = &listed.summary;
    let said = || summary.said.clone();
    match summary.mark() {
        Mark::NeedsYou if summary.question.is_some() => {
            Some(said().unwrap_or_else(|| "Has a question for you".into()))
        }
        Mark::NeedsYou => summary.sign_in.clone(),
        Mark::Failed if summary.failed => {
            Some(said().unwrap_or_else(|| "The last turn failed".into()))
        }
        Mark::Failed => summary.pr.as_ref().map(|pr| {
            let what = match (pr.checks == Checks::Failing, pr.changes_requested) {
                (true, true) => "Checks failed and changes requested",
                (true, false) => "Checks failed",
                (false, _) => "Changes requested",
            };
            format!("{what} on #{}", pr.number)
        }),
        Mark::Running if !is_online(index, listed) => Some("Its device is offline".into()),
        Mark::Running if !summary.running => what_runs(&summary.background),
        Mark::Running => {
            let doing = said().or_else(|| summary.step.clone());
            Some(doing.unwrap_or_else(|| "Working".into()))
        }
        Mark::Done | Mark::Paused | Mark::Waiting | Mark::Idle => None,
    }
}

fn what_runs(tasks: &[BackgroundTask]) -> Option<String> {
    let first = &tasks.first()?.subject;
    Some(match tasks.len() - 1 {
        0 => first.clone(),
        more => format!("{first}, and {more} more"),
    })
}

fn in_background(index: &Index, listed: &Listed) -> Option<InBackground> {
    let summary = &listed.summary;
    let first = summary.background.first()?;
    let only_that = summary.mark() == Mark::Running && !summary.running;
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

fn family_rows(
    index: &Index,
    showing: &Showing,
    top: ThreadId,
    below: &[ThreadId],
    group: Group,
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
    let is_now = group == Group::Now;
    let many_projects = index.state.projects.len() > 1;
    if (is_now && many_projects) || (group == Group::Pinned && first.detail.is_empty()) {
        first.detail = project_name(index, index.threads[&top].project);
    }
    if is_now {
        first.news = news(index, &index.threads[&top]);
    }
    let mut rows = vec![first];
    rows.extend(shown.into_iter().map(|id| {
        let mut row = row(index, id, true);
        if matches!(row.mark, Mark::NeedsYou | Mark::Failed) {
            row.news = news(index, &index.threads[&id]);
        }
        row
    }));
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
        news: None,
        background: in_background(index, listed),
        folded: 0,
        unfolded: false,
    }
}

fn detail(index: &Index, listed: &Listed) -> String {
    let summary = &listed.summary;
    if summary.archived.is_some() {
        return "archived".into();
    }
    if summary.is_busy() && !is_online(index, listed) {
        return "offline".into();
    }
    if let Some(until) = summary.paused_until_ms {
        return if summary.auto_resume && summary.tries_again {
            format!("tries at {}", words::clock(until))
        } else if summary.auto_resume {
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

pub fn waiting(index: &Index) -> Vec<ThreadId> {
    let since = |summary: &Summary| {
        summary
            .waiting_since_ms
            .filter(|_| summary.question.is_some() || summary.sign_in.is_some())
    };
    let mut waiting: Vec<_> = index
        .threads
        .iter()
        .filter_map(|(&id, listed)| Some((since(&listed.summary)?, id)))
        .collect();
    waiting.sort();
    waiting.into_iter().map(|(_, id)| id).collect()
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
    AddProject,
    AddComputer,
    Keys,
    Settings(Page),
    Profile(ProfileId),
    Connector(ConnectorId),
    Device(DeviceId),
    ProjectSettings(ProjectId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Profiles,
    Projects,
    Connectors,
    Devices,
}

impl Page {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::Profiles,
        Self::Projects,
        Self::Connectors,
        Self::Devices,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Profiles => "Profiles",
            Self::Projects => "Projects",
            Self::Connectors => "Connectors",
            Self::Devices => "Devices",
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
        event::{Archived, ModelChoice, PrState, PullRequest, Usage},
        id::{DeviceId, ProfileId, QuestionId},
    };

    pub fn summary(title: &str) -> Summary {
        Summary {
            seq: 1,
            title: title.into(),
            profile: ProfileId::made_at(1),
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
            tries_again: false,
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
            sign_in: None,
            said: None,
            step: None,
            background: vec![],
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
                let news = row.news.as_ref();
                lines.extend(news.map(|news| format!("{indent}  \"{news}\"")));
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
        bench.thread("Bump sqlx", |s| s.question = Some(QuestionId::made_at(1)));
        bench.thread("Old", |s| s.archived = Some(Archived::Merged));
        let top = bench.thread("Fix race", |s| s.pr = Some(pr(482)));
        bench.thread("Write test", |s| (s.parent, s.running) = (Some(top), true));
        bench.thread("Find callers", |s| s.parent = Some(top));
        let sections = sections(&bench.index, &Showing::default());
        assert_eq!(
            lines(&sections),
            [
                "Now",
                "  Bump sqlx",
                "    \"Has a question for you\"",
                "  Fix race #482",
                "    Write test",
                "api-server (1 archived)",
                "  Retry on 502s #479",
            ],
        );
        assert_eq!(
            sections[0].rows[1].folded, 1,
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
        bench.thread("Orphan", |s| s.parent = Some(ThreadId::made_at(999)));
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
            [
                "Now",
                "  Working offline",
                "    \"Its device is offline\"",
                "api-server"
            ]
        );
    }

    #[test]
    fn now_is_what_needs_you_then_what_failed_then_what_runs() {
        let mut bench = Bench::new();
        let other = ProjectId::made_at(2);
        let shared = Project {
            name: "web-app".into(),
            ..Project::default()
        };
        bench.index.state.projects.insert(other, shared);
        let ask = |at, said: &'static str| {
            move |s: &mut Summary| {
                (s.question, s.waiting_since_ms) = (Some(QuestionId::made_at(1)), Some(at));
                s.said = Some(said.into());
            }
        };
        bench.thread("Early", ask(10, "Which one?"));
        bench.thread("Late", ask(20, "Fix it?"));
        bench.thread("Stepping", |s| {
            (s.running, s.step) = (true, Some("Running cargo test".into()));
        });
        bench.thread("Testing", |s| {
            let task = |subject: &str| BackgroundTask {
                id: subject.into(),
                subject: subject.into(),
                since_ms: None,
            };
            s.background = vec![task("Run the tests"), task("Build the docs")];
        });
        bench.thread("Talking", |s| {
            (s.running, s.pinned) = (true, true);
            (s.said, s.step) = (Some("Nearly there.".into()), Some("Editing a.rs".into()));
        });
        let red = bench.thread("Red", |s| {
            let checks = Checks::Failing;
            s.pr = Some(PullRequest { checks, ..pr(91) });
        });
        bench.index.threads.get_mut(&red).unwrap().project = other;
        bench.thread("Quiet", |_| {});
        bench.thread("Gone", |s| {
            (s.failed, s.archived) = (true, Some(Archived::ByHand));
        });
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            [
                "Now",
                "  Early api-server",
                "    \"Which one?\"",
                "  Late api-server",
                "    \"Fix it?\"",
                "  Red web-app",
                "    \"Checks failed on #91\"",
                "  Talking api-server",
                "    \"Nearly there.\"",
                "  Testing api-server",
                "    \"Run the tests, and 1 more\"",
                "  Stepping api-server",
                "    \"Running cargo test\"",
                "api-server (1 archived)",
                "  Quiet",
                "web-app",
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
            (s.running, s.background) = (true, vec![tests.clone()]);
        });
        let asks = bench.thread("Asks", |s| {
            s.question = Some(QuestionId::made_at(1));
            s.background = vec![tests.clone()];
        });
        let behind = |index: &Index, id| row(index, id, false).background;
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
    fn a_subthread_that_needs_you_brings_its_family() {
        let mut bench = Bench::new();
        let top = bench.thread("Top", |_| {});
        bench.thread("Other", |_| {});
        bench.thread("Child", |s| {
            (s.parent, s.question) = (Some(top), Some(QuestionId::made_at(1)));
            s.said = Some("Merge it?".into());
        });
        assert_eq!(
            lines(&sections(&bench.index, &Showing::default())),
            [
                "Now",
                "  Top",
                "    Child",
                "      \"Merge it?\"",
                "api-server",
                "  Other"
            ]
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
        assert_eq!(
            jump(&bench.index, "", 10)[0].title,
            "Refactor",
            "most recent first"
        );
    }
}
