use crate::gateway::shared::{
    error::{Error, Result},
    github::{GitHub, refused},
};
use meh_link::build::hex;
use meh_proto::{
    ci_watch::{BuildOutcome, BuildStatus, WatchTarget},
    event::PrState,
    pr::{
        Check, CheckState, Comment, Dropped, MergeMethod, Mergeable, Merging, NewPr, PrChange,
        PrDetail, PrId, Queued, Review, Size, Verdict,
    },
    remote::Repository,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt::{self, Write},
};

const PEEKED_AT_ONCE: usize = 20;
const READ_AT_ONCE: usize = 20;
const FOUND_AT_ONCE: usize = 20;
const BUILT_AT_ONCE: usize = 20;
const PAGES: usize = 100;
const TOO_MUCH_AT_ONCE: &str = "RESOURCE_LIMITS_EXCEEDED";
const IS_THERE_ALREADY: &str = "already exists";
const CANT_BE_SEEN: [&str; 2] = ["NOT_FOUND", "FORBIDDEN"];

pub type Each<T, K = PrId> = BTreeMap<K, Result<T>>;

struct Said {
    is: Value,
    errors: Vec<Value>,
}

struct Page {
    is: Value,
    contexts: Value,
}

struct WithChecks {
    is: Value,
    checks: Vec<Value>,
}

fn cant_be_seen(error: &Value) -> bool {
    let kind = error["type"].as_str();
    kind.is_some_and(|kind| CANT_BE_SEEN.contains(&kind))
}

fn within(owner: &str, name: &str, fields: &str) -> String {
    let (owner, name) = (json!(owner), json!(name));
    format!("repository(owner: {owner}, name: {name}) {{ {fields} }}")
}

fn halves(repository: &str) -> (&str, &str) {
    repository.split_once('/').unwrap_or_default()
}

fn named(repository: &str) -> Result<Repository> {
    let its = repository.parse::<Repository>().ok();
    let is_it = |its: &Repository| {
        its.on_github().is_some() && its.to_string().eq_ignore_ascii_case(repository)
    };
    its.filter(is_it)
        .ok_or_else(|| refused("that repository isn't on GitHub"))
}

pub fn is_on_github(id: &PrId) -> Result<()> {
    let its = id.repository().on_github().map(drop);
    its.ok_or_else(|| refused(format!("{id} isn't on GitHub")))
}

pub fn are_on_github(new: &NewPr) -> Result<()> {
    named(&new.repository).and(named(&new.from)).map(drop)
}

fn only_on_github<T>(ids: &[PrId]) -> (Vec<PrId>, Each<T>) {
    let (mut ours, mut others) = (vec![], Each::new());
    for id in ids {
        match is_on_github(id) {
            Ok(()) => ours.push(id.clone()),
            Err(why) => drop(others.insert(id.clone(), Err(why))),
        }
    }
    (ours, others)
}

async fn tell(github: &GitHub, mutation: &str, input: Value) -> Result<Value> {
    let kind = format!("{}{}Input", mutation[..1].to_uppercase(), &mutation[1..]);
    let result = match mutation {
        "createPullRequest" => "pullRequest { number }",
        _ => "clientMutationId",
    };
    let query = format!("mutation($input: {kind}!) {{ {mutation}(input: $input) {{ {result} }} }}");
    let (mut said, errors) = github.ask(&query, json!({"input": input})).await?;
    match errors.first() {
        Some(error) => Err(refused(text(&error["message"]))),
        None => Ok(said[mutation].take()),
    }
}

pub struct Opened {
    pub id: PrId,
    pub is_new: bool,
}

