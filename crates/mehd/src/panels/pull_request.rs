use super::{Context, Panel, plural, show};
use crate::adapter::Reply;
use crate::words::say;
use meh_link::{answer::Failure, shared::Archiving};
use meh_proto::{
    content::Block,
    event::{Checks, PrState},
    known::Known,
    pr::{CheckState, Comment, Mergeable, PrChange, PrDetail, Verdict},
    ui::{Button, Glance, Icon, Row, Shown, Tab, View},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct PullRequest;

const ID: &str = "pull_request";
const OPEN: &str = "Commit what's left, then open a pull request with meh's pr_open tool.";

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Action {
    Open,
    Ready,
    Approve,
    Merge,
    Reply { text: String },
    Fix { comment: String },
    FixChecks,
}

impl Action {
    fn change(&self) -> Option<PrChange> {
        Some(match self {
            Self::Ready => PrChange::Ready,
            Self::Approve => PrChange::Approve,
            Self::Merge => PrChange::Merge,
            Self::Reply { text } => PrChange::Comment { text: text.clone() },
            Self::Open | Self::Fix { .. } | Self::FixChecks => return None,
        })
    }
}

pub fn change_in(panel: &str, action: &Value) -> Option<PrChange> {
    let action = (panel == ID).then(|| Action::deserialize(action).ok())??;
    action.change()
}

impl Panel for PullRequest {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Pull request"
    }

    fn icon(&self) -> &'static str {
        "git-pull-request"
    }

    fn tab(&self, context: &Context<'_>, tab: Tab) -> Option<Tab> {
        if context.desk.worker().is_chat(context.thread) {
            return None;
        }
        let pr = context.desk.known_pr(context.thread);
        let is_running = context
            .desk
            .worker()
            .summary(context.thread)
            .is_ok_and(|summary| summary.now().is_running());
        let next = match &pr {
            Some(pr) => next(pr, is_running),
            None => (!is_running && context.desk.is_on_github(context.thread))
                .then(|| Button::new("Open a pull request", json!({"do": "open"}))),
        };
        Some(Tab {
            glance: pr.as_ref().map(glance),
            next,
            ..tab
        })
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown, Failure> {
        Box::pin(async move {
            if !action.is_null() {
                perform(&context, serde_json::from_value(action).map_err(say)?).await?;
            }
            overview(&context).await.map(show)
        })
    }
}

fn glance(pr: &PrDetail) -> Glance {
    let failed = pr.checks.iter();
    let failed: Vec<_> = failed
        .filter(|check| check.state == CheckState::Failed)
        .map(|check| check.name.as_str())
        .collect();
    let is_open = matches!(pr.state, PrState::Draft | PrState::Open);
    let more = match failed.as_slice() {
        [name] if is_open => format!("{name} failed"),
        [_, ..] if is_open => format!("{} failed", plural(failed.len(), "check")),
        [] if is_open && pr.checks_state() == Checks::Pending => "Checks are running".to_owned(),
        _ => standing(pr, None),
    };
    Glance {
        failed: is_open && !failed.is_empty(),
        ..Glance::new(format!("#{}", pr.number), more.trim_end_matches('.'))
    }
}

fn next(pr: &PrDetail, is_running: bool) -> Option<Button> {
    let checks = pr.checks_state();
    if pr.is_open() && checks == Checks::Failing {
        return (!is_running).then(|| to_fix_checks().primary());
    }
    let can_merge = matches!(pr.mergeable, Mergeable::Yes | Mergeable::Unknown);
    match pr.state {
        PrState::Draft => Some(to_get_ready()),
        PrState::Open if can_merge && !pr.changes_requested && checks != Checks::Pending => {
            Some(to_merge(pr, pr.merges_by.label()))
        }
        _ => None,
    }
}

fn to_get_ready() -> Button {
    Button::new("Mark ready for review", json!({"do": "ready"})).primary()
}

fn to_fix_checks() -> Button {
    Button::new("Ask the agent to fix", json!({"do": "fix_checks"}))
}

fn to_merge(pr: &PrDetail, label: &str) -> Button {
    let failing = pr.checks_state() == Checks::Failing;
    let but = if failing { "A check failed. " } else { "" };
    let question = format!("{but}Merge #{} into the default branch?", pr.number);
    let button = Button::new(label, json!({"do": "merge"})).confirm(question);
    let can_merge = matches!(pr.mergeable, Mergeable::Yes | Mergeable::Unknown);
    if can_merge && !failing {
        button.primary()
    } else {
        button
    }
}

