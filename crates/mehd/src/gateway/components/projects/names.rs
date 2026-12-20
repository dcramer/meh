use crate::gateway::shared::access::is_for;
use meh_link::shared::{State as Settings, plain_remote};
use meh_proto::{id::DeviceId, pr::github_repository};

pub(super) type NowCalled<'a> = &'a dyn Fn(&str) -> String;

pub(super) fn known_as(remote: &str, now_called: NowCalled) -> Vec<String> {
    let now = github_repository(remote).map(|name| now_called(&name));
    let now = now.map(|name| plain_remote(&format!("github.com/{name}")));
    [plain_remote(remote)].into_iter().chain(now).collect()
}

pub(super) fn is_only_for_others(
    settings: &Settings,
    device: DeviceId,
    remote: &str,
    now_called: NowCalled,
) -> bool {
    if github_repository(remote).is_none() {
        return false;
    }
    let names = known_as(remote, now_called);
    let has_it = |its: &str| {
        let its = known_as(its, now_called);
        its.iter().any(|name| names.contains(name))
    };
    settings.projects.iter().any(|(id, project)| {
        let its = project.remote.as_deref();
        its.is_some_and(has_it) && !is_for(settings, device, *id)
    })
}