pub async fn open(github: &GitHub, new: &NewPr) -> Result<Opened> {
    let (into, from) = (named(&new.repository)?, named(&new.from)?);
    let (owner, name) = into.on_github().unwrap_or_default();
    let (from_owner, from_name) = from.on_github().unwrap_or_default();
    let query = "query($owner: String!, $name: String!, $fromOwner: String!, $fromName: String!) {
            into: repository(owner: $owner, name: $name) { id defaultBranchRef { name } }
            from: repository(owner: $fromOwner, name: $fromName) { id parent { id } } }";
    let variables = json!({
        "owner": owner, "name": name, "fromOwner": from_owner, "fromName": from_name,
    });
    let (said, errors) = github.ask(query, variables).await?;
    if let Some(error) = errors.first() {
        return Err(refused(text(&error["message"])));
    }
    let from = &said["from"];
    if ![&from["id"], &from["parent"]["id"]].contains(&&said["into"]["id"]) {
        let (from, into) = (&new.from, &new.repository);
        return Err(refused(format!("{from} isn't a fork of {into}")));
    }
    let input = json!({
        "repositoryId": said["into"]["id"],
        "headRepositoryId": said["from"]["id"],
        "baseRefName": said["into"]["defaultBranchRef"]["name"],
        "headRefName": new.branch,
        "title": new.title,
        "body": new.body,
        "draft": new.draft,
    });
    let opened = match tell(github, "createPullRequest", input).await {
        Err(Error::Refused(why)) if why.contains(IS_THERE_ALREADY) => {
            let branch = Branch {
                repository: new.from.clone(),
                name: new.branch.clone(),
            };
            let there = find(github, &[branch]).await?.into_values().next();
            let id = there.transpose()?.flatten().ok_or_else(|| refused(why))?;
            return Ok(Opened { id, is_new: false });
        }
        opened => opened?,
    };
    let number = opened["pullRequest"]["number"].as_u64();
    let id = number.and_then(|number| PrId::new(&new.repository, number).ok());
    let id = id.ok_or_else(|| refused("GitHub didn't say which pull request it opened"))?;
    Ok(Opened { id, is_new: true })
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Branch {
    pub repository: String,
    pub name: String,
}

impl fmt::Display for Branch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} in {}", self.name, self.repository)
    }
}

fn newest_from(Said { is, errors }: &Said) -> Result<Option<PrId>> {
    let parent = &is["parent"];
    let is_whole = |its: &Value| its["pullRequests"].is_object();
    let Some(own) = is["id"].as_str().filter(|_| is_whole(is)) else {
        return match errors.first().is_some_and(cant_be_seen) {
            true => Ok(None),
            false => Err(Error::Unreachable("GitHub")),
        };
    };
    if parent.is_object() && !is_whole(parent) {
        return Err(Error::Unreachable("GitHub"));
    }
    let all = nodes(&is["pullRequests"]).chain(nodes(&parent["pullRequests"]));
    let its = all.filter(|pr| pr["headRepository"]["id"] == own);
    let newest = its.max_by_key(|pr| text(&pr["createdAt"]));
    Ok(newest.and_then(|pr| PrId::of_url(pr["url"].as_str()?)))
}

fn asks_for_newest(branch: &Branch) -> String {
    let (owner, name) = halves(&branch.repository);
    let open = format!(
        "pullRequests(first: 100, states: OPEN, headRefName: {},
            orderBy: {{ field: CREATED_AT, direction: DESC }}
        ) {{ nodes {{ url createdAt headRepository {{ id }} }} }}",
        json!(branch.name)
    );
    within(owner, name, &format!("id {open} parent {{ {open} }}"))
}

fn rest_failed<K: Clone + Ord, T>(found: &mut Each<T, K>, rest: &[K], error: Error) -> Result<()> {
    if found.is_empty() {
        return Err(error);
    }
    let failed = rest.iter().map(|id| (id.clone(), Err(error.clone())));
    found.extend(failed);
    Ok(())
}

pub async fn find(github: &GitHub, branches: &[Branch]) -> Result<Each<Option<PrId>, Branch>> {
    let mut found = Each::new();
    for (at, some) in branches.chunks(FOUND_AT_ONCE).enumerate() {
        let each: Vec<_> = some.iter().map(|its| (its, asks_for_newest(its))).collect();
        let said = match of_each(github, 'b', &each).await {
            Ok(said) => said.into_iter(),
            Err(error) => {
                rest_failed(&mut found, &branches[at * FOUND_AT_ONCE..], error)?;
                break;
            }
        };
        found.extend(said.map(|(branch, said)| (branch, said.and_then(|its| newest_from(&its)))));
    }
    Ok(found)
}

