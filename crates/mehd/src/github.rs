//! Pull requests, through this computer's own `gh` sign-in (T10).
//!
//! One question per repository covers every open pull request in it, however many
//! threads or windows are looking (G2).

use meh_proto::{
    event::PrState,
    pr::{Check, CheckState, Comment, Mergeable, PrDetail, Review, Verdict},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, process::Stdio};
use tokio::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("GitHub's command, gh, isn't installed on this computer")]
    NoGh,
    #[error("this computer isn't signed in to GitHub. Run `gh auth login` on it")]
    SignedOut,
    #[error("{0}")]
    Refused(String),
    #[error("GitHub answered with something unexpected: {0}")]
    Unexpected(String),
}

type Result<T> = std::result::Result<T, GitHubError>;

/// For git: where it has no sign-in to GitHub of its own, use the one `gh` has. That way,
/// signing in to GitHub once on a computer is enough, and its git settings stay as they are.
pub const SIGN_IN: [&str; 2] = [
    "-c",
    "credential.https://github.com.helper=!gh auth git-credential",
];

async fn run(folder: &Path, program: &str, args: &[&str]) -> Result<String> {
    let span = meh_telemetry::process(program, args.first().copied().unwrap_or_default());
    let sign_in = (program == "git").then_some(SIGN_IN);
    let output = Command::new(program)
        .args(sign_in.into_iter().flatten())
        .args(args)
        .current_dir(folder)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound if program == "gh" => GitHubError::NoGh,
            _ => GitHubError::Refused(format!("couldn't run {program}: {error}")),
        })?;
    meh_telemetry::exited(&span, output.status.code());
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    // gh has an exit code of its own for this.
    if program == "gh" && output.status.code() == Some(4) {
        return Err(GitHubError::SignedOut);
    }
    Err(GitHubError::Refused(error))
}

async fn gh(folder: &Path, args: &[&str]) -> Result<String> {
    run(folder, "gh", args).await
}

pub async fn signed_in() -> Result<()> {
    gh(
        Path::new("."),
        &["auth", "status", "--hostname", "github.com"],
    )
    .await
    .map(drop)
}

/// The account `gh` uses here, by name.
pub async fn who() -> Result<String> {
    let name = gh(Path::new("/"), &["api", "user", "--jq", ".login"]).await?;
    Ok(name.trim().to_owned())
}

/// Push the branch and open a pull request. Returns its number.
pub async fn open(
    folder: &Path,
    branch: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<u64> {
    push(folder, branch).await?;
    let mut args = vec![
        "pr", "create", "--head", branch, "--title", title, "--body", body,
    ];
    if draft {
        args.push("--draft");
    }
    let output = gh(folder, &args).await?;
    // The last line is its address, after anything gh wanted to mention.
    let url = output
        .lines()
        .rev()
        .find(|line| line.starts_with("https://"));
    url.and_then(|url| url.rsplit('/').next()?.parse().ok())
        .ok_or_else(|| GitHubError::Unexpected(output.trim().to_owned()))
}

pub async fn push(folder: &Path, branch: &str) -> Result<()> {
    let to = format!("HEAD:refs/heads/{branch}");
    run(
        folder,
        "git",
        &["push", "--quiet", "--set-upstream", "origin", &to],
    )
    .await
    .map(drop)
}

const FIELDS: &str = "url title isDraft state headRefName mergeable mergeStateStatus
    reviewDecision viewerDidAuthor
    latestReviews(first: 30) { nodes { id state body author { login } } }
    reviewThreads(first: 60) { nodes { isResolved
        comments(first: 20) { nodes { id body path line author { login } } } } }
    comments(last: 30) { nodes { id body author { login } } }
    ";

const CHECKS: &str = "nodes {
        __typename
        ... on CheckRun { name status conclusion detailsUrl startedAt
            checkSuite { workflowRun { event workflow { name } } } }
        ... on StatusContext { context state targetUrl }
    } pageInfo { hasNextPage endCursor }";

/// The most GitHub gives at once is 100 checks, and big projects have hundreds. More pages
/// than this would be a mistake.
const PAGES: usize = 20;

/// The last commit's checks, from `after` on.
fn checks(after: Option<&str>) -> String {
    let after = after.map_or_else(String::new, |after| format!(", after: {}", json!(after)));
    format!(
        "commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{
            contexts(first: 100{after}) {{ {CHECKS} }} }} }} }} }}"
    )
}

