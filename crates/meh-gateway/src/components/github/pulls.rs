mod broadcast;
mod cache;
mod discovery;
mod polling;
#[cfg(test)]
mod tests;

use super::{
    Found, State, Wanted, asks, builds, follow, found, graphql, may_act, note,
    pending_actions::Click,
    rules::{is_among, repository_of},
};
use crate::{
    Gateway, GatewayError, Result, View,
    base::{
        Tx,
        stored_values::{self, ValueKind},
    },
    now_ms,
};
use meh_link::api::background_jobs::{JobKey, JobKind};
use meh_proto::{
    cached::Cached,
    event::PullRequest,
    id::{DeviceId, WaitId},
    pr::{NewPr, PrChange, PrDetail, PrId},
    thread::Summary,
};
use meh_thread::{has_to_be_looked_at_soon, waits_for_its_pull_request};
use std::{collections::BTreeSet, time::Duration};

pub use broadcast::catch_up;
pub(super) use cache::Pulls;
pub use discovery::note_panel;
pub use polling::{between, once_allowed};

const NOBODY_CLICKED: &str = "only you can change a pull request, in the app";
const HAS_NEW_COMMITS: &str = "its commits have changed. Review them and try again";
const BEFORE_A_CHANGE: Duration = Duration::from_secs(60);

pub fn plan(view: &mut View) {
    polling::plan(view);
    discovery::plan(view);
    builds::plan(view);
}

pub(super) fn load(tx: &Tx) -> Result<Pulls> {
    Ok(Pulls::of(stored_values::load_all(
        tx,
        ValueKind::PullRequest,
    )?))
}

pub(super) fn show(view: &mut View) {
    let held = view.mine::<State>().pulls.all();
    for (id, held) in held {
        broadcast::shows(view, id, Some(&held));
    }
}

pub(super) fn prs_of(summary: &Summary) -> impl Iterator<Item = (PrId, &PullRequest)> {
    let all = summary.pull_requests();
    all.filter_map(|pr| Some((pr.id()?, pr)))
}

fn followed(summary: &Summary) -> impl Iterator<Item = (PrId, &PullRequest)> {
    prs_of(summary).filter(|(_, pr)| pr.is_open() || is_waited_for(summary, pr))
}

fn is_waited_for(summary: &Summary, pr: &PullRequest) -> bool {
    !waits_for_its_pull_request(summary, pr).is_empty()
}

fn begins_to_wait(
    before: Option<&Summary>,
    now: &Summary,
    (id, pr): (&PrId, &PullRequest),
) -> bool {
    let Some(waits) = has_to_be_looked_at_soon(now, pr) else {
        return false;
    };
    let its = |before: &'_ Summary| {
        let (_, pr) = prs_of(before).find(|(its, _)| its == id)?;
        has_to_be_looked_at_soon(before, pr)
    };
    let is_new = |before: Vec<WaitId>| {
        let gives_up = waits.is_empty() && !before.is_empty();
        gives_up || waits.iter().any(|wait| !before.contains(wait))
    };
    before.and_then(its).is_none_or(is_new)
}

pub fn threads_changed<'a>(
    view: &mut View,
    all: impl IntoIterator<Item = (Option<&'a Summary>, Option<&'a Summary>)>,
) {
    let soon = &mut view.mine_mut::<State>().pulls.soon;
    let has_to_plan = all.into_iter().fold(false, |has_to_plan, (before, now)| {
        has_to_plan | has_to_plan_for(soon, before, now)
    });
    if has_to_plan {
        plan(view);
    }
}

fn has_to_plan_for(
    soon: &mut BTreeSet<PrId>,
    before: Option<&Summary>,
    now: Option<&Summary>,
) -> bool {
    let matters = |summary: &Summary| {
        let is_archived = summary.archived.is_some();
        let its = prs_of(summary);
        let its = its.map(|(id, pr)| (id, pr.is_open(), is_archived, is_waited_for(summary, pr)));
        its.collect::<Vec<_>>()
    };
    let begins = now
        .into_iter()
        .flat_map(|now| prs_of(now).filter(|(id, pr)| begins_to_wait(before, now, (id, pr))));
    let looks_soon: Vec<_> = begins.map(|(id, _)| id).collect();
    let active_ms = |summary: Option<&Summary>| summary.map_or(0, |its| its.last_active_ms);
    let was_quiet = polling::was_quiet(active_ms(before), active_ms(now));
    let has_to_look = !looks_soon.is_empty();
    soon.extend(looks_soon);
    has_to_look
        || was_quiet
        || before.map(matters).unwrap_or_default() != now.map(matters).unwrap_or_default()
        || builds::has_changed(before, now)
}