pub async fn change(github: &GitHub, pr: &PrDetail, change: &PrChange) -> Result<()> {
    let id = &pr.node;
    let how = match pr.merges_by {
        MergeMethod::Merge => "MERGE",
        MergeMethod::Squash => "SQUASH",
        MergeMethod::Rebase => "REBASE",
    };
    let as_it_is = json!({"pullRequestId": id, "expectedHeadOid": pr.head});
    let merges = json!({"pullRequestId": id, "expectedHeadOid": pr.head, "mergeMethod": how});
    let (mutation, input) = match change {
        PrChange::Ready => (
            "markPullRequestReadyForReview",
            json!({"pullRequestId": id}),
        ),
        PrChange::Approve { seen } => {
            let mut approves = json!({"pullRequestId": id, "event": "APPROVE"});
            if let Some(seen) = seen {
                approves["commitOID"] = json!(seen);
            }
            ("addPullRequestReview", approves)
        }
        PrChange::Comment { text } => ("addComment", json!({"subjectId": id, "body": text})),
        PrChange::Merge { .. } if pr.merging.has_queue => ("enqueuePullRequest", as_it_is),
        PrChange::Merge { .. } => ("mergePullRequest", merges),
        PrChange::MergeWhenReady { .. } if pr.merging.has_queue => {
            ("enablePullRequestAutoMerge", as_it_is)
        }
        PrChange::MergeWhenReady { .. } => ("enablePullRequestAutoMerge", merges),
        PrChange::DontMerge if pr.merging.queued.is_some() => {
            ("dequeuePullRequest", json!({"id": id}))
        }
        PrChange::DontMerge => ("disablePullRequestAutoMerge", json!({"pullRequestId": id})),
        PrChange::UpdateBranch => ("updatePullRequestBranch", as_it_is),
    };
    tell(github, mutation, input).await.map(drop)
}

async fn of_each<K: Ord + Clone + fmt::Display>(
    github: &GitHub,
    letter: char,
    each: &[(&K, String)],
) -> Result<Each<Said, K>> {
    let (mut found, mut left) = (Each::new(), vec![each]);
    while let Some(some) = left.pop() {
        match (of_some(github, letter, some).await?, some) {
            (Some(all), _) => found.extend(all),
            (None, [(one, _)]) => {
                let why = refused(format!("GitHub can't say all of {one} at once"));
                found.insert((*one).clone(), Err(why));
            }
            (None, _) => {
                let (one, other) = some.split_at(some.len() / 2);
                left.extend([other, one]);
            }
        }
    }
    Ok(found)
}

async fn of_some<K: Ord + Clone>(
    github: &GitHub,
    letter: char,
    each: &[(&K, String)],
) -> Result<Option<Each<Said, K>>> {
    let mut query = "query {".to_owned();
    for (at, (_, asked)) in each.iter().enumerate() {
        let _ = write!(query, " {letter}{at}: {asked}");
    }
    query.push('}');
    let (mut said, errors) = github.ask(&query, json!({})).await?;
    if errors.iter().any(|error| error["type"] == TOO_MUCH_AT_ONCE) {
        return Ok(None);
    }
    let found = each.iter().enumerate().map(|(at, (of, _))| {
        let name = format!("{letter}{at}");
        let its = errors
            .iter()
            .filter(|error| error["path"][0] == name.as_str());
        let said = Said {
            is: said[&name].take(),
            errors: its.cloned().collect(),
        };
        ((*of).clone(), Ok(said))
    });
    Ok(Some(found.collect()))
}

