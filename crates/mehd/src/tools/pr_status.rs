use crate::cli_error::CliError;
use meh_daemon_common::formatting::truncate;
use meh_proto::{
    cached::Cached,
    pr::{Check, CheckState, Comment, Dropped, Mergeable, PrDetail, Review, Verdict},
};
use serde::Serialize;
use std::ops::Not;

const MAX_ITEMS: usize = 20;
const MAX_CHECKS_PER_STATE: usize = 30;
const MAX_BODY_BYTES: usize = 1_000;

#[derive(Serialize)]
struct PrStatusView<'a> {
    number: u64,
    title: &'a str,
    url: &'a str,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    head: Option<&'a str>,
    as_of_ms: u64,
    state: meh_proto::event::PrState,
    mergeable: Mergeable,
    #[serde(skip_serializing_if = "Not::not")]
    changes_requested: bool,
    #[serde(skip_serializing_if = "Not::not")]
    behind: bool,
    #[serde(skip_serializing_if = "Not::not")]
    needs_review: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_merge_by: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_queue_position: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dropped_from_queue: Option<Dropped>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<meh_proto::pr::Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<ChecksView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    reviews: Vec<ReviewView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reviews_truncated: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    comments: Vec<CommentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comments_truncated: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_comments_omitted: Option<usize>,
    #[serde(skip_serializing_if = "Not::not")]
    stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_error: Option<&'a str>,
}

#[derive(Serialize)]
struct ChecksView<'a> {
    #[serde(skip_serializing_if = "is_zero")]
    passed: usize,
    #[serde(skip_serializing_if = "is_zero")]
    skipped: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failed: Vec<CheckView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cancelled: Vec<CheckView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    running: Vec<CheckView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncated: Option<usize>,
}

#[derive(Serialize)]
struct CheckView<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<&'a str>,
}

#[derive(Serialize)]
struct ReviewView<'a> {
    author: &'a str,
    verdict: Verdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

#[derive(Serialize)]
struct CommentView<'a> {
    author: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<u64>,
    body: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn check_view(check: &Check) -> CheckView<'_> {
    CheckView {
        name: &check.name,
        url: check.url.as_deref().filter(|url| !url.is_empty()),
    }
}

fn cap_checks<'a>(items: &mut Vec<CheckView<'a>>) -> usize {
    let extra = items.len().saturating_sub(MAX_CHECKS_PER_STATE);
    items.truncate(MAX_CHECKS_PER_STATE);
    extra
}

fn checks_view(checks: &[Check]) -> Option<ChecksView<'_>> {
    if checks.is_empty() {
        return None;
    }
    let mut passed = 0;
    let mut skipped = 0;
    let mut failed = vec![];
    let mut cancelled = vec![];
    let mut running = vec![];
    for check in checks {
        match check.state {
            CheckState::Passed => passed += 1,
            CheckState::Skipped => skipped += 1,
            CheckState::Running => running.push(check_view(check)),
            CheckState::Failed if check.was_cancelled => cancelled.push(check_view(check)),
            CheckState::Failed => failed.push(check_view(check)),
        }
    }
    let extra = cap_checks(&mut failed) + cap_checks(&mut cancelled) + cap_checks(&mut running);
    Some(ChecksView {
        passed,
        skipped,
        failed,
        cancelled,
        running,
        truncated: (extra > 0).then_some(extra),
    })
}

fn reviews_view(reviews: &[Review]) -> (Vec<ReviewView<'_>>, Option<usize>) {
    let useful: Vec<&Review> = reviews
        .iter()
        .filter(|review| review.verdict != Verdict::Commented || !review.body.trim().is_empty())
        .collect();
    let omitted = useful.len().checked_sub(MAX_ITEMS).filter(|&n| n > 0);
    let skip = useful.len().saturating_sub(MAX_ITEMS);
    let shown = useful
        .into_iter()
        .skip(skip)
        .map(|review| {
            let trimmed = review.body.trim();
            ReviewView {
                author: &review.author,
                verdict: review.verdict,
                body: (!trimmed.is_empty()).then(|| truncate(trimmed, MAX_BODY_BYTES)),
            }
        })
        .collect();
    (shown, omitted)
}