pub async fn get(gateway: &Gateway, id: &PrId, at_most: Duration) -> Result<Cached<PrDetail>> {
    graphql::is_on_github(id)?;
    let wanted = gateway.with(|core| Wanted::since(&core.view(), at_most, now_ms()));
    let find = |view: &mut View| {
        let pulls = &view.mine::<State>().pulls;
        if let Some(known) = pulls.that_meets(id, wanted, now_ms()) {
            return Ok(Found::There(known));
        }
        let is_looked_at = pulls.looks_at.contains(id);
        let under_way = view.work(|work| work.joins(&polling::key()));
        if let Some(asking) = under_way.filter(|_| is_looked_at) {
            return Ok(Found::Comes(asking));
        }
        let key = JobKey::new(JobKind::PullRequests, id.to_string());
        let looks = polling::looks_at_one(gateway.clone(), id.clone());
        asks(view, key, looks)
    };
    found(gateway, find).await
}

pub async fn that_a_device_asks_for(
    gateway: &Gateway,
    worker: DeviceId,
    id: &PrId,
    at_most: Duration,
) -> Result<Cached<PrDetail>> {
    let pace = gateway.with(|core| core.view().github().pace());
    for_device(gateway, worker, id, at_most.max(polling::between(pace))).await
}

async fn for_device(
    gateway: &Gateway,
    worker: DeviceId,
    id: &PrId,
    at_most: Duration,
) -> Result<Cached<PrDetail>> {
    let known = get(gateway, id, at_most).await?;
    let into = repository_of(id);
    reaches(gateway, worker, &[&into, &known.is.from], &into).await?;
    Ok(known)
}

async fn reaches(gateway: &Gateway, worker: DeviceId, names: &[&str], named: &str) -> Result<()> {
    let github = gateway.with(|core| core.view().github().clone());
    let its = || gateway.with(|core| core.view().index().state.repositories_for(worker));
    let is_its_own = || is_among(&its(), names, |name| github.now_called(name));
    if !is_its_own() {
        let learned = github.learn_names(&its()).await;
        learned.inspect_err(|_| gateway.with(|core| follow(&mut core.view())))?;
    }
    match is_its_own() {
        true => Ok(()),
        false => Err(GatewayError::Worker(not_a_project(named).into())),
    }
}

fn not_a_project(repository: &str) -> String {
    format!("{repository} isn't one of this device's projects in meh. Add it as a project first")
}

async fn after_a_change(gateway: &Gateway, id: &PrId) -> Result<Cached<PrDetail>> {
    match get(gateway, id, Duration::ZERO).await {
        Err(_) => polling::only_reads(gateway, id).await,
        known => known,
    }
}

pub async fn open(gateway: &Gateway, worker: DeviceId, new: NewPr) -> Result<Cached<PrDetail>> {
    may_act(gateway, worker)?;
    let github = gateway.with(|core| core.view().github().clone());
    github.token()?;
    graphql::are_on_github(&new)?;
    reaches(gateway, worker, &[&new.from], &new.from).await?;
    let opened = graphql::open(&github, &new).await;
    let opened = opened.inspect_err(|_| gateway.with(|core| follow(&mut core.view())))?;
    if opened.is_new {
        let number = opened.id.number();
        let what = format!("opened pull request {}#{number}", new.repository);
        note(gateway, worker, &[what]);
    }
    after_a_change(gateway, &opened.id).await
}

pub async fn change(
    gateway: &Gateway,
    worker: DeviceId,
    id: &PrId,
    change: PrChange,
) -> Result<Cached<PrDetail>> {
    may_act(gateway, worker)?;
    let click = Click {
        worker,
        pr: id.clone(),
        change: change.clone(),
    };
    let was_clicked = gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().clicks.take(&click, now_ms())
    });
    if !was_clicked {
        return Err(GatewayError::Worker(NOBODY_CLICKED.into()));
    }
    let at_most = match change.seen() {
        Some(_) => Duration::ZERO,
        None => BEFORE_A_CHANGE,
    };
    let before = for_device(gateway, worker, id, at_most).await?.is;
    if change.seen().is_some_and(|seen| seen != before.head) {
        return Err(GatewayError::Worker(HAS_NEW_COMMITS.into()));
    }
    let github = gateway.with(|core| core.view().github().clone());
    let changed = graphql::change(&github, &before, &change).await;
    changed.inspect_err(|_| gateway.with(|core| follow(&mut core.view())))?;
    let did = match change {
        PrChange::Ready => "marked ready",
        PrChange::Approve { .. } => "approved",
        PrChange::Comment { .. } => "commented on",
        PrChange::Merge { .. } if before.merging.has_queue => "queued",
        PrChange::Merge { .. } => "merged",
        PrChange::MergeWhenReady { .. } => "turned on auto-merge for",
        PrChange::DontMerge if before.merging.queued.is_some() => "took out of the merge queue",
        PrChange::DontMerge => "turned off auto-merge for",
        PrChange::UpdateBranch => "updated the branch of",
    };
    note(gateway, worker, &[format!("{did} pull request {id}")]);
    after_a_change(gateway, id).await
}