async fn with_checks<K: Ord + Clone + fmt::Display>(
    github: &GitHub,
    letter: char,
    all: &[&K],
    asks: impl Fn(&K, Option<&str>) -> String,
    reads: impl Fn(&K, Said) -> Result<Page>,
) -> Result<Each<WithChecks, K>> {
    let mut found = Each::<WithChecks, K>::new();
    let mut left: Vec<(&K, Option<String>)> = all.iter().map(|of| (*of, None)).collect();
    for _ in 0..PAGES {
        if left.is_empty() {
            break;
        }
        let each = left
            .iter()
            .map(|(of, after)| (*of, asks(of, after.as_deref())));
        let each: Vec<_> = each.collect();
        let mut said = of_each(github, letter, &each).await?;
        let mut more = vec![];
        for (of, after) in left {
            let Some(said) = said.remove(of) else {
                continue;
            };
            let is_there = |page: &Page| after.is_none() || page.contexts.is_object();
            let page = said.and_then(|said| reads(of, said));
            let page = page.and_then(|page| match is_there(&page) {
                true => Ok(page),
                false => Err(Error::Unreachable("GitHub")),
            });
            let Page { is, contexts } = match page {
                Ok(page) => page,
                Err(error) => {
                    found.insert(of.clone(), Err(error));
                    continue;
                }
            };
            let empty = WithChecks { is, checks: vec![] };
            let so_far = found.entry(of.clone()).or_insert(Ok(empty));
            if let Ok(so_far) = so_far {
                so_far.checks.extend(nodes(&contexts).cloned());
            }
            let info = &contexts["pageInfo"];
            if let (true, Some(end)) = (info["hasNextPage"] == true, info["endCursor"].as_str()) {
                more.push((of, Some(end.to_owned())));
            }
        }
        left = more;
    }
    for (of, _) in left {
        let why = refused(format!("{of} has more checks than meh can read"));
        found.insert(of.clone(), Err(why));
    }
    Ok(found)
}

fn asks_for_a_pr(id: &PrId, fields: &str) -> String {
    let number = id.number();
    let pr =
        format!("viewerDefaultMergeMethod pullRequest(number: {number}) {{ number {fields} }}");
    let (owner, name) = id.repository().on_github().unwrap_or_default();
    within(owner, name, &pr)
}

fn pr_in(id: &PrId, Said { mut is, errors }: Said) -> Result<Value> {
    let merges = is["viewerDefaultMergeMethod"].take();
    let mut pr = is["pullRequest"].take();
    if !pr.is_object() {
        return Err(refused(errors.first().map_or_else(
            || format!("GitHub can't find {id}"),
            |why| text(&why["message"]),
        )));
    }
    pr["merges"] = merges;
    Ok(pr)
}

async fn read_some(github: &GitHub, ids: &[PrId]) -> Result<Each<PrDetail>> {
    let asks = |id: &PrId, after: Option<&str>| {
        let checks = of_last_commit(&checks(after));
        let fields = if after.is_none() { FIELDS } else { "" };
        asks_for_a_pr(id, &format!("{fields} {checks}"))
    };
    let reads = |id: &PrId, said| {
        let is = pr_in(id, said)?;
        let contexts = contexts(&is).clone();
        Ok(Page { is, contexts })
    };
    let ids: Vec<_> = ids.iter().collect();
    let found = with_checks(github, 'p', &ids, asks, reads).await?;
    let read = found.into_iter().map(|(id, found)| {
        let odd = || refused(format!("GitHub said something odd about {id}"));
        let pr = found.and_then(|its| parse(&its.is, &its.checks).ok_or_else(odd));
        (id, pr)
    });
    Ok(read.collect())
}

pub async fn peek(github: &GitHub, ids: &[PrId]) -> Result<Each<String>> {
    let (ids, mut found) = only_on_github(ids);
    for (at, some) in ids.chunks(PEEKED_AT_ONCE).enumerate() {
        let each = some.iter().map(|id| (id, asks_for_a_pr(id, PEEKED)));
        let each: Vec<_> = each.collect();
        let some = match of_each(github, 'p', &each).await {
            Ok(some) => some,
            Err(error) => {
                rest_failed(&mut found, &ids[at * PEEKED_AT_ONCE..], error)?;
                break;
            }
        };
        let mark = |pr: Value| hex(Sha256::new_with_prefix(pr.to_string()));
        found.extend(some.into_iter().map(|(id, said)| {
            let pr = said.and_then(|said| pr_in(&id, said));
            (id, pr.map(mark))
        }));
    }
    Ok(found)
}

pub async fn read(github: &GitHub, ids: &[PrId]) -> Result<Each<PrDetail>> {
    let (ids, mut found) = only_on_github(ids);
    for (at, some) in ids.chunks(READ_AT_ONCE).enumerate() {
        match read_some(github, some).await {
            Ok(some) => found.extend(some),
            Err(error) => {
                rest_failed(&mut found, &ids[at * READ_AT_ONCE..], error)?;
                break;
            }
        }
    }
    Ok(found)
}