fn comments_view(comments: &[Comment]) -> (Vec<CommentView<'_>>, Option<usize>, Option<usize>) {
    let mut resolved = 0;
    let mut general = vec![];
    let mut inline = vec![];
    for (index, comment) in comments.iter().enumerate() {
        if comment.resolved {
            resolved += 1;
        } else if comment.path.as_deref().is_none_or(str::is_empty) {
            general.push((index, comment));
        } else {
            inline.push((index, comment));
        }
    }
    let total_unresolved = general.len() + inline.len();
    let truncated = total_unresolved.checked_sub(MAX_ITEMS).filter(|&n| n > 0);
    let mut picked: Vec<(usize, &Comment)> = if total_unresolved <= MAX_ITEMS {
        general.into_iter().chain(inline).collect()
    } else {
        let general_take = general.len().min(MAX_ITEMS);
        let inline_take = MAX_ITEMS.saturating_sub(general_take);
        let general_skip = general.len().saturating_sub(general_take);
        let inline_skip = inline.len().saturating_sub(inline_take);
        general
            .into_iter()
            .skip(general_skip)
            .chain(inline.into_iter().skip(inline_skip))
            .collect()
    };
    picked.sort_by_key(|(index, _)| *index);
    let shown = picked
        .into_iter()
        .map(|(_, comment)| CommentView {
            author: &comment.author,
            path: comment.path.as_deref().filter(|path| !path.is_empty()),
            line: comment.line,
            body: truncate(comment.body.trim(), MAX_BODY_BYTES),
        })
        .collect();
    (shown, truncated, (resolved > 0).then_some(resolved))
}

