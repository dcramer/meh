#[cfg(test)]
mod tests;

use crate::gateway::shared::access::is_for;
use meh_link::{api::Index, place, shared::State};
use meh_proto::{
    id::{DeviceId, ProjectId},
    pr::{PrDetail, PrId, github_repository},
};
use std::collections::BTreeSet;

const MADE_BY_MEH: &str = "meh/";

fn repositories_of(settings: &State, is_one: impl Fn(ProjectId) -> bool) -> Vec<String> {
    let some = settings.projects.iter().filter(|(id, _)| is_one(**id));
    some.filter_map(|(_, project)| github_repository(project.remote.as_deref()?))
        .collect()
}

pub(super) fn repositories_for(settings: &State, worker: DeviceId) -> Vec<String> {
    repositories_of(settings, |id| is_for(settings, worker, id))
}

pub(super) fn is_among(
    its: &[String],
    names: &[&str],
    now_called: impl Fn(&str) -> String,
) -> bool {
    its.iter().any(|its| {
        let now = now_called(its);
        let is_it = |name: &&str| name.eq_ignore_ascii_case(its) || name.eq_ignore_ascii_case(&now);
        names.iter().any(is_it)
    })
}

pub fn is_only_for_others(
    settings: &State,
    worker: DeviceId,
    remote: &str,
    now_called: impl Fn(&str) -> String,
) -> bool {
    let others = repositories_of(settings, |id| !is_for(settings, worker, id));
    github_repository(remote).is_some_and(|name| is_among(&others, &[&name], now_called))
}

pub(super) fn repository_of(id: &PrId) -> String {
    format!("{}/{}", id.owner(), id.repository())
}

pub(super) fn knows_its_pr(
    settings: &State,
    worker: DeviceId,
    id: &PrId,
    pr: &PrDetail,
    now_called: impl Fn(&str) -> String,
) -> bool {
    let its = repositories_for(settings, worker);
    is_among(&its, &[&repository_of(id), &pr.from], now_called)
}

pub(super) fn works_on(index: &Index, worker: DeviceId, repository: &str) -> bool {
    index.state.projects.iter().any(|(id, project)| {
        let its = project.remote.as_deref().and_then(github_repository);
        its.is_some_and(|its| its.eq_ignore_ascii_case(repository))
            && place::runs(index, worker, *id).is_ok()
    })
}

pub(super) fn may_push(index: &Index, worker: DeviceId, names: &[String]) -> bool {
    let its = index.workers.get(&worker).into_iter();
    let its = its.flat_map(|info| info.threads.branches.values());
    let its: BTreeSet<_> = its.map(String::as_str).collect();
    names.iter().all(|name| {
        let branch = name.strip_prefix("refs/heads/");
        branch.is_some_and(|name| name.starts_with(MADE_BY_MEH) && its.contains(name))
    })
}
