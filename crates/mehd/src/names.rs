use crate::problem::Problem;
use meh_link::api::Listed;
use meh_proto::{
    event::Wait,
    id::ThreadId,
    thread::{Mark, Summary},
};
use serde::Serialize;
use serde_json::{Value, json};

const SHORT: usize = 10;
const MOST_LISTED: usize = 10;

#[derive(Clone, Debug)]
pub struct Named {
    pub id: ThreadId,
    pub branch: Option<String>,
    pub project: String,
    pub computer: String,
    pub listed: Listed,
}

pub fn without_prefix(branch: &str) -> &str {
    branch.strip_prefix("meh/").unwrap_or(branch)
}

impl Named {
    pub fn summary(&self) -> &Summary {
        &self.listed.summary
    }

    fn pr(&self) -> Option<u64> {
        Some(self.listed.summary.pr.as_ref()?.number)
    }

    fn is_archived(&self) -> bool {
        self.listed.summary.archived.is_some()
    }

    pub fn as_json(&self, all: &[Self]) -> Value {
        #[derive(Serialize)]
        struct Shown<'a> {
            thread: ThreadId,
            name: String,
            title: &'a str,
            project: &'a str,
            device: &'a str,
            state: Mark,
            unread: bool,
            parent: Option<ThreadId>,
            pull_request: Option<u64>,
            waits: &'a [Wait],
            last_active_ms: u64,
            archived: bool,
        }
        let summary = self.summary();
        json!(Shown {
            thread: self.id,
            name: name(all, self),
            title: &summary.title,
            project: &self.project,
            device: &self.computer,
            state: summary.mark(),
            unread: summary.is_unread(),
            parent: summary.parent,
            pull_request: self.pr(),
            waits: &summary.waits,
            last_active_ms: summary.last_active_ms,
            archived: self.is_archived(),
        })
    }
}

fn short(all: &[Named], id: ThreadId) -> String {
    let whole = id.to_string();
    let others = || all.iter().filter(|other| other.id != id);
    let is_enough = |length: &usize| {
        let start = &whole[..*length];
        !others().any(|other| other.id.to_string().starts_with(start))
    };
    let length = (SHORT..whole.len()).find(is_enough);
    whole[..length.unwrap_or(whole.len())].to_owned()
}

pub fn name(all: &[Named], thread: &Named) -> String {
    let same = |other: &&Named| {
        other.id != thread.id && other.branch == thread.branch && !other.is_archived()
    };
    match &thread.branch {
        Some(branch) if all.iter().find(same).is_none() => branch.clone(),
        _ => short(all, thread.id),
    }
}

fn matches<'a>(all: &'a [Named], wanted: &str) -> Vec<&'a Named> {
    let pick = |fits: &dyn Fn(&Named) -> bool| all.iter().filter(|it| fits(it)).collect();
    let number = wanted
        .strip_prefix('#')
        .unwrap_or(wanted)
        .parse::<u64>()
        .ok();
    let by_number: Vec<_> = number.map_or_else(Vec::new, |number| {
        pick(&|thread| thread.pr() == Some(number))
    });
    if wanted.starts_with('#') || !by_number.is_empty() {
        return by_number;
    }
    let branch = without_prefix(wanted);
    let by_branch: Vec<_> = pick(&|thread| thread.branch.as_deref() == Some(branch));
    if !by_branch.is_empty() {
        return by_branch;
    }
    let start = wanted.to_uppercase();
    pick(&|thread| !start.is_empty() && thread.id.to_string().starts_with(&start))
}

pub fn find<'a>(all: &'a [Named], wanted: &str, list: &str) -> Result<&'a Named, Problem> {
    let wanted = wanted.trim();
    let mut found = matches(all, wanted);
    if found.iter().any(|thread| !thread.is_archived()) {
        found.retain(|thread| !thread.is_archived());
    }
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(nothing(all, wanted, list)),
        many => Err(several(all, wanted, many)),
    }
}

fn line(all: &[Named], thread: &Named) -> String {
    let id = short(all, thread.id);
    let title = &thread.summary().title;
    format!("{id}  {}, on {}: {title}", thread.project, thread.computer)
}

fn several(all: &[Named], wanted: &str, many: &[&Named]) -> Problem {
    let listed = many.iter().take(MOST_LISTED);
    let left = many.len().saturating_sub(MOST_LISTED);
    let more = (left > 0).then(|| format!("and {left} more"));
    Problem::usage(format!("{wanted} could be {} threads", many.len()))
        .details(listed.map(|thread| line(all, thread)).chain(more))
        .hint("the start of the ID of the one you mean")
}