fn contexts(pr: &Value) -> &Value {
    &pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]
}

/// Every one of these pull requests, in one question. Checks can take a few more.
pub async fn read(folder: &Path, numbers: &[u64]) -> Result<Vec<PrDetail>> {
    let fields = format!("{FIELDS} {}", checks(None));
    let all = numbers.iter().map(|number| (*number, fields.clone()));
    let mut found = ask(folder, all).await?;
    let mut every: BTreeMap<u64, Vec<Value>> = BTreeMap::new();
    let mut page = found.clone();
    for _ in 0..PAGES {
        let mut more = vec![];
        for (number, pr) in &page {
            let contexts = contexts(pr);
            let checks_so_far = every.entry(*number).or_default();
            checks_so_far.extend(nodes(contexts).cloned());
            let info = &contexts["pageInfo"];
            if let (true, Some(end)) = (info["hasNextPage"] == true, info["endCursor"].as_str()) {
                more.push((*number, checks(Some(end))));
            }
        }
        if more.is_empty() {
            break;
        }
        page = ask(folder, more.into_iter()).await?;
    }
    let read = found.iter_mut().filter_map(|(number, pr)| {
        let checks = every.remove(number).unwrap_or_default();
        parse(pr, &checks)
    });
    Ok(read.collect())
}

/// Some fields of each of these pull requests.
async fn ask(
    folder: &Path,
    each: impl Iterator<Item = (u64, String)>,
) -> Result<BTreeMap<u64, Value>> {
    let each: String = each
        .map(|(number, fields)| {
            format!("pr{number}: pullRequest(number: {number}) {{ number {fields} }}\n")
        })
        .collect();
    let query = format!(
        "query=query($owner: String!, $repo: String!) {{ repository(owner: $owner, name: $repo) {{ {each} }} }}"
    );
    // gh fills these in from the repository it's run in.
    let args = [
        "api",
        "graphql",
        "-F",
        "owner={owner}",
        "-F",
        "repo={repo}",
        "-f",
        &query,
    ];
    let output = gh(folder, &args).await?;
    let mut reply: Value =
        serde_json::from_str(&output).map_err(|e| GitHubError::Unexpected(e.to_string()))?;
    let found = match reply["data"]["repository"].take() {
        Value::Object(found) => found,
        _ => Default::default(),
    };
    let numbered = found.into_iter();
    let numbered = numbered.filter_map(|(_, pr)| Some((pr["number"].as_u64()?, pr)));
    Ok(numbered.collect())
}

fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn author(value: &Value) -> String {
    // Deleted accounts have no author at all.
    value["author"]["login"]
        .as_str()
        .unwrap_or("ghost")
        .to_owned()
}

fn parse(pr: &Value, checks: &[Value]) -> Option<PrDetail> {
    let state = match pr["state"].as_str()? {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if pr["isDraft"] == true => PrState::Draft,
        _ => PrState::Open,
    };
    let reviews = nodes(&pr["latestReviews"]).filter_map(|review| {
        let verdict = match review["state"].as_str()? {
            "APPROVED" => Verdict::Approved,
            "CHANGES_REQUESTED" => Verdict::ChangesRequested,
            "COMMENTED" => Verdict::Commented,
            _ => return None,
        };
        let (id, body) = (text(&review["id"]), text(&review["body"]));
        Some(Review {
            id,
            author: author(review),
            verdict,
            body,
        })
    });
    let on_code = nodes(&pr["reviewThreads"]).flat_map(|thread| {
        let resolved = thread["isResolved"] == true;
        nodes(&thread["comments"]).map(move |comment| Comment {
            id: text(&comment["id"]),
            author: author(comment),
            body: text(&comment["body"]),
            path: comment["path"].as_str().map(str::to_owned),
            line: comment["line"].as_u64(),
            resolved,
        })
    });
    let on_the_whole = nodes(&pr["comments"]).map(|comment| Comment {
        id: text(&comment["id"]),
        author: author(comment),
        body: text(&comment["body"]),
        path: None,
        line: None,
        resolved: false,
    });
    Some(PrDetail {
        number: pr["number"].as_u64()?,
        url: text(&pr["url"]),
        title: text(&pr["title"]),
        branch: text(&pr["headRefName"]),
        state,
        checks: newest(checks.iter())
            .into_iter()
            .filter_map(check)
            .collect(),
        reviews: reviews.collect(),
        comments: on_code.chain(on_the_whole).collect(),
        mergeable: match (pr["mergeable"].as_str(), pr["mergeStateStatus"].as_str()) {
            (Some("CONFLICTING"), _) => Mergeable::Conflicts,
            (Some("MERGEABLE"), Some("BLOCKED")) => Mergeable::Blocked,
            (Some("MERGEABLE"), _) => Mergeable::Yes,
            _ => Mergeable::Unknown,
        },
        changes_requested: pr["reviewDecision"] == "CHANGES_REQUESTED",
        yours: pr["viewerDidAuthor"] == true,
    })
}

