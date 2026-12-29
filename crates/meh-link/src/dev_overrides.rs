use crate::{release::Version, shared::is_this_device, system_load::SystemLoad};
use std::{net::SocketAddr, time::Duration};
use url::Url;

pub fn load() -> Option<SystemLoad> {
    let load = std::env::var("MEH_PRETEND_LOAD").ok()?;
    let load = cfg!(debug_assertions).then(|| serde_json::from_str(&load))?;
    Some(load.expect("MEH_PRETEND_LOAD is a load"))
}

pub fn name() -> Option<String> {
    let name = std::env::var("MEH_PRETEND").ok()?;
    (cfg!(debug_assertions) && !name.is_empty()).then_some(name)
}

pub fn system() -> String {
    let system = std::env::var("MEH_PRETEND_SYSTEM").ok();
    let system = system.filter(|_| cfg!(debug_assertions));
    system.unwrap_or_else(|| std::env::consts::OS.to_owned())
}

pub fn crowd() -> Option<usize> {
    let size = std::env::var("MEH_PRETEND_MANY").ok()?;
    let size = cfg!(debug_assertions).then(|| size.parse())?;
    Some(size.expect("MEH_PRETEND_MANY is a number"))
}

pub fn reach() -> Option<String> {
    let reach = std::env::var("MEH_PRETEND_REACH").ok()?;
    cfg!(debug_assertions).then_some(reach)
}

pub fn wait_for_start() -> Option<Duration> {
    let seconds = std::env::var("MEH_PRETEND_WAIT_FOR_START").ok()?;
    let seconds = cfg!(debug_assertions).then(|| seconds.parse())?;
    let seconds = seconds.expect("MEH_PRETEND_WAIT_FOR_START is a number of seconds");
    Some(Duration::from_secs(seconds))
}

pub fn newest_agent() -> Option<Version> {
    let version = std::env::var("MEH_PRETEND_NEWEST_AGENT").ok()?;
    let version = cfg!(debug_assertions).then(|| version.parse())?;
    Some(version.expect("MEH_PRETEND_NEWEST_AGENT is a version"))
}

pub fn internet() -> Option<SocketAddr> {
    let at = std::env::var("MEH_PRETEND_INTERNET").ok()?;
    let at = cfg!(debug_assertions).then(|| at.parse())?;
    Some(at.expect("MEH_PRETEND_INTERNET is an address"))
}

pub fn is_here(url: &str) -> bool {
    let url = Url::parse(url).ok();
    let is_local = url.is_some_and(|url| url.scheme() == "http" && is_this_device(&url));
    cfg!(debug_assertions) && is_local
}

pub fn nearby() -> Option<Vec<String>> {
    let addresses = std::env::var("MEH_PRETEND_NEARBY").ok();
    let addresses = addresses.unwrap_or_default();
    let all = addresses.split(',').filter(|address| !address.is_empty());
    name().map(|_| all.map(str::to_owned).collect())
}

pub fn mehd_always_says_go_on() -> bool {
    cfg!(debug_assertions) && std::env::var_os("MEH_PRETEND_ALWAYS_SAYS_GO_ON").is_some()
}