pub fn render(known: &Cached<PrDetail>) -> Result<String, CliError> {
    let pr = &known.is;
    let (reviews, reviews_truncated) = reviews_view(&pr.reviews);
    let (comments, comments_truncated, resolved_comments_omitted) = comments_view(&pr.comments);
    let view = PrStatusView {
        number: pr.number,
        title: &pr.title,
        url: &pr.url,
        branch: &pr.branch,
        base: (!pr.merging.into.is_empty()).then_some(pr.merging.into.as_str()),
        head: (!pr.head.is_empty()).then_some(pr.head.as_str()),
        as_of_ms: known.as_of_ms,
        state: pr.state,
        mergeable: pr.mergeable,
        changes_requested: pr.changes_requested,
        behind: pr.merging.is_behind,
        needs_review: pr.merging.needs_review,
        auto_merge_by: pr.merging.set_by.as_deref(),
        merge_queue_position: pr.merging.queued.as_ref().map(|q| q.position),
        dropped_from_queue: pr.merging.dropped,
        size: pr.size,
        checks: checks_view(&pr.checks),
        reviews,
        reviews_truncated,
        comments,
        comments_truncated,
        resolved_comments_omitted,
        stale: known.trouble.is_some(),
        refresh_error: known.trouble.as_deref(),
    };
    serde_json::to_string(&view).map_err(|e| CliError::from(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        event::PrState,
        pr::{MergeMethod, Merging},
    };
    use serde_json::{Value, json};

    fn sample() -> Cached<PrDetail> {
        Cached {
            is: PrDetail {
                node: "PR_kwDO123".into(),
                number: 482,
                url: "https://github.com/acme/api/pull/482".into(),
                title: "Fix login race".into(),
                branch: "meh/fix-login".into(),
                state: PrState::Open,
                checks: vec![
                    Check {
                        name: "test-linux".into(),
                        state: CheckState::Failed,
                        url: Some("https://github.com/acme/api/actions/runs/1".into()),
                        took_ms: Some(42_000),
                        was_cancelled: false,
                    },
                    Check {
                        name: "lint".into(),
                        state: CheckState::Running,
                        url: None,
                        took_ms: None,
                        was_cancelled: false,
                    },
                    Check {
                        name: "build".into(),
                        state: CheckState::Passed,
                        url: Some("https://github.com/acme/api/actions/runs/2".into()),
                        took_ms: Some(12_000),
                        was_cancelled: false,
                    },
                ],
                reviews: vec![
                    Review {
                        id: "PRR_1".into(),
                        author: "maria".into(),
                        verdict: Verdict::ChangesRequested,
                        body: "Handle timeout too.".into(),
                    },
                    Review {
                        id: "PRR_2".into(),
                        author: "jo".into(),
                        verdict: Verdict::Commented,
                        body: "   ".into(),
                    },
                ],
                comments: vec![
                    Comment {
                        id: "PRRC_1".into(),
                        author: "jo".into(),
                        body: "Bound retries?".into(),
                        path: Some("src/auth.rs".into()),
                        line: Some(52),
                        resolved: false,
                    },
                    Comment {
                        id: "PRRC_2".into(),
                        author: "jo".into(),
                        body: "Typo".into(),
                        path: Some("src/auth.rs".into()),
                        line: Some(10),
                        resolved: true,
                    },
                ],
                mergeable: Mergeable::Yes,
                changes_requested: true,
                size: None,
                yours: true,
                head: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b".into(),
                merges_by: MergeMethod::Squash,
                from: "acme/api".into(),
                merging: Merging {
                    into: "main".into(),
                    ..Merging::default()
                },
            },
            as_of_ms: 1_797_300_000_000,
            trouble: None,
        }
    }

    #[test]
    fn pr_status_is_compact_filtered_json() {
        let raw = render(&sample()).unwrap();
        assert!(!raw.contains('\n'), "compact JSON: {raw}");
        let got: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            got,
            json!({
                "number": 482,
                "title": "Fix login race",
                "url": "https://github.com/acme/api/pull/482",
                "branch": "meh/fix-login",
                "base": "main",
                "head": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b",
                "as_of_ms": 1_797_300_000_000_u64,
                "state": "open",
                "mergeable": "yes",
                "changes_requested": true,
                "checks": {
                    "passed": 1,
                    "failed": [{"name": "test-linux", "url": "https://github.com/acme/api/actions/runs/1"}],
                    "running": [{"name": "lint"}]
                },
                "reviews": [{"author": "maria", "verdict": "changes_requested", "body": "Handle timeout too."}],
                "comments": [{"author": "jo", "path": "src/auth.rs", "line": 52, "body": "Bound retries?"}],
                "resolved_comments_omitted": 1
            })
        );
    }

    #[test]
    fn general_comments_are_not_buried_behind_inline_comments() {
        let mut pr = sample();
        pr.is.comments = (0..25)
            .map(|n| Comment {
                id: format!("I{n}"),
                author: "bot".into(),
                body: format!("inline {n}"),
                path: Some("src/lib.rs".into()),
                line: Some(n),
                resolved: false,
            })
            .collect();
        pr.is.comments.push(Comment {
            id: "G1".into(),
            author: "maria".into(),
            body: "Please also update migrations.".into(),
            path: None,
            line: None,
            resolved: false,
        });
        let got: Value = serde_json::from_str(&render(&pr).unwrap()).unwrap();
        let comments = got["comments"].as_array().unwrap();
        assert_eq!(comments.len(), MAX_ITEMS);
        assert_eq!(got["comments_truncated"], 6);
        assert!(
            comments
                .iter()
                .any(|c| c["body"] == "Please also update migrations."),
            "{got}"
        );
    }

    #[test]
    fn stale_pr_includes_refresh_error() {
        let mut pr = sample();
        pr.trouble = Some("rate limited".into());
        let got: Value = serde_json::from_str(&render(&pr).unwrap()).unwrap();
        assert_eq!(got["stale"], true);
        assert_eq!(got["refresh_error"], "rate limited");
    }
}