/// GitHub lists a check again each time it runs, and only the last one counts. A failure
/// that was fixed by running it again isn't one any more.
fn newest<'a>(checks: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let which = |check: &Value| {
        let run = &check["checkSuite"]["workflowRun"];
        let name = [&check["name"], &check["context"]].map(text);
        (name, text(&run["workflow"]["name"]), text(&run["event"]))
    };
    // One that hasn't started is the newest there is.
    let when = |check: &Value| {
        let started = check["startedAt"].as_str().map(str::to_owned);
        (started.is_none() && check["status"] != "COMPLETED", started)
    };
    let mut kept: Vec<&Value> = vec![];
    for check in checks {
        match kept.iter_mut().find(|other| which(other) == which(check)) {
            Some(other) if when(other) < when(check) => *other = check,
            Some(_) => {}
            None => kept.push(check),
        }
    }
    kept
}

fn check(node: &Value) -> Option<Check> {
    if node["__typename"] == "StatusContext" {
        let state = match node["state"].as_str()? {
            "SUCCESS" => CheckState::Passed,
            "FAILURE" | "ERROR" => CheckState::Failed,
            _ => CheckState::Running,
        };
        let url = node["targetUrl"].as_str().map(str::to_owned);
        return Some(Check {
            name: text(&node["context"]),
            state,
            url,
        });
    }
    let state = match (node["status"].as_str()?, node["conclusion"].as_str()) {
        ("COMPLETED", Some("SUCCESS")) => CheckState::Passed,
        ("COMPLETED", Some("NEUTRAL" | "SKIPPED" | "STALE")) => CheckState::Skipped,
        ("COMPLETED", _) => CheckState::Failed,
        _ => CheckState::Running,
    };
    let url = node["detailsUrl"].as_str().map(str::to_owned);
    Some(Check {
        name: text(&node["name"]),
        state,
        url,
    })
}

pub async fn mark_ready(folder: &Path, number: u64) -> Result<()> {
    gh(folder, &["pr", "ready", &number.to_string()])
        .await
        .map(drop)
}

pub async fn approve(folder: &Path, number: u64) -> Result<()> {
    gh(folder, &["pr", "review", &number.to_string(), "--approve"])
        .await
        .map(drop)
}

pub async fn comment(folder: &Path, number: u64, body: &str) -> Result<()> {
    gh(
        folder,
        &["pr", "comment", &number.to_string(), "--body", body],
    )
    .await
    .map(drop)
}

/// How this repository merges, and what that's called on the button (FN1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => "Merge",
            Self::Squash => "Squash and merge",
            Self::Rebase => "Rebase and merge",
        }
    }
}

pub async fn merge_method(folder: &Path) -> Result<MergeMethod> {
    let args = ["repo", "view", "--json", "viewerDefaultMergeMethod", "--jq"];
    let args = [&args[..], &[".viewerDefaultMergeMethod"]].concat();
    Ok(match gh(folder, &args).await?.trim() {
        "SQUASH" => MergeMethod::Squash,
        "REBASE" => MergeMethod::Rebase,
        _ => MergeMethod::Merge,
    })
}

pub async fn merge(folder: &Path, number: u64, method: MergeMethod) -> Result<()> {
    let method = match method {
        MergeMethod::Merge => "--merge",
        MergeMethod::Squash => "--squash",
        MergeMethod::Rebase => "--rebase",
    };
    gh(folder, &["pr", "merge", &number.to_string(), method])
        .await
        .map(drop)
}