async fn perform(context: &Context<'_>, action: Action) -> Result<(), Failure> {
    let Context {
        desk,
        thread,
        device,
    } = *context;
    let worker = desk.worker();
    let tell = async |text: String| {
        worker
            .send(thread, vec![Block::text(text)], device)
            .await
            .map_err(say)
    };
    match action {
        Action::Open => tell(OPEN.to_owned()).await?,
        Action::Ready => {
            desk.change_pr(thread, PrChange::Ready).await?;
        }
        Action::Approve => {
            desk.change_pr(thread, PrChange::Approve).await?;
        }
        Action::Merge => {
            desk.change_pr(thread, PrChange::Merge).await?;
        }
        Action::Reply { text } => {
            desk.change_pr(thread, PrChange::Comment { text }).await?;
        }
        Action::Fix { comment } => {
            let pr = desk
                .known_pr(thread)
                .ok_or("this thread has no pull request")?;
            let found = pr.comments.iter().find(|c| c.id == comment);
            tell(fix(found.ok_or("that comment is gone")?)).await?;
        }
        Action::FixChecks => {
            let pr = desk
                .known_pr(thread)
                .ok_or("this thread has no pull request")?;
            let failed = pr
                .checks
                .iter()
                .filter(|check| check.state == CheckState::Failed);
            let list = failed.map(|check| {
                format!(
                    "- {}: {}",
                    check.name,
                    check.url.as_deref().unwrap_or("no link")
                )
            });
            tell(format!(
                "These checks failed on #{}:\n{}\n\nFind out why and fix only what this pull \
                 request caused. Never skip or weaken a check.",
                pr.number,
                list.collect::<Vec<_>>().join("\n")
            ))
            .await?;
        }
    }
    Ok(())
}

fn fix(comment: &Comment) -> String {
    let place = match (&comment.path, comment.line) {
        (Some(path), Some(line)) => format!(" on {path}, line {line}"),
        (Some(path), None) => format!(" on {path}"),
        _ => String::new(),
    };
    let quoted = comment
        .body
        .lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>();
    format!(
        "Please fix this review comment from {}{place}, then push:\n\n{}",
        comment.author,
        quoted.join("\n")
    )
}

async fn overview(context: &Context<'_>) -> Result<View, Failure> {
    let Context { desk, thread, .. } = *context;
    let Some(Known {
        is: pr, trouble, ..
    }) = desk.read_pr(thread).await?
    else {
        let (title, text) = (
            "No pull request yet",
            "Once the agent opens one, it shows up here.",
        );
        return Ok(View::Nothing {
            title: title.into(),
            text: text.into(),
        });
    };
    let is_ready = pr.state == PrState::Open;
    let merge = is_ready.then(|| pr.merges_by.label());
    let summary = desk.worker().summary(thread).map_err(say)?;
    let stays = summary.pinned || summary.restored || summary.archived.is_some();
    let goes = !stays && desk.goes_by_itself(thread).await?;
    let rules = goes.then(Archiving::default);
    let trouble = trouble.map(|text| View::Quiet { text });
    let shown = pull_request(&pr, merge, rules.as_ref());
    Ok(View::Column {
        children: trouble.into_iter().chain(shown).collect(),
    })
}

fn archives(after_ms: Option<u64>, what: &str) -> String {
    const HOUR: u64 = 60 * 60 * 1000;
    let Some(after) = after_ms else {
        return String::new();
    };
    let after = match after / HOUR {
        0 => "shortly".to_owned(),
        hours @ 1..24 => plural(hours as usize, "hour"),
        hours => plural(hours as usize / 24, "day"),
    };
    format!(" Archives {after} after {what}.")
}