const PEEKED: &str = "updatedAt title isDraft state headRefOid headRepository { nameWithOwner } mergeable mergeStateStatus
    isInMergeQueue mergeQueueEntry { position } autoMergeRequest { enabledAt }
    reviewDecision additions deletions
    comments { totalCount } reviews { totalCount } reviewThreads { totalCount }
    commits(last: 1) { nodes { commit { statusCheckRollup { state contexts { totalCount
        checkRunCountsByState { state count } statusContextCountsByState { state count } } } } } }";

const FIELDS: &str = "id url title isDraft state headRefName headRefOid mergeable mergeStateStatus
    headRepository { nameWithOwner }
    reviewDecision viewerDidAuthor additions deletions changedFiles
    baseRefName isMergeQueueEnabled viewerCanEnableAutoMerge
    autoMergeRequest { enabledBy { login } }
    mergeQueueEntry { position enqueuer { login } }
    timelineItems(last: 1, itemTypes: [
        ADDED_TO_MERGE_QUEUE_EVENT, REMOVED_FROM_MERGE_QUEUE_EVENT,
        PULL_REQUEST_COMMIT, HEAD_REF_FORCE_PUSHED_EVENT
    ]) { nodes { ... on RemovedFromMergeQueueEvent { reason } } }
    latestReviews(first: 30) { nodes { id state body author { login } } }
    reviewThreads(first: 60) { nodes { isResolved
        comments(first: 20) { nodes { id body path line author { login } } } } }
    comments(last: 30) { nodes { id body author { login } } }
    ";

const CHECKS: &str = "nodes {
        __typename
        ... on CheckRun { name status conclusion detailsUrl startedAt completedAt
            checkSuite { workflowRun { event workflow { name } } } }
        ... on StatusContext { context state targetUrl }
    } pageInfo { hasNextPage endCursor }";

fn checks(after: Option<&str>) -> String {
    let after = after.map_or_else(String::new, |after| format!(", after: {}", json!(after)));
    format!("statusCheckRollup {{ contexts(first: 100{after}) {{ {CHECKS} }} }}")
}

fn of_last_commit(fields: &str) -> String {
    format!("commits(last: 1) {{ nodes {{ commit {{ {fields} }} }} }}")
}

pub async fn built(
    github: &GitHub,
    all: impl Iterator<Item = &WatchTarget>,
) -> Each<BuildStatus, WatchTarget> {
    let (runs, commits): (Vec<_>, Vec<_>) =
        all.partition(|of| matches!(of, WatchTarget::Run { .. }));
    let mut found = Each::new();
    for of in runs {
        let run = how_a_run_is(github, of).await;
        let is_failed = run.is_err();
        found.insert(of.clone(), run);
        if is_failed {
            break;
        }
    }
    for some in commits.chunks(BUILT_AT_ONCE) {
        match checks_of_commits(github, some).await {
            Ok(built) => found.extend(built),
            Err(error) => {
                let failed = some.iter().map(|of| ((*of).clone(), Err(error.clone())));
                found.extend(failed);
                break;
            }
        }
    }
    found
}

fn asks_for_a_commit(of: &WatchTarget, after: Option<&str>) -> String {
    let its = format!("oid {}", checks(after));
    let commit = match of {
        WatchTarget::PullRequest { number, .. } => {
            format!(
                "pullRequest(number: {number}) {{ {} }}",
                of_last_commit(&its)
            )
        }
        WatchTarget::Commit { commit, .. } => {
            let commit = json!(commit);
            format!("object(oid: {commit}) {{ ... on Commit {{ {its} }} }}")
        }
        WatchTarget::Run { .. } => String::new(),
    };
    let (owner, name) = halves(of.repository());
    within(owner, name, &commit)
}

