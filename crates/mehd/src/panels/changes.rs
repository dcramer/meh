//! What the thread changed, and its pull request (FN1 to FN3).

use super::{Context, Panel, say, show};
use crate::{adapter::Reply, github, worktree};
use meh_link::shared::Archiving;
use meh_proto::{
    content::Block,
    event::{Checks, PrState},
    pr::{CheckState, Comment, Mergeable, PrDetail, Verdict},
    ui::{Button, Icon, Row, Shown, View},
};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct Changes;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Action {
    Diff { path: String },
    Open,
    Ready,
    Approve,
    Merge,
    Reply { text: String },
    Fix { comment: String },
    FixChecks,
}

impl Panel for Changes {
    fn id(&self) -> &'static str {
        "changes"
    }

    fn name(&self) -> &'static str {
        "Changes"
    }

    fn badge(&self, context: &Context<'_>) -> Option<u32> {
        let local = context
            .desk
            .worker()
            .local(context.thread)
            .ok()
            .filter(|l| !l.removed)?;
        let count = worktree::changes(&local.worktree).ok()?.len() as u32;
        (count > 0).then_some(count)
    }

    fn act<'a>(&'a self, context: Context<'a>, action: Value) -> Reply<'a, Shown> {
        Box::pin(async move {
            if action.is_null() {
                return overview(&context).await.map(show);
            }
            let action = serde_json::from_value(action).map_err(say)?;
            if let Action::Diff { path } = &action {
                return diff(&context, path).await.map(show);
            }
            let toast = Some(perform(&context, action).await?);
            Ok(Shown {
                view: overview(&context).await?,
                toast,
            })
        })
    }
}

/// Returns what was done, in the button's own words (V9).
async fn perform(context: &Context<'_>, action: Action) -> Result<String, String> {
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
    Ok(match action {
        Action::Diff { .. } => unreachable!("only looks"),
        Action::Open => {
            // The agent knows what it did, so it writes the description.
            tell("Commit what's left, then open a pull request with meh's pr_open tool.".into())
                .await?;
            "Asked for a pull request".to_owned()
        }
        Action::Ready => {
            let (folder, number) = desk.pr_place(thread)?;
            github::mark_ready(&folder, number).await.map_err(say)?;
            desk.refresh_pr(thread, number).await?;
            "Marked ready for review".to_owned()
        }
        Action::Approve => {
            let (folder, number) = desk.pr_place(thread)?;
            github::approve(&folder, number).await.map_err(say)?;
            desk.refresh_pr(thread, number).await?;
            format!("Approved #{number}")
        }
        Action::Merge => {
            desk.merge_pr(thread).await?;
            "Merged".to_owned()
        }
        Action::Reply { text } => {
            let (folder, number) = desk.pr_place(thread)?;
            github::comment(&folder, number, &text).await.map_err(say)?;
            desk.refresh_pr(thread, number).await?;
            "Commented".to_owned()
        }
        Action::Fix { comment } => {
            let pr = desk
                .known_pr(thread)
                .ok_or("this thread has no pull request")?;
            let found = pr.comments.iter().find(|c| c.id == comment);
            tell(fix(found.ok_or("that comment is gone")?)).await?;
            "Sent to the agent".to_owned()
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
            // The guidance arrives with the job, not in a prompt long before (JS4).
            tell(format!(
                "These checks failed on #{}:\n{}\n\nFind out why and fix only what this pull \
                 request caused. Never skip or weaken a check.",
                pr.number,
                list.collect::<Vec<_>>().join("\n")
            ))
            .await?;
            "Sent to the agent".to_owned()
        }
    })
}

/// Quoted and named, so the agent can tell a reviewer's words from yours (FN2).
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

async fn diff(context: &Context<'_>, path: &str) -> Result<View, String> {
    let tree = context
        .desk
        .worker()
        .local(context.thread)
        .map_err(say)?
        .worktree;
    let name = path.to_owned();
    let text = tokio::task::spawn_blocking(move || worktree::diff(&tree, &name)).await;
    let text = text.map_err(say)?.map_err(say)?;
    Ok(View::Diff {
        path: path.to_owned(),
        text,
    })
}