fn standing(pr: &PrDetail, rules: Option<&Archiving>) -> String {
    match pr.state {
        PrState::Merged => {
            return format!(
                "Merged.{}",
                archives(rules.and_then(|it| it.merged_after_ms), "merging")
            );
        }
        PrState::Closed => {
            return format!(
                "Closed without merging.{}",
                archives(rules.and_then(|it| it.closed_after_ms), "closing")
            );
        }
        PrState::Draft => return "A draft, not yet ready for review.".to_owned(),
        PrState::Open => {}
    }
    let approvers = pr
        .reviews
        .iter()
        .filter(|review| review.verdict == Verdict::Approved);
    let approvers: Vec<_> = approvers.map(|review| review.author.as_str()).collect();
    let mut said = match (pr.changes_requested, approvers.as_slice()) {
        (true, _) => "Changes requested.".to_owned(),
        (false, []) => "Waiting for review.".to_owned(),
        (false, names) => format!("Approved by {}.", names.join(" and ")),
    };
    let open = pr
        .comments
        .iter()
        .filter(|c| c.path.is_some() && !c.resolved)
        .count();
    if open > 0 {
        said.push_str(&format!(" {}.", plural(open, "open comment")));
    }
    if pr.mergeable == Mergeable::Conflicts {
        said.push_str(" It has conflicts.");
    }
    said
}