fn commit_in(of: &WatchTarget, Said { mut is, errors }: Said) -> Result<Page> {
    let mut commit = match of {
        WatchTarget::PullRequest { .. } => is["pullRequest"]["commits"]["nodes"]
            .get_mut(0)
            .map(|its| its["commit"].take()),
        WatchTarget::Commit { .. } | WatchTarget::Run { .. } => Some(is["object"].take()),
    }
    .unwrap_or_default();
    if commit["oid"].is_string() {
        let contexts = commit["statusCheckRollup"]["contexts"].take();
        return Ok(Page {
            is: commit,
            contexts,
        });
    }
    match errors.iter().all(cant_be_seen) {
        true => Ok(Page {
            is: Value::Null,
            contexts: Value::Null,
        }),
        false => Err(Error::Unreachable("GitHub")),
    }
}

fn nothing_of(of: &WatchTarget) -> BuildStatus {
    BuildStatus {
        of: of.clone(),
        name: String::new(),
        checks: vec![],
        ended: None,
        approval: None,
        attempt: 0,
    }
}

fn not_found(of: &WatchTarget) -> BuildStatus {
    BuildStatus {
        ended: Some(BuildOutcome::NotFound),
        ..nothing_of(of)
    }
}

async fn checks_of_commits(
    github: &GitHub,
    commits: &[&WatchTarget],
) -> Result<Each<BuildStatus, WatchTarget>> {
    let found = with_checks(github, 'c', commits, asks_for_a_commit, commit_in).await?;
    let built = found.into_iter().map(|(of, found)| {
        let built = found.map(|its| match its.is.is_null() {
            true => not_found(&of),
            false => checked(&of, &its.checks),
        });
        (of, built)
    });
    Ok(built.collect())
}

fn checked(of: &WatchTarget, contexts: &[Value]) -> BuildStatus {
    let newest = newest(contexts.iter()).into_iter();
    BuildStatus {
        checks: newest.filter_map(check).collect(),
        ..nothing_of(of)
    }
}

async fn how_a_run_is(github: &GitHub, of: &WatchTarget) -> Result<BuildStatus> {
    let WatchTarget::Run { repository, run } = of else {
        return Ok(not_found(of));
    };
    let path = format!("/repos/{repository}/actions/runs/{run}");
    let its = match read_json(github, &path).await {
        Err(Error::Refused(_) | Error::NotFound(_)) => return Ok(not_found(of)),
        its => its?,
    };
    let ended = match (its["status"].as_str(), its["conclusion"].as_str()) {
        (Some("completed"), Some("success" | "neutral" | "skipped")) => Some(BuildOutcome::Passed),
        (Some("completed"), Some("cancelled")) => Some(BuildOutcome::Cancelled),
        (Some("completed"), _) => Some(BuildOutcome::Failed),
        _ => None,
    };
    let approval = match (its["status"].as_str(), its["conclusion"].as_str()) {
        (Some("waiting"), _) => {
            match read_json(github, &format!("{path}/pending_deployments")).await {
                Err(Error::Refused(_) | Error::NotFound(_)) => Some(vec![]),
                waiting => Some(for_a_reviewer(&waiting?)).filter(|all| !all.is_empty()),
            }
        }
        (Some("completed"), Some("action_required")) => Some(vec![]),
        _ => None,
    };
    let checks = match ended {
        Some(BuildOutcome::Failed) if approval.is_none() => {
            let jobs = read_json(github, &format!("{path}/jobs?per_page=100")).await?;
            let jobs = jobs["jobs"].as_array().into_iter().flatten();
            let failed = jobs.filter(|job| job["conclusion"] == "failure");
            failed.map(failed_job).collect()
        }
        _ => vec![],
    };
    Ok(BuildStatus {
        name: name_of_a_run(&its),
        checks,
        ended,
        approval,
        attempt: its["run_attempt"].as_u64().unwrap_or_default(),
        ..nothing_of(of)
    })
}

fn name_of_a_run(run: &Value) -> String {
    let (workflow, title) = (text(&run["name"]), text(&run["display_title"]));
    if title.starts_with(&workflow) {
        title
    } else {
        workflow
    }
}

fn for_a_reviewer(waiting: &Value) -> Vec<String> {
    let has_reviewers =
        |one: &&Value| (one["reviewers"].as_array()).is_some_and(|all| !all.is_empty());
    let waiting = waiting.as_array().into_iter().flatten();
    let waiting = waiting.filter(has_reviewers);
    waiting
        .map(|one| text(&one["environment"]["name"]))
        .collect()
}

