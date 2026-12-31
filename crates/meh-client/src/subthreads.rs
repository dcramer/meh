use crate::{
    formatting, harness, permissions,
    project_icon::{self, ProjectIcon},
    project_name,
    pull_request::Together,
    sidebar,
    system::{System, device_icon},
    target_elsewhere,
};
use meh_link::{
    api::{Index, Listed, ancestors},
    thread_search,
};
use meh_proto::{
    id::ThreadId,
    thread::{Needs, State, Summary, ThreadTarget, Went},
};
use serde::Serialize;
use std::{
    cell::OnceCell,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

pub const MOST_IN_OVERVIEW: usize = 5;
pub const MOST_DONE: usize = 3;
pub const MOST_DONE_WHEN_IDLE: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadDevice"))]
pub struct SubthreadDevice {
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadProfile"))]
pub struct SubthreadProfile {
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadProject"))]
pub struct SubthreadProject {
    pub name: String,
    pub icon: ProjectIcon,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubthreadNow"))]
pub struct Now {
    pub title: String,
    pub began_ms: u64,
    pub state: State,
    pub is_working: bool,
    pub is_away: bool,
    pub asks: Option<String>,
    pub device: Option<SubthreadDevice>,
    pub profile: Option<SubthreadProfile>,
    pub project: Option<SubthreadProject>,
    pub pr: Option<Together>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    NeedsYou,
    Working,
    Failed,
    Done,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::Failed => "Failed",
            Self::Done => "Done",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Working => "working",
            Self::Failed => "failed",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub thread: ThreadId,
    pub title: String,
    pub group: Group,
    pub state: State,
    pub says: &'static str,
    pub asks: Option<String>,
    pub age: String,
    pub pr: Option<Together>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub rows: Vec<Row>,
    pub total: usize,
    pub all: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpaceSection {
    pub groups: Vec<Grouped>,
    pub total: usize,
    pub all: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grouped {
    pub group: Group,
    pub name: &'static str,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct All {
    pub total: usize,
    pub search: String,
    pub groups: Vec<Grouped>,
    pub says: Option<String>,
}

struct PromotedNeed {
    is_descendant: bool,
    since_ms: u64,
    from: ThreadId,
    asks: Option<String>,
}

impl PromotedNeed {
    fn rank(&self) -> (bool, u64, ThreadId) {
        (self.is_descendant, self.since_ms, self.from)
    }
}

fn needs_by_child(index: &Index, parent: ThreadId) -> BTreeMap<ThreadId, PromotedNeed> {
    let mut needs: BTreeMap<ThreadId, PromotedNeed> = BTreeMap::new();
    let parent_of = |id| index.threads.get(&id)?.summary.parent;
    for (&id, listed) in &index.threads {
        if crate::automations::is_unpromoted_run(listed)
            || listed.status.state() != State::NeedsYou
            || listed.summary.archived.is_some()
        {
            continue;
        }
        let mut child = id;
        let mut found = false;
        for ancestor in ancestors(id, parent_of) {
            if ancestor == parent {
                found = true;
                break;
            }
            child = ancestor;
        }
        if !found {
            continue;
        }
        let next = PromotedNeed {
            is_descendant: child != id,
            since_ms: listed
                .status
                .needs_since_ms
                .unwrap_or(listed.summary.last_active_ms),
            from: id,
            asks: asks(index, id, listed),
        };
        let replace = needs.get(&child).is_none_or(|had| next.rank() < had.rank());
        if replace {
            needs.insert(child, next);
        }
    }
    needs
}
pub fn of(index: &Index, parent: ThreadId) -> BTreeMap<ThreadId, Now> {
    let Some(its) = index.threads.get(&parent) else {
        return BTreeMap::new();
    };
    let promoted = needs_by_child(index, parent);
    let project_icons = OnceCell::new();
    let device_elsewhere = |listed: &Listed| {
        let device = index.state.devices.get(&listed.worker)?;
        if listed.worker == its.worker {
            return None;
        }
        let icon = device_icon(index, listed.worker, System::of(index, listed.worker)).to_owned();
        Some(SubthreadDevice {
            name: device.name.clone(),
            icon,
        })
    };
    let profile_elsewhere = |summary: &Summary| {
        if summary.profile == its.summary.profile {
            return None;
        }
        let profile = index.state.profiles.get(&summary.profile)?;
        let agent = profile.harness.short_name();
        let name = if profile.name.is_empty() {
            agent.to_owned()
        } else if profile.name.eq_ignore_ascii_case(agent)
            || profile.name.eq_ignore_ascii_case(profile.harness.name())
        {
            profile.name.clone()
        } else {
            format!("{agent} ({})", profile.name)
        };
        Some(SubthreadProfile {
            name,
            icon: harness::agent_icon(profile.harness),
        })
    };
    let project_elsewhere = |id: ThreadId| {
        let target = target_elsewhere(index, id)?;
        let name = project_name(index, target);
        let icon = match target {
            ThreadTarget::Project(project_id) => project_icons
                .get_or_init(|| project_icon::all(&index.state.projects))
                .get(&project_id)
                .cloned()
                .unwrap_or_else(|| ProjectIcon::fallback(&name)),
            ThreadTarget::Chat(_) => ProjectIcon::Chat,
            ThreadTarget::Space(_) => return None,
        };
        Some(SubthreadProject { name, icon })
    };
    index
        .threads
        .iter()
        .filter(|(_, listed)| {
            !crate::automations::is_unpromoted_run(listed) && listed.summary.parent == Some(parent)
        })
        .map(|(id, listed)| {
            let summary = &listed.summary;
            let status_state = listed.status.state();
            let (state, asks) = match promoted.get(id) {
                Some(need) if status_state != State::NeedsYou => {
                    (State::NeedsYou, need.asks.clone())
                }
                _ => (status_state, asks(index, *id, listed)),
            };
            let now = Now {
                title: summary.title.clone(),
                began_ms: id.created_ms(),
                state,
                is_working: listed.status.moves(),
                is_away: listed.status.is_away,
                asks,
                device: device_elsewhere(listed),
                profile: profile_elsewhere(summary),
                project: project_elsewhere(*id),
                pr: Together::of(summary),
            };
            (*id, now)
        })
        .collect()
}

fn panel_row(
    id: ThreadId,
    listed: &Listed,
    promoted: Option<&PromotedNeed>,
    unsent: &BTreeSet<ThreadId>,
    now: u64,
) -> (Row, u64) {
    let summary = &listed.summary;
    let has_unsent = unsent.contains(&id);
    let status_state = listed.status.state();
    let (group, state, says, asks, order_ms) = if let Some(need) = promoted {
        let says = if status_state == State::NeedsYou {
            sidebar::says(&listed.status)
        } else {
            "needs you"
        };
        (
            Group::NeedsYou,
            State::NeedsYou,
            says,
            need.asks.clone(),
            need.since_ms,
        )
    } else if has_unsent {
        let group = match status_state {
            State::Working | State::Later => Group::Working,
            _ => over(true, summary),
        };
        (
            group,
            State::Failed,
            "message not sent",
            None,
            summary.last_active_ms,
        )
    } else if status_state == State::Working {
        (
            Group::Working,
            State::Working,
            sidebar::says(&listed.status),
            None,
            summary.last_active_ms,
        )
    } else if status_state == State::Later {
        (
            Group::Working,
            State::Later,
            sidebar::says(&listed.status),
            None,
            summary.last_active_ms,
        )
    } else {
        let failed = listed.status.went == Went::Failed;
        let state = if failed { State::Failed } else { State::Quiet };
        let says = if failed { "failed" } else { "" };
        (
            over(failed, summary),
            state,
            says,
            None,
            summary.last_active_ms,
        )
    };
    let age = if listed.status.is_away {
        "offline".to_owned()
    } else if summary.last_active_ms > 0 {
        formatting::age(summary.last_active_ms, now)
    } else {
        String::new()
    };
    let row = Row {
        thread: id,
        title: summary.title.clone(),
        group,
        state,
        says,
        asks,
        age,
        pr: Together::of(summary),
    };
    (row, order_ms)
}

fn over(has_failed: bool, summary: &Summary) -> Group {
    match has_failed && summary.archived.is_none() {
        true => Group::Failed,
        false => Group::Done,
    }
}

fn sort_needs_you(rows: &mut [(Row, u64)]) {
    rows.sort_unstable_by_key(|(row, since_ms)| (*since_ms, row.thread));
}

fn sort_working(rows: &mut [(Row, u64)]) {
    rows.sort_unstable_by_key(|(row, active_ms)| {
        (
            row.state == State::Later,
            Reverse(*active_ms),
            Reverse(row.thread),
        )
    });
}

fn sort_newest_first(rows: &mut [(Row, u64)]) {
    rows.sort_unstable_by_key(|(row, active_ms)| (Reverse(*active_ms), Reverse(row.thread)));
}

pub fn section(
    index: &Index,
    parent: ThreadId,
    unsent: &BTreeSet<ThreadId>,
    now: u64,
) -> Option<Section> {
    if !index.threads.contains_key(&parent) {
        return None;
    }
    let promoted = needs_by_child(index, parent);
    let mut total = 0;
    let mut needs = vec![];
    let mut working = vec![];
    for (&id, listed) in &index.threads {
        if crate::automations::is_unpromoted_run(listed) || listed.summary.parent != Some(parent) {
            continue;
        }
        total += 1;
        let (row, order_ms) = panel_row(id, listed, promoted.get(&id), unsent, now);
        match row.group {
            Group::NeedsYou => needs.push((row, order_ms)),
            Group::Working => working.push((row, order_ms)),
            Group::Failed | Group::Done => {}
        }
    }
    if total == 0 {
        return None;
    }
    sort_needs_you(&mut needs);
    sort_working(&mut working);
    let mut rows: Vec<_> = needs
        .into_iter()
        .chain(working)
        .take(MOST_IN_OVERVIEW)
        .map(|(row, _)| row)
        .collect();
    rows.shrink_to_fit();
    let all = (total > rows.len()).then(|| format!("All {total}"));
    Some(Section { rows, total, all })
}

pub fn space_section(
    index: &Index,
    parent: ThreadId,
    unsent: &BTreeSet<ThreadId>,
    now: u64,
) -> Option<SpaceSection> {
    if !index.threads.contains_key(&parent) {
        return None;
    }
    let promoted = needs_by_child(index, parent);
    let mut total = 0;
    let mut needs = vec![];
    let mut working = vec![];
    let mut failed = vec![];
    let mut done = vec![];
    for (&id, listed) in &index.threads {
        if crate::automations::is_unpromoted_run(listed) || listed.summary.parent != Some(parent) {
            continue;
        }
        total += 1;
        let (row, order_ms) = panel_row(id, listed, promoted.get(&id), unsent, now);
        match row.group {
            Group::NeedsYou => needs.push((row, order_ms)),
            Group::Working => working.push((row, order_ms)),
            Group::Failed => failed.push((row, order_ms)),
            Group::Done if listed.summary.archived.is_none() => done.push((row, order_ms)),
            Group::Done => {}
        }
    }
    sort_needs_you(&mut needs);
    sort_working(&mut working);
    sort_newest_first(&mut failed);
    sort_newest_first(&mut done);
    let needs_rows: Vec<_> = needs
        .into_iter()
        .take(MOST_IN_OVERVIEW)
        .map(|(row, _)| row)
        .collect();
    let working_cap = MOST_IN_OVERVIEW.saturating_sub(needs_rows.len());
    let working_rows: Vec<_> = working
        .into_iter()
        .take(working_cap)
        .map(|(row, _)| row)
        .collect();
    let active_shown = needs_rows.len() + working_rows.len();
    let done_cap = if active_shown == 0 {
        MOST_DONE_WHEN_IDLE
    } else {
        MOST_DONE
    };
    let done_rows: Vec<_> = done
        .into_iter()
        .take(done_cap)
        .map(|(row, _)| row)
        .collect();
    let failed_rows = failed.into_iter().map(|(row, _)| row).collect();
    let groups: Vec<_> = [
        (Group::NeedsYou, needs_rows),
        (Group::Working, working_rows),
        (Group::Failed, failed_rows),
        (Group::Done, done_rows),
    ]
    .into_iter()
    .filter(|(_, rows)| !rows.is_empty())
    .map(|(group, rows)| Grouped {
        group,
        name: group.name(),
        rows,
    })
    .collect();
    if groups.is_empty() {
        return None;
    }
    let shown: usize = groups.iter().map(|group| group.rows.len()).sum();
    let all = (total > shown).then(|| format!("All {total}"));
    Some(SpaceSection { groups, total, all })
}

pub fn all(
    index: &Index,
    parent: ThreadId,
    unsent: &BTreeSet<ThreadId>,
    words: &str,
    now: u64,
) -> All {
    if !index.threads.contains_key(&parent) {
        return All::default();
    }
    let promoted = needs_by_child(index, parent);
    let typed = words.trim();
    let mut total = 0;
    let mut needs = vec![];
    let mut working = vec![];
    let mut failed = vec![];
    let mut done = vec![];
    for (&id, listed) in &index.threads {
        if crate::automations::is_unpromoted_run(listed) || listed.summary.parent != Some(parent) {
            continue;
        }
        total += 1;
        let (row, order_ms) = panel_row(id, listed, promoted.get(&id), unsent, now);
        if !typed.is_empty()
            && thread_search::score(typed, &row.title, row.asks.as_deref().unwrap_or("")).is_none()
        {
            continue;
        }
        match row.group {
            Group::NeedsYou => needs.push((row, order_ms)),
            Group::Working => working.push((row, order_ms)),
            Group::Failed => failed.push((row, order_ms)),
            Group::Done => done.push((row, order_ms)),
        }
    }
    sort_needs_you(&mut needs);
    sort_working(&mut working);
    sort_newest_first(&mut failed);
    sort_newest_first(&mut done);
    let groups: Vec<_> = [
        (Group::NeedsYou, needs),
        (Group::Working, working),
        (Group::Failed, failed),
        (Group::Done, done),
    ]
    .into_iter()
    .filter(|(_, rows)| !rows.is_empty())
    .map(|(group, rows)| Grouped {
        group,
        name: group.name(),
        rows: rows.into_iter().map(|(row, _)| row).collect(),
    })
    .collect();
    let says = groups.is_empty().then(|| {
        if typed.is_empty() {
            "No subthreads.".to_owned()
        } else {
            "Nothing found".to_owned()
        }
    });
    let search = format!(
        "Search {total} {}",
        if total == 1 {
            "subthread"
        } else {
            "subthreads"
        }
    );
    All {
        total,
        search,
        groups,
        says,
    }
}

pub(crate) fn asks(index: &Index, thread: ThreadId, listed: &Listed) -> Option<String> {
    let summary = &listed.summary;
    let needs = listed.status.needs?;
    let permission = permissions::waiting_title(index, thread);
    if let Some(title) = permission.filter(|_| needs != Needs::SignIn) {
        return Some(title.to_owned());
    }
    match needs {
        Needs::Answer => summary.said.clone(),
        Needs::SignIn => summary.sign_in.clone(),
        Needs::Message => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::{
        event::{Awaited, Wait},
        id::{DeviceId, PermissionId, QuestionId, WaitId},
    };
    use meh_testing::PatchSummary as _;
    use serde_json::json;

    #[test]
    fn a_thread_asks_for_a_permission_before_its_question() {
        let mut bench = Bench::new();
        let question = QuestionId::made_at(1);
        let thread = bench.thread("a", |summary| {
            (summary.question, summary.said) = (Some(question), Some("Which one?".into()));
        });
        let asked = |bench: &Bench| asks(&bench.index, thread, &bench.index.threads[&thread]);
        assert_eq!(asked(&bench).as_deref(), Some("Which one?"));
        let request = json!({"thread": thread, "state": "waiting",
            "scopes": ["admin"], "format": 1, "title": "Add Toy?"});
        let request = serde_json::from_value(request).unwrap();
        bench
            .index
            .permissions
            .insert(PermissionId::made_at(1), request);
        assert_eq!(asked(&bench).as_deref(), Some("Add Toy?"));
    }

    #[test]
    fn nested_subthreads_list_their_children() {
        let mut bench = Bench::new();
        let parent = bench.thread("Release", |_| {});
        let child = bench.thread("Build", |s| {
            s.parent = Some(parent);
            s.patch("running", true);
        });
        let nested = bench.thread("Test", |s| {
            s.parent = Some(child);
            s.patch("running", true);
        });
        let index = &bench.index;
        let unsent = BTreeSet::new();
        assert_eq!(
            section(index, parent, &unsent, 0).unwrap().rows[0].thread,
            child
        );
        assert_eq!(
            section(index, child, &unsent, 0).unwrap().rows[0].thread,
            nested
        );
        assert!(section(index, nested, &unsent, 0).is_none());
    }

    #[test]
    fn a_subthread_says_what_it_asks_and_where_it_is_only_when_thats_elsewhere() {
        let mut bench = Bench::new();
        let mac = DeviceId::made_at(2);
        for (id, name) in [(bench.worker, "desk"), (mac, "mac-mini")] {
            let key = DeviceKey::generate().public();
            let device = Device::new(name.into(), DeviceKind::Computer, key);
            bench.index.state.devices.insert(id, device);
        }
        bench.index.workers.insert(
            mac,
            meh_link::api::WorkerInfo {
                system: "macos".into(),
                ..meh_link::api::WorkerInfo::default()
            },
        );
        let codex = meh_proto::id::ProfileId::made_at(2);
        let claude_work = meh_proto::id::ProfileId::made_at(3);
        bench.index.state.profiles.insert(
            codex,
            meh_link::shared::Profile {
                name: "Codex".into(),
                harness: meh_proto::profile::Harness::Codex,
                account: meh_proto::profile::Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: None,
            },
        );
        bench.index.state.profiles.insert(
            claude_work,
            meh_link::shared::Profile {
                name: "Work".into(),
                harness: meh_proto::profile::Harness::ClaudeCode,
                account: meh_proto::profile::Account::Subscription {
                    email: None,
                    plan: None,
                    organization: None,
                },
                group: None,
            },
        );
        let parent = bench.thread("Release", |_| {});
        let here = bench.thread("Linux", |summary| {
            summary.parent = Some(parent);
            summary.patch("running", true);
            summary.said = Some("Looking.".into());
        });
        let there = bench.thread("macOS", |summary| {
            summary.parent = Some(parent);
            summary.profile = codex;
            summary.question = Some(QuestionId::made_at(1));
            summary.said = Some("Which certificate?".into());
        });
        let signed_out = bench.thread("Windows", |summary| {
            summary.parent = Some(parent);
            summary.profile = claude_work;
            summary.sign_in = Some("Sign in to Claude again".into());
        });
        let both = bench.thread("iOS", |summary| {
            summary.parent = Some(parent);
            summary.question = Some(QuestionId::made_at(2));
            summary.said = Some("Which phone?".into());
            summary.sign_in = Some("Sign in to Codex again".into());
        });
        let other = bench.thread("Another", |_| {});
        let web = bench.another_project("web");
        let its = bench.index.threads.get_mut(&there).unwrap();
        (its.worker, its.target) = (mac, web.into());

        let now = of(&bench.index, parent);
        assert_eq!(now.len(), 4);
        let told = |id| serde_json::to_value(&now[&id]).unwrap();
        assert_eq!(
            told(here),
            json!({"title": "Linux", "began_ms": here.created_ms(), "state": "working", "is_working": true, "is_away": false, "asks": null, "device": null, "profile": null, "project": null, "pr": null})
        );
        assert_eq!(
            told(there),
            json!({
                "title": "macOS",
                "began_ms": there.created_ms(),
                "state": "needs_you",
                "is_working": false,
                "is_away": false,
                "asks": "Which certificate?",
                "device": {"name": "mac-mini", "icon": "system-mac"},
                "profile": {"name": "Codex", "icon": "agent-codex"},
                "project": {"name": "web", "icon": {"kind": "monogram", "label": "W", "tint": project_icon::tint_of("web")}},
                "pr": null
            })
        );
        assert_eq!(told(signed_out)["asks"], "Sign in to Claude again");
        assert_eq!(
            told(signed_out)["profile"],
            json!({"name": "Claude (Work)", "icon": "agent-claude"})
        );
        assert_eq!(told(both)["asks"], "Sign in to Codex again");
        assert!(of(&bench.index, other).is_empty());

        bench.index.state.projects.get_mut(&web).unwrap().icon =
            Some(meh_link::shared::ProjectIconOverride {
                label: Some("wb".into()),
                tint: Some(2),
                image: Some(meh_link::icons::Icon {
                    sum: "abc123".into(),
                    fades_on_dark: true,
                    fades_on_light: false,
                }),
            });
        let with_icon = of(&bench.index, parent);
        assert_eq!(
            serde_json::to_value(&with_icon[&there].project).unwrap(),
            json!({
                "name": "web",
                "icon": {
                    "kind": "monogram",
                    "label": "WB",
                    "tint": 2,
                    "image": {
                        "sum": "abc123",
                        "fades_on_dark": true,
                        "fades_on_light": false,
                    },
                },
            })
        );
    }

    #[test]
    fn overview_shows_at_most_five_active_children_with_needs_you_first_and_all() {
        let mut bench = Bench::new();
        let now = 20 * 60_000;
        let unsent = BTreeSet::new();
        let parent = bench.thread("Parent", |_| {});
        assert_eq!(section(&bench.index, parent, &unsent, now), None);

        let done = bench.thread("Done one", |s| {
            s.parent = Some(parent);
            s.last_active_ms = now - 5 * 60_000;
        });
        let sec = section(&bench.index, parent, &unsent, now).unwrap();
        assert!(sec.rows.is_empty());
        assert_eq!(sec.all.as_deref(), Some("All 1"));

        let ask = bench.thread("Asks", |s| {
            s.parent = Some(parent);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Should -0 C print as 0 C?".into());
            s.waiting_since_ms = Some(now - 3 * 60_000);
            s.last_active_ms = now - 3 * 60_000;
        });
        let mut working_ids = vec![];
        for i in 0..5 {
            let id = bench.thread(&format!("Work {i}"), |s| {
                s.parent = Some(parent);
                s.patch("running", true);
                s.last_active_ms = now - (i + 1) * 60_000;
            });
            working_ids.push(id);
        }
        let sec = section(&bench.index, parent, &unsent, now).unwrap();
        assert_eq!(sec.total, 7);
        assert_eq!(sec.rows.len(), 5);
        assert_eq!(sec.rows[0].thread, ask);
        assert_eq!(
            sec.rows[0].asks.as_deref(),
            Some("Should -0 C print as 0 C?")
        );
        assert_eq!(sec.rows[1].thread, working_ids[0]);
        assert_eq!(sec.all.as_deref(), Some("All 7"));
        assert!(!sec.rows.iter().any(|r| r.thread == done));
    }

    #[test]
    fn a_grandchild_that_needs_you_marks_its_direct_parent() {
        let mut bench = Bench::new();
        let now = 10 * 60_000;
        let parent = bench.thread("Top", |_| {});
        let child = bench.thread("Cart API", |s| {
            s.parent = Some(parent);
            s.patch("running", true);
            s.last_active_ms = now - 2 * 60_000;
        });
        bench.thread("Price rounding", |s| {
            s.parent = Some(child);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Round each line?".into());
            s.waiting_since_ms = Some(now - 60_000);
        });
        let sec = section(&bench.index, parent, &BTreeSet::new(), now).unwrap();
        assert_eq!(sec.rows.len(), 1);
        assert_eq!(sec.rows[0].thread, child);
        assert_eq!(sec.rows[0].group, Group::NeedsYou);
        assert_eq!(sec.rows[0].state, State::NeedsYou);
        assert_eq!(sec.rows[0].asks.as_deref(), Some("Round each line?"));
        assert_eq!(sec.all, None, "the only direct child is already shown");
        let page = of(&bench.index, parent);
        assert_eq!(page[&child].state, State::NeedsYou);
        assert_eq!(page[&child].asks.as_deref(), Some("Round each line?"));
    }

    #[test]
    fn all_groups_into_needs_you_working_with_waiting_and_done_newest_first() {
        let mut bench = Bench::new();
        let now = 60 * 60_000;
        let parent = bench.thread("Parent", |_| {});
        let asks = bench.thread("Check offsets", |s| {
            s.parent = Some(parent);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Which unit?".into());
            s.last_active_ms = now - 3 * 60_000;
        });
        let runs = bench.thread("Parse units", |s| {
            s.parent = Some(parent);
            s.patch("running", true);
            s.last_active_ms = now - 12 * 60_000;
        });
        let waits = bench.thread("Wait for checks", |s| {
            s.parent = Some(parent);
            s.waits = vec![Wait {
                id: WaitId::made_at(1),
                what: Awaited::Checks { pr: None },
                text: "checks".into(),
                until_ms: now + 60_000,
                has_deadline: false,
                is_automatic: false,
                auto_track: Default::default(),
            }];
            s.last_active_ms = now - 6 * 60_000;
        });
        let failed = bench.thread("Build on Windows", |s| {
            s.parent = Some(parent);
            s.patch("failed", true);
            s.last_active_ms = now - 9 * 60_000;
        });
        let unread = bench.thread("Review parser", |s| {
            s.parent = Some(parent);
            s.unread = Some(1);
            s.last_active_ms = now - 30 * 60_000;
        });
        let older = bench.thread("Old task", |s| {
            s.parent = Some(parent);
            s.last_active_ms = now - 45 * 60_000;
        });

        let listed = all(&bench.index, parent, &BTreeSet::new(), "", now);
        assert_eq!(listed.total, 6);
        assert_eq!(listed.search, "Search 6 subthreads");
        assert_eq!(listed.groups.len(), 4);
        assert_eq!(listed.groups[0].name, "Needs you");
        assert_eq!(listed.groups[0].rows[0].thread, asks);

        assert_eq!(listed.groups[1].name, "Working");
        assert_eq!(
            listed.groups[1]
                .rows
                .iter()
                .map(|r| (r.thread, r.state))
                .collect::<Vec<_>>(),
            vec![(runs, State::Working), (waits, State::Later)]
        );

        assert_eq!(listed.groups[2].name, "Failed");
        assert_eq!(
            listed.groups[2]
                .rows
                .iter()
                .map(|r| (r.thread, r.state))
                .collect::<Vec<_>>(),
            vec![(failed, State::Failed)]
        );

        assert_eq!(listed.groups[3].name, "Done");
        assert_eq!(
            listed.groups[3]
                .rows
                .iter()
                .map(|r| (r.thread, r.state))
                .collect::<Vec<_>>(),
            vec![(unread, State::Quiet), (older, State::Quiet)]
        );

        let found = all(&bench.index, parent, &BTreeSet::new(), "windows", now);
        assert_eq!(found.groups.len(), 1);
        assert_eq!(found.groups[0].rows[0].thread, failed);

        let none = all(&bench.index, parent, &BTreeSet::new(), "zzzzz", now);
        assert!(none.groups.is_empty());
        assert_eq!(none.says.as_deref(), Some("Nothing found"));
    }

    #[test]
    fn a_restored_grandchild_that_needs_you_shows_through_an_archived_parent() {
        let mut bench = Bench::new();
        let now = 10 * 60_000;
        let top = bench.thread("Top", |_| {});
        let child = bench.thread("Archived child", |s| {
            s.parent = Some(top);
            s.archived = Some(meh_proto::event::Archived::ByHand);
        });
        bench.thread("Restored grandchild", |s| {
            s.parent = Some(child);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Keep going?".into());
            s.waiting_since_ms = Some(now - 60_000);
        });
        let sec = section(&bench.index, top, &BTreeSet::new(), now).unwrap();
        assert_eq!(sec.rows.len(), 1);
        assert_eq!(sec.rows[0].thread, child);
        assert_eq!(sec.rows[0].group, Group::NeedsYou);
        assert_eq!(sec.rows[0].asks.as_deref(), Some("Keep going?"));
        assert_eq!(of(&bench.index, top)[&child].state, State::NeedsYou);
        let listed = all(&bench.index, top, &BTreeSet::new(), "", now);
        assert_eq!(listed.groups[0].name, "Needs you");
        assert_eq!(listed.groups[0].rows[0].thread, child);
    }

    #[test]
    fn an_unsent_message_marks_a_working_or_waiting_child_as_failed() {
        let mut bench = Bench::new();
        let now = 10 * 60_000;
        let parent = bench.thread("Parent", |_| {});
        let running = bench.thread("Running", |s| {
            s.parent = Some(parent);
            s.patch("running", true);
            s.last_active_ms = now - 60_000;
        });
        let waiting = bench.thread("Waiting", |s| {
            s.parent = Some(parent);
            s.waits = vec![Wait {
                id: WaitId::made_at(1),
                what: Awaited::Checks { pr: None },
                text: "checks".into(),
                until_ms: now + 60_000,
                has_deadline: false,
                is_automatic: false,
                auto_track: Default::default(),
            }];
            s.last_active_ms = now - 120_000;
        });
        let unsent = BTreeSet::from([running, waiting]);
        let sec = section(&bench.index, parent, &unsent, now).unwrap();
        assert_eq!(sec.rows.len(), 2);
        for row in &sec.rows {
            assert_eq!(row.group, Group::Working);
            assert_eq!(row.state, State::Failed);
            assert_eq!(row.says, "message not sent");
        }
        let listed = all(&bench.index, parent, &unsent, "", now);
        assert_eq!(listed.groups.len(), 1);
        assert_eq!(listed.groups[0].name, "Working");
        assert!(
            listed.groups[0]
                .rows
                .iter()
                .all(|r| r.state == State::Failed)
        );
    }

    #[test]
    fn handles_two_hundred_subthreads_across_section_all_and_search() {
        let mut bench = Bench::new();
        let now = 500 * 60_000;
        let parent = bench.thread("Release", |_| {});
        bench.thread("Check offsets", |s| {
            s.parent = Some(parent);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Keep -0?".into());
            s.waiting_since_ms = Some(now - 60_000);
            s.last_active_ms = now - 60_000;
        });
        for i in 0..36u64 {
            bench.thread(&format!("Work {i}"), |s| {
                s.parent = Some(parent);
                s.patch("running", true);
                s.last_active_ms = now - (i + 2) * 60_000;
            });
        }
        for i in 0..163u64 {
            bench.thread(&format!("Done {i}"), |s| {
                s.parent = Some(parent);
                s.last_active_ms = now - (i + 40) * 60_000;
            });
        }
        let unsent = BTreeSet::new();
        let sec = section(&bench.index, parent, &unsent, now).unwrap();
        assert_eq!(sec.total, 200);
        assert_eq!(sec.rows.len(), 5);
        assert_eq!(sec.all.as_deref(), Some("All 200"));
        let listed = all(&bench.index, parent, &unsent, "", now);
        assert_eq!(listed.total, 200);
        assert_eq!(listed.search, "Search 200 subthreads");
        assert_eq!(listed.groups[0].rows.len(), 1);
        assert_eq!(listed.groups[1].rows.len(), 36);
        assert_eq!(listed.groups[2].rows.len(), 163);
        let found = all(&bench.index, parent, &unsent, "Done 120", now);
        assert_eq!(found.groups.len(), 1);
        assert_eq!(found.groups[0].rows.len(), 1);
        assert_eq!(found.groups[0].rows[0].title, "Done 120");
    }

    #[test]
    fn space_section_shows_recent_non_archived_done_when_idle_and_groups_active() {
        let mut bench = Bench::new();
        let now = 200 * 60_000;
        let unsent = BTreeSet::new();
        let (_, space_thread) = bench.space("Launch");
        assert_eq!(
            space_section(&bench.index, space_thread, &unsent, now),
            None
        );

        let archived_only = bench.thread("Archived old", |s| {
            s.parent = Some(space_thread);
            s.archived = Some(meh_proto::event::Archived::ByHand);
            s.last_active_ms = now - 60_000;
        });
        assert_eq!(
            space_section(&bench.index, space_thread, &unsent, now),
            None,
            "a heading with nothing under it says nothing"
        );

        let mut done_ids = vec![];
        for i in 0..6u64 {
            let id = bench.thread(&format!("Done {i}"), |s| {
                s.parent = Some(space_thread);
                s.last_active_ms = now - (i + 2) * 60_000;
            });
            done_ids.push(id);
        }
        let idle = space_section(&bench.index, space_thread, &unsent, now).unwrap();
        assert_eq!(idle.total, 7);
        assert_eq!(idle.groups.len(), 1);
        assert_eq!(idle.groups[0].group, Group::Done);
        assert_eq!(idle.groups[0].name, "Done");
        assert_eq!(
            idle.groups[0]
                .rows
                .iter()
                .map(|r| r.thread)
                .collect::<Vec<_>>(),
            done_ids[..MOST_DONE_WHEN_IDLE]
        );
        assert!(
            !idle.groups[0]
                .rows
                .iter()
                .any(|r| r.thread == archived_only)
        );
        assert_eq!(idle.all.as_deref(), Some("All 7"));

        let flat = section(&bench.index, space_thread, &unsent, now).unwrap();
        assert!(flat.rows.is_empty());
        assert_eq!(flat.all.as_deref(), Some("All 7"));

        let ask = bench.thread("Pick copy", |s| {
            s.parent = Some(space_thread);
            s.question = Some(QuestionId::made_at(1));
            s.said = Some("Short or long?".into());
            s.waiting_since_ms = Some(now - 2 * 60_000);
            s.last_active_ms = now - 2 * 60_000;
        });
        let run = bench.thread("Build hero", |s| {
            s.parent = Some(space_thread);
            s.patch("running", true);
            s.last_active_ms = now - 60_000;
        });
        let active = space_section(&bench.index, space_thread, &unsent, now).unwrap();
        assert_eq!(active.total, 9);
        assert_eq!(
            active
                .groups
                .iter()
                .map(|g| (g.group, g.name, g.rows.len()))
                .collect::<Vec<_>>(),
            vec![
                (Group::NeedsYou, "Needs you", 1),
                (Group::Working, "Working", 1),
                (Group::Done, "Done", MOST_DONE),
            ]
        );
        assert_eq!(active.groups[0].rows[0].thread, ask);
        assert_eq!(active.groups[1].rows[0].thread, run);
        assert_eq!(
            active.groups[2]
                .rows
                .iter()
                .map(|r| r.thread)
                .collect::<Vec<_>>(),
            done_ids[..MOST_DONE]
        );
        assert_eq!(active.all.as_deref(), Some("All 9"));
    }

    #[test]
    fn failed_subthreads_always_show_before_whats_done() {
        let mut bench = Bench::new();
        let now = 200 * 60_000;
        let parent = bench.thread("Release", |_| {});
        let mut child = |title: &str, minutes: u64, failed: bool| {
            bench.thread(title, |s| {
                s.parent = Some(parent);
                s.patch("failed", failed);
                s.last_active_ms = now - minutes * 60_000;
            })
        };
        let done: Vec<_> = (1..=4).map(|at| child("Done", at, false)).collect();
        let failed: Vec<_> = (50..57).map(|at| child("Failed", at, true)).collect();
        let unsent = child("Unsent", 60, false);
        let put_away = child("Put away", 1, true);
        let working: Vec<_> = (1..=6).map(|at| child("Working", at, false)).collect();
        for id in &working {
            let its = bench.index.threads.get_mut(id).unwrap();
            its.changes(|s| s.patch("running", true));
        }
        let its = bench.index.threads.get_mut(&put_away).unwrap();
        its.changes(|s| s.archived = Some(meh_proto::event::Archived::ByHand));

        let not_sent = BTreeSet::from([unsent]);
        let sec = space_section(&bench.index, parent, &not_sent, now).unwrap();
        let threads = |at: usize| {
            let rows = sec.groups[at].rows.iter();
            rows.map(|row| row.thread).collect::<Vec<_>>()
        };
        let names: Vec<_> = sec.groups.iter().map(|its| its.name).collect();
        assert_eq!(names, ["Working", "Failed", "Done"]);
        assert_eq!(sec.groups[1].group.key(), "failed");
        assert_eq!(threads(0), working[..MOST_IN_OVERVIEW]);
        let every_failed: Vec<_> = failed.into_iter().chain([unsent]).collect();
        assert_eq!(threads(1), every_failed, "however many, and however old");
        assert_eq!(threads(2), done[..MOST_DONE]);
        assert_eq!(sec.all.as_deref(), Some("All 19"));

        let listed = all(&bench.index, parent, &not_sent, "put away", now);
        assert_eq!(listed.groups[0].group, Group::Done);
    }

    #[test]
    fn space_section_omits_all_link_when_every_subthread_is_shown() {
        let mut bench = Bench::new();
        let now = 30 * 60_000;
        let (_, space_thread) = bench.space("Home");
        let a = bench.thread("First", |s| {
            s.parent = Some(space_thread);
            s.last_active_ms = now - 60_000;
        });
        let b = bench.thread("Second", |s| {
            s.parent = Some(space_thread);
            s.last_active_ms = now - 120_000;
        });
        let sec = space_section(&bench.index, space_thread, &BTreeSet::new(), now).unwrap();
        assert_eq!(sec.total, 2);
        assert_eq!(sec.all, None);
        assert_eq!(sec.groups.len(), 1);
        assert_eq!(sec.groups[0].rows[0].thread, a);
        assert_eq!(sec.groups[0].rows[1].thread, b);

        let archived_parent = bench.thread("Archived parent", |s| {
            s.parent = Some(space_thread);
            s.archived = Some(meh_proto::event::Archived::ByHand);
        });
        bench.thread("Restored grandchild", |s| {
            s.parent = Some(archived_parent);
            s.question = Some(QuestionId::made_at(2));
            s.said = Some("Continue?".into());
            s.waiting_since_ms = Some(now - 30_000);
        });
        let sec = space_section(&bench.index, space_thread, &BTreeSet::new(), now).unwrap();
        assert_eq!(sec.total, 3);
        assert_eq!(sec.all, None);
        assert_eq!(sec.groups[0].group, Group::NeedsYou);
        assert_eq!(sec.groups[0].rows[0].thread, archived_parent);
        assert_eq!(sec.groups[1].group, Group::Done);
        assert_eq!(sec.groups[1].rows.len(), 2);
    }
}