/// The branch pull requests go into.
pub fn default_branch(folder: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "origin/HEAD"])
        .current_dir(folder)
        .output()
        .ok()?;
    let name = String::from_utf8(output.stdout).ok()?;
    Some(name.trim().strip_prefix("origin/")?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Checks;

    #[test]
    fn reads_what_github_says() {
        let pr = json!({
            "number": 482, "url": "https://github.com/acme/api/pull/482", "title": "Fix",
            "isDraft": false, "state": "OPEN", "headRefName": "meh/fix",
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
            "reviewDecision": "CHANGES_REQUESTED",
            "latestReviews": {"nodes": [
                {"id": "r1", "state": "CHANGES_REQUESTED", "body": "", "author": {"login": "jo"}},
                {"id": "r2", "state": "DISMISSED", "body": "", "author": {"login": "sam"}},
            ]},
            "reviewThreads": {"nodes": [{"isResolved": false, "comments": {"nodes": [
                {"id": "c1", "body": "Bound it?", "path": "src/a.rs", "line": 52, "author": null},
            ]}}]},
            "comments": {"nodes": [{"id": "c2", "body": "Nice", "author": {"login": "maria"}}]},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "build", "status": "COMPLETED",
                 "conclusion": "SUCCESS", "detailsUrl": "https://x"},
                {"__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS",
                 "conclusion": null, "detailsUrl": null},
                {"__typename": "StatusContext", "context": "ci/old", "state": "ERROR",
                 "targetUrl": null},
            ]}}}}]},
        });
        let every: Vec<_> = nodes(contexts(&pr)).cloned().collect();
        let pr = parse(&pr, &every).unwrap();
        let states: Vec<_> = pr.checks.iter().map(|check| check.state).collect();
        assert_eq!(
            states,
            [CheckState::Passed, CheckState::Running, CheckState::Failed]
        );
        assert_eq!(pr.checks_state(), Checks::Failing);
        assert_eq!(pr.reviews.len(), 1, "a dismissed review no longer counts");
        assert_eq!(pr.comments[0].author, "ghost");
        assert_eq!(
            (pr.comments[0].line, pr.comments[1].path.as_deref()),
            (Some(52), None)
        );
        assert_eq!(pr.mergeable, Mergeable::Blocked);
        assert!(pr.short().changes_requested);
    }

    #[test]
    fn only_the_last_run_of_a_check_counts() {
        let run = |name: &str, workflow: &str, conclusion: Option<&str>, started: Option<&str>| {
            json!({
                "__typename": "CheckRun",
                "name": name,
                "status": if conclusion.is_some() { "COMPLETED" } else { "QUEUED" },
                "conclusion": conclusion,
                "startedAt": started,
                "checkSuite": {
                    "workflowRun": {"event": "pull_request", "workflow": {"name": workflow}}
                },
            })
        };
        let states = |checks: &[Value]| -> Vec<_> {
            let kept = newest(checks.iter()).into_iter().filter_map(check);
            kept.map(|check| (check.name, check.state)).collect()
        };
        let failed = run(
            "title",
            "Lint",
            Some("FAILURE"),
            Some("2026-12-15T10:00:00Z"),
        );
        let passed = run(
            "title",
            "Lint",
            Some("SUCCESS"),
            Some("2026-12-15T10:05:00Z"),
        );
        let title = |state| vec![("title".to_owned(), state)];
        // In whatever order they come.
        for both in [[&failed, &passed], [&passed, &failed]] {
            let both = both.map(Clone::clone);
            assert_eq!(states(&both), title(CheckState::Passed));
        }
        let again = run("title", "Lint", None, None);
        assert_eq!(states(&[failed.clone(), again]), title(CheckState::Running));
        // Another workflow's check of that name is another check.
        let other = run(
            "title",
            "Docs",
            Some("SUCCESS"),
            Some("2026-12-15T10:05:00Z"),
        );
        assert_eq!(states(&[failed, other]).len(), 2);
    }

    #[test]
    fn a_new_pull_request_with_no_checks_is_fine() {
        let pr = json!({"number": 1, "state": "OPEN", "isDraft": true, "url": "u", "commits":
            {"nodes": [{"commit": {"statusCheckRollup": null}}]}});
        let every: Vec<_> = nodes(contexts(&pr)).cloned().collect();
        let pr = parse(&pr, &every).unwrap();
        assert_eq!(
            (pr.state, pr.checks_state()),
            (PrState::Draft, Checks::None)
        );
    }
}
