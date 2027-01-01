use meh_proto::{
    event::{Awaited, BackgroundTask, PullRequest, Wait, WakeUp},
    goal::Goal,
    id::{MessageId, ProfileId, ThreadId, WaitId},
    thread::{Summary, WaitsForYou},
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OutOfReach {
    pub says: String,
    pub since_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwaitedThread {
    pub title: String,
    pub is_child: bool,
    pub is_over: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WaitingKind {
    Pr,
    Build,
    Timer,
    Thread,
    Event,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum WaitTarget {
    Thread { thread: ThreadId },
    Url { url: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WaitLink {
    pub label: String,
    pub target: WaitTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WaitingItem {
    pub ids: Vec<WaitId>,
    pub kind: WaitingKind,
    pub label: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub target: Option<WaitTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub links: Option<Vec<WaitLink>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional, type = "number"))]
    pub at_ms: Option<u64>,
    pub show_time: bool,
    pub is_timer: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Goal"))]
pub struct GoalOnPage {
    pub id: MessageId,
    pub text: String,
    pub since_ms: u64,
    pub turns: u32,
    pub note: Option<String>,
    pub needs_you: bool,
    pub can_resume: bool,
}

impl GoalOnPage {
    fn new(goal: &Goal, summary: &Summary) -> Self {
        let is_stopped = summary.waits_for_you == Some(WaitsForYou::YouStoppedIt);
        let note = match &goal.stuck {
            Some(stuck) => Some(stuck.words()),
            None => is_stopped.then_some("Resumes after your next message"),
        };
        Self {
            id: goal.id,
            text: goal.text.clone(),
            since_ms: goal.since_ms,
            turns: goal.turns,
            note: note.map(str::to_owned),
            needs_you: goal.stuck.is_some() && !goal.is_paused(),
            can_resume: goal.stuck.is_some(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Summary"))]
pub struct OnPage {
    pub seq: u64,
    pub title: String,
    pub profile: ProfileId,
    pub pr: Option<PullRequest>,
    pub away_since_ms: Option<u64>,
    pub cut_off: Option<OutOfReach>,
    pub is_about_to_start: bool,
    pub asks_nothing: bool,
    pub has_expired: bool,
    pub in_space: bool,
    pub goal: Option<GoalOnPage>,
    pub background: Vec<BackgroundTask>,
    pub waiting: Vec<WaitingItem>,
}

impl OnPage {
    pub fn new(
        summary: &Summary,
        away_since_ms: Option<u64>,
        cut_off: Option<&OutOfReach>,
        is_about_to_start: bool,
        known: &BTreeMap<ThreadId, AwaitedThread>,
    ) -> Self {
        Self {
            seq: summary.seq,
            title: summary.title.clone(),
            profile: summary.profile,
            pr: summary.pr.clone(),
            away_since_ms,
            cut_off: cut_off.cloned(),
            is_about_to_start,
            asks_nothing: !summary.asks_something() && summary.archived.is_none(),
            has_expired: summary.has_expired(),
            in_space: false,
            goal: summary
                .goal
                .as_ref()
                .map(|goal| GoalOnPage::new(goal, summary)),
            background: summary.background.clone(),
            waiting: waiting_items(summary, known),
        }
    }
}

fn capitalize(text: &str) -> String {
    let first_word = text.split_whitespace().next().unwrap_or("");
    if first_word.chars().any(char::is_uppercase) {
        return text.to_owned();
    }
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn pr_target(summary: &Summary, id: Option<&meh_proto::pr::PrId>) -> Option<WaitTarget> {
    let pr = id
        .and_then(|id| summary.pull_request(id))
        .or_else(|| summary.works_on());
    pr.map(|pr| WaitTarget::Url {
        url: pr.url.clone(),
    })
}

fn quoted_titles(titles: &[String]) -> String {
    match titles {
        [] => String::new(),
        [one] => format!("\"{one}\""),
        [one, two] => format!("\"{one}\" and \"{two}\""),
        [one, rest @ ..] => format!("\"{one}\" and {} other threads", rest.len()),
    }
}

fn push_or_merge_thread(items: &mut Vec<WaitingItem>, item: WaitingItem) {
    if let Some(WaitTarget::Thread { thread }) = &item.target
        && let Some(existing) = items.iter_mut().find(|other| {
            matches!(&other.target, Some(WaitTarget::Thread { thread: id }) if id == thread)
        })
    {
        existing.ids.extend(item.ids);
        existing.show_time |= item.show_time;
        existing.at_ms = match (existing.at_ms, item.at_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        return;
    }
    items.push(item);
}

fn waiting_from(
    wait: &Wait,
    summary: &Summary,
    known: &BTreeMap<ThreadId, AwaitedThread>,
) -> Option<WaitingItem> {
    if wait.is_automatic {
        return None;
    }
    match &wait.what {
        Awaited::Threads { threads } => {
            let mut active = vec![];
            let mut had_unknown = false;
            for &id in threads {
                match known.get(&id) {
                    Some(info) if info.is_child || info.is_over => {}
                    Some(info) => active.push((id, info.title.clone())),
                    None => had_unknown = true,
                }
            }
            if active.is_empty() {
                if !had_unknown {
                    return None;
                }
                let target =
                    (threads.len() == 1).then(|| WaitTarget::Thread { thread: threads[0] });
                let label = wait.text.trim_matches('"').to_owned();
                return Some(WaitingItem {
                    ids: vec![wait.id],
                    kind: WaitingKind::Thread,
                    label,
                    text: wait.text.clone(),
                    target,
                    links: None,
                    at_ms: Some(wait.until_ms),
                    show_time: wait.has_deadline,
                    is_timer: false,
                });
            }
            if active.len() == 1 && !had_unknown {
                let (id, title) = active.pop().unwrap();
                return Some(WaitingItem {
                    ids: vec![wait.id],
                    kind: WaitingKind::Thread,
                    label: title.clone(),
                    text: format!("\"{title}\""),
                    target: Some(WaitTarget::Thread { thread: id }),
                    links: None,
                    at_ms: Some(wait.until_ms),
                    show_time: wait.has_deadline,
                    is_timer: false,
                });
            }
            let titles: Vec<_> = active.iter().map(|(_, title)| title.clone()).collect();
            let links: Vec<_> = active
                .into_iter()
                .map(|(id, title)| WaitLink {
                    label: title,
                    target: WaitTarget::Thread { thread: id },
                })
                .collect();
            let text = match had_unknown {
                true => wait.text.clone(),
                false => quoted_titles(&titles),
            };
            Some(WaitingItem {
                ids: vec![wait.id],
                kind: WaitingKind::Thread,
                label: text.clone(),
                text,
                target: None,
                links: (!had_unknown && !links.is_empty()).then_some(links),
                at_ms: Some(wait.until_ms),
                show_time: wait.has_deadline,
                is_timer: false,
            })
        }
        Awaited::Checks { pr } => Some(WaitingItem {
            ids: vec![wait.id],
            kind: WaitingKind::Pr,
            label: capitalize(&wait.text),
            text: wait.text.clone(),
            target: pr_target(summary, pr.as_ref()),
            links: None,
            at_ms: Some(wait.until_ms),
            show_time: wait.has_deadline,
            is_timer: false,
        }),
        Awaited::Review { pr } => {
            let short = wait.text.strip_prefix("a ").unwrap_or(&wait.text);
            Some(WaitingItem {
                ids: vec![wait.id],
                kind: WaitingKind::Pr,
                label: capitalize(short),
                text: wait.text.clone(),
                target: pr_target(summary, pr.as_ref()),
                links: None,
                at_ms: Some(wait.until_ms),
                show_time: wait.has_deadline,
                is_timer: false,
            })
        }
        Awaited::Build { of } => Some(WaitingItem {
            ids: vec![wait.id],
            kind: WaitingKind::Build,
            label: capitalize(&wait.text),
            text: wait.text.clone(),
            target: Some(WaitTarget::Url { url: of.url() }),
            links: None,
            at_ms: Some(wait.until_ms),
            show_time: wait.has_deadline,
            is_timer: false,
        }),
        Awaited::Time => {
            let reason = wait.reason().unwrap_or("");
            let label = match reason.is_empty() {
                true => "Timer".to_owned(),
                false => reason.to_owned(),
            };
            Some(WaitingItem {
                ids: vec![wait.id],
                kind: WaitingKind::Timer,
                label,
                text: reason.to_owned(),
                target: None,
                links: None,
                at_ms: Some(wait.until_ms),
                show_time: true,
                is_timer: true,
            })
        }
        Awaited::Event { .. } => Some(WaitingItem {
            ids: vec![wait.id],
            kind: WaitingKind::Event,
            label: wait.text.clone(),
            text: wait.text.clone(),
            target: None,
            links: None,
            at_ms: Some(wait.until_ms),
            show_time: wait.has_deadline,
            is_timer: false,
        }),
        Awaited::Unknown => Some(WaitingItem {
            ids: vec![wait.id],
            kind: WaitingKind::Timer,
            label: capitalize(&wait.text),
            text: wait.text.clone(),
            target: None,
            links: None,
            at_ms: Some(wait.until_ms),
            show_time: wait.has_deadline,
            is_timer: false,
        }),
    }
}

fn from_wake_up(wake_up: &WakeUp) -> WaitingItem {
    let label = match wake_up.text.is_empty() {
        true => "Scheduled".to_owned(),
        false => wake_up.text.clone(),
    };
    WaitingItem {
        ids: vec![],
        kind: WaitingKind::Timer,
        label,
        text: wake_up.text.clone(),
        target: None,
        links: None,
        at_ms: wake_up.at_ms,
        show_time: wake_up.at_ms.is_some(),
        is_timer: true,
    }
}

pub fn waiting_items(
    summary: &Summary,
    known: &BTreeMap<ThreadId, AwaitedThread>,
) -> Vec<WaitingItem> {
    let mut items = vec![];
    for wait in &summary.waits {
        if let Some(item) = waiting_from(wait, summary, known) {
            push_or_merge_thread(&mut items, item);
        }
    }
    items.extend(summary.wake_ups.iter().map(from_wake_up));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::summary;
    use meh_proto::{
        ci_watch::WatchTarget,
        event::{Checks, PrState, PrStatus},
        id::EventSubscriptionId,
    };

    fn wait(id: u64, what: Awaited, text: &str, until_ms: u64, has_deadline: bool) -> Wait {
        Wait {
            id: WaitId::made_at(id),
            what,
            text: text.into(),
            until_ms,
            has_deadline,
            is_automatic: false,
            auto_track: Default::default(),
        }
    }

    #[test]
    fn child_and_finished_thread_waits_are_omitted_and_duplicate_other_threads_merge() {
        let child_a = ThreadId::made_at(1);
        let child_done = ThreadId::made_at(2);
        let other = ThreadId::made_at(3);
        let mut s = summary("Parent");
        let mut auto = wait(
            9,
            Awaited::Threads {
                threads: vec![other],
            },
            "\"Old name\"",
            900,
            false,
        );
        auto.is_automatic = true;
        let other_a = wait(
            12,
            Awaited::Threads {
                threads: vec![other],
            },
            "\"Old name\"",
            1500,
            false,
        );
        let other_b = wait(
            13,
            Awaited::Threads {
                threads: vec![child_done, other],
            },
            "\"Done\" and \"Old name\"",
            2500,
            true,
        );
        let (other_a_id, other_b_id) = (other_a.id, other_b.id);
        s.waits = vec![
            auto,
            wait(
                10,
                Awaited::Threads {
                    threads: vec![child_a],
                },
                "\"Child A\"",
                1000,
                false,
            ),
            wait(
                11,
                Awaited::Threads {
                    threads: vec![child_done, child_a],
                },
                "\"Done\" and \"Child A\"",
                2000,
                false,
            ),
            other_a,
            other_b,
        ];
        let known = BTreeMap::from([
            (
                child_a,
                AwaitedThread {
                    title: "Child A".into(),
                    is_child: true,
                    is_over: false,
                },
            ),
            (
                child_done,
                AwaitedThread {
                    title: "Done".into(),
                    is_child: true,
                    is_over: true,
                },
            ),
            (
                other,
                AwaitedThread {
                    title: "Fix release signing".into(),
                    is_child: false,
                    is_over: false,
                },
            ),
        ]);
        let items = waiting_items(&s, &known);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].ids, vec![other_a_id, other_b_id]);
        assert_eq!(items[0].kind, WaitingKind::Thread);
        assert_eq!(items[0].label, "Fix release signing");
        assert_eq!(items[0].text, "\"Fix release signing\"");
        assert_eq!(items[0].target, Some(WaitTarget::Thread { thread: other }));
        assert_eq!(items[0].at_ms, Some(2500));
        assert!(items[0].show_time);
    }

    #[test]
    fn pr_build_and_timer_waits_carry_targets_and_deadline_visibility() {
        let mut s = summary("Release");
        s.pr = Some(PullRequest {
            node: "PR_1".into(),
            title: "Ship".into(),
            number: 482,
            url: "https://github.com/acme/api/pull/482".into(),
            state: PrState::Open,
            checks: Checks::Pending,
            changes_requested: false,
            status: PrStatus::of(PrState::Open, Checks::Pending, false),
        });
        let run = WatchTarget::Run {
            repository: "acme/api".into(),
            run: 142,
        };
        s.waits = vec![
            wait(
                1,
                Awaited::Checks { pr: None },
                "checks on #482",
                100,
                false,
            ),
            wait(
                2,
                Awaited::Review { pr: None },
                "a review of #482",
                200,
                true,
            ),
            wait(
                3,
                Awaited::Build { of: run.clone() },
                "macOS release",
                300,
                false,
            ),
            wait(4, Awaited::Time, "Apple to notarize the app", 400, false),
        ];
        s.wake_ups = vec![WakeUp {
            id: "w1".into(),
            text: "Check deploy".into(),
            at_ms: Some(500),
        }];
        let items = waiting_items(&s, &BTreeMap::new());
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].label, "Checks on #482");
        assert_eq!(
            items[0].target,
            Some(WaitTarget::Url {
                url: "https://github.com/acme/api/pull/482".into()
            })
        );
        assert!(!items[0].show_time);

        assert_eq!(items[1].label, "Review of #482");
        assert!(items[1].show_time);

        let event = Awaited::Event {
            connector: "Tracker".into(),
            event: "ticket.created".into(),
            subscription: EventSubscriptionId::made_at(1),
        };
        let text = "ticket.created from Tracker";
        s.waits = vec![wait(5, event, text, 100, false)];
        s.wake_ups.clear();
        let awaited = waiting_items(&s, &BTreeMap::new());
        assert_eq!(awaited[0].kind, WaitingKind::Event);
        assert_eq!((&*awaited[0].label, &*awaited[0].text), (text, text));
        assert!(!awaited[0].show_time && awaited[0].target.is_none());

        assert_eq!(items[2].kind, WaitingKind::Build);
        assert_eq!(items[2].target, Some(WaitTarget::Url { url: run.url() }));
        assert!(!items[2].show_time);

        assert_eq!(items[3].kind, WaitingKind::Timer);
        assert_eq!(items[3].label, "Apple to notarize the app");
        assert!(items[3].show_time);
        assert!(items[3].is_timer);

        assert_eq!(items[4].ids, vec![]);
        assert!(items[4].is_timer);
        assert!(items[4].show_time);
    }
}