fn failed_job(job: &Value) -> Check {
    Check {
        name: text(&job["name"]),
        state: CheckState::Failed,
        url: job["html_url"].as_str().map(str::to_owned),
        took_ms: None,
        was_cancelled: false,
    }
}

async fn read_json(github: &GitHub, path: &str) -> Result<Value> {
    let reply = github.answered(github.rest(path)).await?;
    let bytes = reply.bytes().await;
    let bytes = bytes.map_err(|_| Error::Unreachable("GitHub"))?;
    serde_json::from_slice(&bytes).map_err(|_| Error::Unreachable("GitHub"))
}

fn contexts(pr: &Value) -> &Value {
    &pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]
}

fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn author(value: &Value) -> String {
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
        node: text(&pr["id"]),
        number: pr["number"].as_u64()?,
        url: text(&pr["url"]),
        title: text(&pr["title"]),
        branch: text(&pr["headRefName"]),
        head: text(&pr["headRefOid"]),
        from: text(&pr["headRepository"]["nameWithOwner"]),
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
        size: size(pr),
        yours: pr["viewerDidAuthor"] == true,
        merging: merging(pr),
        merges_by: match pr["merges"].as_str() {
            Some("SQUASH") => MergeMethod::Squash,
            Some("REBASE") => MergeMethod::Rebase,
            _ => MergeMethod::Merge,
        },
    })
}

fn merging(pr: &Value) -> Merging {
    let login = |who: &Value| who["login"].as_str().unwrap_or("ghost").to_owned();
    let set = &pr["autoMergeRequest"];
    let entry = &pr["mergeQueueEntry"];
    let last = nodes(&pr["timelineItems"]).last();
    let dropped = last.and_then(|last| match last["reason"].as_str()? {
        "manual" | "merged" => None,
        "failed_checks" => Some(Dropped::ChecksFailed),
        "checks_timed_out" => Some(Dropped::ChecksTookTooLong),
        "merge_conflict" => Some(Dropped::Conflicts),
        _ => Some(Dropped::Unknown),
    });
    Merging {
        into: text(&pr["baseRefName"]),
        is_behind: pr["mergeStateStatus"] == "BEHIND",
        needs_review: pr["reviewDecision"] == "REVIEW_REQUIRED",
        has_queue: pr["isMergeQueueEnabled"] == true,
        can_wait: pr["viewerCanEnableAutoMerge"] == true,
        set_by: set.is_object().then(|| login(&set["enabledBy"])),
        queued: entry.is_object().then(|| Queued {
            position: entry["position"].as_u64().unwrap_or_default(),
            by: login(&entry["enqueuer"]),
        }),
        dropped,
    }
}

fn size(pr: &Value) -> Option<Size> {
    Some(Size {
        files: pr["changedFiles"].as_u64()?,
        added: pr["additions"].as_u64()?,
        removed: pr["deletions"].as_u64()?,
    })
}

fn newest<'a>(checks: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let which = |check: &Value| {
        let run = &check["checkSuite"]["workflowRun"];
        let name = [&check["name"], &check["context"]].map(text);
        (name, text(&run["workflow"]["name"]), text(&run["event"]))
    };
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
            took_ms: None,
            was_cancelled: false,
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
        took_ms: took_ms(node),
        was_cancelled: node["conclusion"] == "CANCELLED",
    })
}

