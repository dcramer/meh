use crate::gateway::shared::access::is_for;
use meh_link::shared::{State as Settings, plain_remote};
use meh_proto::{
    id::DeviceId,
    remote::{github_repository, web_address},
};

use std::net::IpAddr;

pub type NowCalled<'a> = &'a dyn Fn(&str) -> String;

pub(super) fn known_as(remote: &str, now_called: NowCalled) -> Vec<String> {
    let its = place_of(remote).unwrap_or_else(|| plain_remote(remote));
    let now = github_repository(&its).map(|name| now_called(&name));
    let now = now.map(|name| plain_remote(&format!("github.com/{name}")));
    [its].into_iter().chain(now).collect()
}

fn place_of(remote: &str) -> Option<String> {
    let Some(address) = web_address(remote) else {
        return github_repository(remote).map(|_| plain_remote(remote));
    };
    let (host, path) = address.split_once("://")?.1.split_once('/')?;
    let host = host.split(':').next()?.trim_end_matches('.');
    let is_its_own = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    let place = format!("{host}/{path}").to_ascii_lowercase();
    (!is_its_own).then(|| place.trim_end_matches(".git").to_owned())
}

pub(super) fn is_only_for_others(
    settings: &Settings,
    device: DeviceId,
    remote: &str,
    now_called: NowCalled,
) -> bool {
    if place_of(remote).is_none() {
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