fn nothing(all: &[Named], wanted: &str, list: &str) -> Problem {
    let close = |thread: &&Named| {
        let branch = thread.branch.as_deref().unwrap_or_default();
        let wanted = without_prefix(wanted).to_lowercase();
        let has = |part: &str| wanted.len() > 2 && branch.contains(part);
        !thread.is_archived() && has(&wanted)
    };
    let close = all.iter().filter(close).take(3);
    let close: Vec<_> = close.map(|thread| name(all, thread)).collect();
    let problem = Problem::from(format!("there's no thread called {wanted}"));
    if close.is_empty() {
        problem.hint(list)
    } else {
        problem.hint(format!("{}, or {list}", close.join(", ")))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const LIST: &str = "meh thread list";
    use crate::problem::Exit;
    use meh_proto::{
        event::{Archived, Checks, Event, EventKind, ModelChoice, PrState, PullRequest},
        id::{DeviceId, ProfileId, ProjectId},
    };

    pub fn thread(ms: u64, branch: Option<&str>, title: &str) -> Named {
        let created = EventKind::Created {
            title: title.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
        };
        let event = Event {
            seq: 1,
            at_ms: ms,
            kind: created,
        };
        Named {
            id: ThreadId::made_at(ms),
            branch: branch.map(str::to_owned),
            project: "api".into(),
            computer: "atlas".into(),
            listed: Listed {
                worker: DeviceId::made_at(1),
                project: ProjectId::made_at(1),
                summary: Summary::start(&event).unwrap(),
                pr: None,
            },
        }
    }

    fn with_pr(mut thread: Named, number: u64) -> Named {
        thread.listed.summary.pr = Some(PullRequest {
            number,
            url: String::new(),
            state: PrState::Open,
            checks: Checks::None,
            changes_requested: false,
        });
        thread
    }

    #[test]
    fn a_thread_goes_by_its_branch_its_id_or_its_pull_request() {
        let all = [
            with_pr(thread(1_000_000, Some("fix-login"), "Fix login"), 482),
            thread(2_000_000, Some("bump-sqlx"), "Bump sqlx"),
            thread(3_000_000_000, None, "From an older mehd"),
        ];
        let id = |index: usize| all[index].id.to_string();
        for (wanted, index) in [
            ("fix-login", 0),
            ("meh/fix-login", 0),
            ("#482", 0),
            ("482", 0),
            (" bump-sqlx ", 1),
            (&id(1), 1),
            (&id(1)[..12], 1),
            (&id(2)[..10].to_lowercase(), 2),
        ] {
            assert_eq!(
                find(&all, wanted, LIST).unwrap().id,
                all[index].id,
                "{wanted}"
            );
        }
        assert_eq!(name(&all, &all[0]), "fix-login");
        assert_eq!(name(&all, &all[2]), id(2)[..10]);
    }

    #[test]
    fn a_name_that_two_threads_have_lists_both() {
        let mut all = vec![
            thread(1_000_000, Some("fix-login"), "On atlas"),
            thread(2_000_000, Some("fix-login"), "On gpu-01"),
        ];
        let problem = find(&all, "fix-login", LIST).unwrap_err();
        assert_eq!(problem.exit, Exit::Usage);
        assert_eq!(problem.text, "fix-login could be 2 threads");
        assert!(problem.details[0].contains("On atlas"), "{problem}");
        let shown = name(&all, &all[1]);
        assert_eq!(find(&all, &shown, LIST).unwrap().id, all[1].id);

        all[0].listed.summary.archived = Some(Archived::Merged);
        assert_eq!(find(&all, "fix-login", LIST).unwrap().id, all[1].id);
        assert_eq!(name(&all, &all[1]), "fix-login");
    }

    #[test]
    fn a_name_nobody_has_gets_the_closest_ones() {
        let all = [
            thread(1_000_000, Some("fix-login-race"), "One"),
            thread(2_000_000, Some("docs"), "Two"),
        ];
        let problem = find(&all, "fix-login", LIST).unwrap_err();
        assert_eq!(problem.exit, Exit::Failed);
        assert_eq!(problem.text, "there's no thread called fix-login");
        assert_eq!(
            problem.hint.as_deref(),
            Some("fix-login-race, or meh thread list")
        );
        for wanted in ["", "#9", "zz"] {
            let problem = find(&all, wanted, LIST).unwrap_err();
            assert_eq!(problem.hint.as_deref(), Some("meh thread list"), "{wanted}");
        }
    }
}