async fn overview(context: &Context<'_>) -> Result<View, String> {
    let Context { desk, thread, .. } = *context;
    let local = desk.worker().local(thread).map_err(say)?;
    let files = if local.removed {
        vec![]
    } else {
        let tree = local.worktree.clone();
        tokio::task::spawn_blocking(move || worktree::changes(&tree))
            .await
            .map_err(say)?
            .map_err(say)?
    };
    let rows = files.iter().map(|file| Row {
        title: file.path.clone(),
        mono: true,
        counts: Some((file.added, file.removed)),
        open: Some(json!({"do": "diff", "path": file.path})),
        ..Row::default()
    });
    let rows: Vec<_> = rows.collect();
    let mut children = vec![];
    match desk.read_pr(thread).await {
        Ok(Some(pr)) => {
            let merge = match pr.state {
                PrState::Open => desk
                    .merge_method(thread)
                    .await
                    .ok()
                    .map(|method| method.label()),
                _ => None,
            };
            let summary = desk.worker().summary(thread).map_err(say)?;
            let project = desk.worker().project(thread).map_err(say)?;
            let rules = desk
                .state()
                .projects
                .get(&project)
                .map(|project| project.archiving.clone());
            // Those stay as they are.
            let stays = summary.pinned || summary.restored || summary.archived.is_some();
            let rules = rules.filter(|_| !stays);
            let never = Archiving {
                merged_after_ms: None,
                closed_after_ms: None,
                empty_after_ms: None,
            };
            children.extend(pull_request(&pr, merge, &rules.unwrap_or(never)));
        }
        Ok(None) if !rows.is_empty() => {
            let open = Button::new("Open a pull request", json!({"do": "open"})).primary();
            children.push(View::Buttons {
                buttons: vec![open],
            });
        }
        Ok(None) => {}
        Err(error) => children.push(View::Quiet { text: error }),
    }
    if local.removed {
        let text = "This thread's folder was cleaned up. A message brings it back.".to_owned();
        children.push(View::Quiet { text });
    } else if rows.is_empty() && children.is_empty() {
        let (title, text) = ("No changes yet", "Files the agent edits show up here.");
        return Ok(View::Nothing {
            title: title.into(),
            text: text.into(),
        });
    } else {
        children.push(View::Rows { rows });
    }
    Ok(View::Column { children })
}

fn plural(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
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

/// One sentence on where it stands (V8).
fn standing(pr: &PrDetail, rules: &Archiving) -> String {
    match pr.state {
        PrState::Merged => return format!("Merged.{}", archives(rules.merged_after_ms, "merging")),
        PrState::Closed => {
            return format!(
                "Closed without merging.{}",
                archives(rules.closed_after_ms, "closing")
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

fn pull_request(pr: &PrDetail, merge: Option<&str>, rules: &Archiving) -> Vec<View> {
    let heading = format!("Pull request #{}", pr.number);
    let mut views = vec![
        View::Heading { text: heading },
        View::Text {
            text: standing(pr, rules),
        },
    ];
    let mut buttons = vec![];
    if pr.state == PrState::Draft {
        buttons.push(Button::new("Mark ready for review", json!({"do": "ready"})).primary());
    }
    if let Some(label) = merge {
        let failing = pr.checks_state() == Checks::Failing;
        let but = if failing { "A check failed. " } else { "" };
        let question = format!("{but}Merge #{} into the default branch?", pr.number);
        let button = Button::new(label, json!({"do": "merge"})).confirm(question);
        let ready = !failing && matches!(pr.mergeable, Mergeable::Yes | Mergeable::Unknown);
        buttons.push(if ready { button.primary() } else { button });
        if !pr.yours {
            buttons.push(Button::new("Approve", json!({"do": "approve"})));
        }
    }
    buttons.push(Button::link("Open on GitHub", &pr.url));
    views.push(View::Buttons { buttons });

    // Nothing's left to fix once it's merged or closed.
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
        views.push(View::Rows {
            rows: rows.collect(),
        });
        if open && pr.checks_state() == Checks::Failing {
            let fix = Button::new("Ask the agent to fix", json!({"do": "fix_checks"}));
            views.push(View::Buttons { buttons: vec![fix] });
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
        views.push(View::Rows { rows });
    }
    if open {
        views.push(View::Input {
            placeholder: format!("Comment on #{}", pr.number),
            button: "Comment".to_owned(),
            action: json!({"do": "reply"}),
        });
    }
    views.push(View::Heading {
        text: "Files".to_owned(),
    });
    views
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::pr::Check;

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
        let mut pr = PrDetail {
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
            yours: false,
        };
        let shown = |pr: &PrDetail, merge| {
            let views = pull_request(pr, merge, &Archiving::default());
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