fn pull_request(pr: &PrDetail, merge: Option<&str>, rules: Option<&Archiving>) -> Vec<View> {
    let heading = format!("Pull request #{}", pr.number);
    let mut views = vec![
        View::Heading { text: heading },
        View::Text {
            text: standing(pr, rules),
        },
    ];
    let mut buttons = vec![];
    if pr.state == PrState::Draft {
        buttons.push(to_get_ready());
    }
    if let Some(label) = merge {
        buttons.push(to_merge(pr, label));
        if !pr.yours {
            buttons.push(Button::new("Approve", json!({"do": "approve"})));
        }
    }
    buttons.push(Button::link("Open on GitHub", &pr.url));
    views.push(View::Buttons { buttons });

    let open = matches!(pr.state, PrState::Draft | PrState::Open);
    if !pr.checks.is_empty() {
        views.push(View::Heading {
            text: "Checks".to_owned(),
        });
        let rows = pr.checks.iter().map(|check| Row {
            icon: Some(match check.state {
                CheckState::Passed => Icon::Passed,
                CheckState::Failed => Icon::Failed,
                CheckState::Running => Icon::Running,
                CheckState::Skipped => Icon::Skipped,
            }),
            title: check.name.clone(),
            buttons: check
                .url
                .iter()
                .map(|url| Button::link("Details", url))
                .collect(),
            ..Row::default()
        });
        views.push(View::rows(rows.collect()));
        if open && pr.checks_state() == Checks::Failing {
            views.push(View::Buttons {
                buttons: vec![to_fix_checks()],
            });
        }
    }

    let reviews = pr.reviews.iter().filter_map(|review| {
        let said = match review.verdict {
            Verdict::Approved => "approved",
            Verdict::ChangesRequested => "asked for changes",
            Verdict::Commented if review.body.is_empty() => return None,
            Verdict::Commented => "commented",
        };
        let body = Some(review.body.clone()).filter(|body| !body.is_empty());
        let title = format!("{} {said}", review.author);
        Some(Row {
            icon: Some(Icon::Person),
            title,
            body,
            ..Row::default()
        })
    });
    let comments = pr
        .comments
        .iter()
        .filter(|comment| !comment.resolved)
        .map(|comment| {
            let title = match (&comment.path, comment.line) {
                (Some(path), Some(line)) => format!("{} on {path}, line {line}", comment.author),
                (Some(path), None) => format!("{} on {path}", comment.author),
                _ => comment.author.clone(),
            };
            let fix = Button::new(
                "Ask the agent to fix",
                json!({"do": "fix", "comment": comment.id}),
            );
            let (icon, body) = (Some(Icon::Person), Some(comment.body.clone()));
            Row {
                icon,
                title,
                body,
                buttons: if open { vec![fix] } else { vec![] },
                ..Row::default()
            }
        });
    let rows: Vec<_> = reviews.chain(comments).collect();
    if !rows.is_empty() {
        views.push(View::Heading {
            text: "Reviews".to_owned(),
        });
        views.push(View::rows(rows));
    }
    if open {
        views.push(View::Input {
            placeholder: format!("Comment on #{}", pr.number),
            button: "Comment".to_owned(),
            action: json!({"do": "reply"}),
        });
    }
    views
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::pr::{Check, MergeMethod};

    fn open() -> PrDetail {
        PrDetail {
            node: String::new(),
            number: 1,
            url: "https://github.com/acme/api/pull/1".into(),
            title: "Fix".into(),
            branch: "meh/fix".into(),
            state: PrState::Open,
            checks: vec![Check {
                name: "test".into(),
                state: CheckState::Failed,
                url: None,
            }],
            reviews: vec![],
            comments: vec![],
            mergeable: Mergeable::Yes,
            changes_requested: false,
            size: None,
            yours: false,
            head: String::new(),
            merges_by: MergeMethod::Merge,
            from: "acme/api".into(),
        }
    }

    #[test]
    fn it_says_when_a_merged_thread_goes() {
        let hour = 60 * 60 * 1000;
        assert_eq!(
            archives(Some(hour), "merging"),
            " Archives 1 hour after merging."
        );
        assert_eq!(
            archives(Some(72 * hour), "closing"),
            " Archives 3 days after closing."
        );
        assert_eq!(archives(None, "merging"), "");
    }

    #[test]
    fn it_offers_only_what_github_would_do() {
        let mut pr = open();
        let shown = |pr: &PrDetail, merge| {
            let views = pull_request(pr, merge, Some(&Archiving::default()));
            serde_json::to_string(&views).unwrap()
        };
        let theirs = shown(&pr, Some("Merge"));
        assert!(theirs.contains("Approve") && theirs.contains("Ask the agent to fix"));
        assert!(theirs.contains("A check failed. Merge #1"));
        pr.yours = true;
        assert!(!shown(&pr, Some("Merge")).contains("Approve"));
        pr.state = PrState::Merged;
        assert!(!shown(&pr, None).contains("Ask the agent to fix"));
    }

    #[test]
    fn the_next_step_is_the_one_thing_left_to_do() {
        let label = |pr: &PrDetail, is_running| next(pr, is_running).map(|it| it.label);
        let failing = open();
        let expected = Some("Ask the agent to fix".to_owned());
        assert_eq!(label(&failing, false), expected);
        assert_eq!(label(&failing, true), None, "it may be on it already");
        let passes = |state| PrDetail {
            checks: vec![Check {
                name: "test".into(),
                state,
                url: None,
            }],
            ..open()
        };
        let passed = passes(CheckState::Passed);
        assert_eq!(label(&passed, false).as_deref(), Some("Merge"));
        assert_eq!(label(&passes(CheckState::Running), false), None);
        let draft = PrDetail {
            state: PrState::Draft,
            ..passed.clone()
        };
        let ready = Some("Mark ready for review".to_owned());
        assert_eq!(label(&draft, false), ready);
        for waits in [
            PrDetail {
                changes_requested: true,
                ..passed.clone()
            },
            PrDetail {
                mergeable: Mergeable::Conflicts,
                ..passed.clone()
            },
            PrDetail {
                state: PrState::Merged,
                ..failing
            },
        ] {
            assert_eq!(label(&waits, false), None, "{waits:?}");
        }
    }

    #[test]
    fn at_a_glance_it_says_which_check_failed() {
        let check = |name: &str, state| Check {
            name: name.into(),
            state,
            url: None,
        };
        let mut pr = PrDetail {
            checks: vec![
                check("linux", CheckState::Passed),
                check("windows", CheckState::Failed),
            ],
            ..open()
        };
        let seen = glance(&pr);
        assert_eq!((seen.says.as_str(), seen.failed), ("#1", true));
        assert_eq!(seen.more, "windows failed");
        pr.checks.push(check("macos", CheckState::Failed));
        assert_eq!(glance(&pr).more, "2 checks failed");
        pr.state = PrState::Merged;
        assert_eq!(glance(&pr), Glance::new("#1", "Merged"));
        pr.state = PrState::Open;
        pr.checks = vec![check("linux", CheckState::Running)];
        assert_eq!(glance(&pr), Glance::new("#1", "Checks are running"));
    }

    #[test]
    fn a_comment_reaches_the_agent_quoted_and_named() {
        let comment = Comment {
            id: "1".into(),
            author: "jo".into(),
            body: "Bound it?\nNothing removes entries.".into(),
            path: Some("src/refresh.rs".into()),
            line: Some(52),
            resolved: false,
        };
        let expected = "Please fix this review comment from jo on src/refresh.rs, line 52, then \
                        push:\n\n> Bound it?\n> Nothing removes entries.";
        assert_eq!(fix(&comment), expected);
    }
}