fn took_ms(check: &Value) -> Option<u64> {
    let at = |when: &str| check[when].as_str()?.parse::<jiff::Timestamp>().ok();
    let (began, ended) = (at("startedAt")?, at("completedAt")?);
    u64::try_from(ended.as_millisecond() - began.as_millisecond()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Checks;

    #[test]
    fn a_cancelled_check_isnt_one_that_failed() {
        for (conclusion, state, was_cancelled) in [
            ("CANCELLED", CheckState::Failed, true),
            ("FAILURE", CheckState::Failed, false),
            ("TIMED_OUT", CheckState::Failed, false),
            ("SKIPPED", CheckState::Skipped, false),
        ] {
            let node = json!({
                "__typename": "CheckRun", "name": "build", "status": "COMPLETED",
                "conclusion": conclusion,
            });
            let check = check(&node).unwrap();
            assert_eq!(
                (check.state, check.was_cancelled),
                (state, was_cancelled),
                "{conclusion}"
            );
        }
    }

    #[test]
    fn reads_what_github_says() {
        let pr = json!({
            "id": "PR_1", "merges": "SQUASH", "number": 482, "url": "https://github.com/acme/api/pull/482", "title": "Fix",
            "isDraft": false, "state": "OPEN", "headRefName": "meh/fix",
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
            "reviewDecision": "CHANGES_REQUESTED",
            "additions": 182, "deletions": 40, "changedFiles": 4,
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
                 "conclusion": "SUCCESS", "detailsUrl": "https://x",
                 "startedAt": "2026-12-15T10:00:00Z", "completedAt": "2026-12-15T10:04:12Z"},
                {"__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS",
                 "conclusion": null, "detailsUrl": null,
                 "startedAt": "2026-12-15T10:00:00Z", "completedAt": null},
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
        let took: Vec<_> = pr.checks.iter().map(|check| check.took_ms).collect();
        assert_eq!(took, [Some(252_000), None, None]);
        assert_eq!(pr.checks_state(), Checks::Failing);
        assert_eq!(pr.reviews.len(), 1, "a dismissed review no longer counts");
        assert_eq!(pr.comments[0].author, "ghost");
        assert_eq!(
            (pr.comments[0].line, pr.comments[1].path.as_deref()),
            (Some(52), None)
        );
        assert_eq!(pr.mergeable, Mergeable::Blocked);
        assert!(pr.short().changes_requested);
        let size = pr.size.unwrap();
        assert_eq!((size.files, size.added, size.removed), (4, 182, 40));
        assert_eq!((&*pr.node, pr.merges_by), ("PR_1", MergeMethod::Squash));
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
        for both in [[&failed, &passed], [&passed, &failed]] {
            let both = both.map(Clone::clone);
            assert_eq!(states(&both), title(CheckState::Passed));
        }
        let again = run("title", "Lint", None, None);
        assert_eq!(states(&[failed.clone(), again]), title(CheckState::Running));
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

    #[test]
    fn it_reads_how_a_pull_request_gets_in() {
        let read = |more: Value| {
            let mut pr = json!({
                "number": 1, "state": "OPEN", "mergeable": "MERGEABLE",
                "mergeStateStatus": "CLEAN", "baseRefName": "main",
            });
            pr.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            parse(&pr, &[]).unwrap()
        };
        let plain = Merging {
            into: "main".into(),
            ..Merging::default()
        };
        assert_eq!(read(json!({})).merging, plain);
        let who = json!({"login": "maria"});
        let its = read(json!({
            "isMergeQueueEnabled": true, "viewerCanEnableAutoMerge": true,
            "reviewDecision": "REVIEW_REQUIRED", "mergeStateStatus": "BEHIND",
            "autoMergeRequest": {"enabledBy": who},
            "mergeQueueEntry": {"position": 2, "enqueuer": who},
        }));
        let maria = || "maria".to_owned();
        let queued = Queued {
            position: 2,
            by: maria(),
        };
        let expected = Merging {
            into: "main".into(),
            is_behind: true,
            needs_review: true,
            has_queue: true,
            can_wait: true,
            set_by: Some(maria()),
            queued: Some(queued),
            dropped: None,
        };
        assert_eq!(its.merging, expected);
        let after = |last: Value| {
            let last = json!({"timelineItems": {"nodes": [last]}});
            read(last).merging.dropped
        };
        for (reason, dropped) in [
            ("failed_checks", Some(Dropped::ChecksFailed)),
            ("checks_timed_out", Some(Dropped::ChecksTookTooLong)),
            ("merge_conflict", Some(Dropped::Conflicts)),
            ("queue_cleared", Some(Dropped::Unknown)),
            ("manual", None),
            ("merged", None),
        ] {
            assert_eq!(after(json!({"reason": reason})), dropped, "{reason}");
        }
        assert_eq!(
            after(json!({})),
            None,
            "a commit or a second try came after"
        );
    }
}
