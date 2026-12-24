use meh_link::{
    release::Version,
    shared::{NewerCommand, is_newer_than},
};
use meh_proto::{
    extension::{Command, Download, Installed, Tag},
    words::read_time,
};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

const OLD_ENOUGH: Duration = Duration::from_secs(60 * 60);
const PACKED: &str = ".gz";

#[derive(Clone, Copy)]
pub struct Shipped<'a> {
    version: &'a str,
    get: &'a BTreeMap<String, Download>,
}

impl<'a> From<&'a Command> for Shipped<'a> {
    fn from(its: &'a Command) -> Self {
        Self {
            version: its.version(),
            get: its.downloads(),
        }
    }
}

impl<'a> From<&'a Installed> for Shipped<'a> {
    fn from(its: &'a Installed) -> Self {
        Self {
            version: &its.version,
            get: &its.get,
        }
    }
}

pub fn at_version(its: &Download, shipped: &str, version: &str) -> Download {
    let now = |text: &str| text.replace(shipped, version);
    Download {
        url: now(&its.url),
        sha256: String::new(),
        file: its.file.as_deref().map(now),
    }
}

#[derive(Clone, Copy)]
pub struct Rule {
    pub most: Option<Version>,
    pub known: Option<Version>,
    pub is_asked_for: bool,
    pub now_ms: u64,
}

impl Rule {
    pub fn takes(&self, version: &str, shipped: &str, published: Option<&str>) -> Option<Version> {
        let oldest_ms = self.now_ms.saturating_sub(OLD_ENOUGH.as_millis() as u64);
        let is_old_enough = read_time(published?)? <= oldest_ms;
        let its: Version = version.parse().ok()?;
        let is_held_back = self.most.is_some_and(|most| its > most);
        let is_taken = self.known == Some(its);
        let is_due = is_old_enough || is_taken || self.is_asked_for;
        (is_due && !is_held_back && is_newer_than(version, shipped)).then_some(its)
    }
}

fn sums(release: &Value) -> BTreeMap<&str, &str> {
    let assets = release["assets"].as_array().into_iter().flatten();
    let sums = assets.filter_map(|asset| {
        let sum = asset["digest"].as_str()?.strip_prefix("sha256:")?;
        Some((asset["browser_download_url"].as_str()?, sum))
    });
    sums.collect()
}

fn downloads(
    shipped: Shipped,
    version: &str,
    release: &Value,
) -> Option<BTreeMap<String, Download>> {
    let sums = sums(release);
    let all = shipped.get.iter().map(|(system, its)| {
        let whole = at_version(its, shipped.version, version);
        let packed = format!("{}{PACKED}", whole.url);
        let is_smaller = its.packed().is_none() && sums.contains_key(&*packed);
        let url = if is_smaller { packed } else { whole.url };
        let sha256 = (*sums.get(&*url)?).to_owned();
        let file = whole.file;
        Some((system.clone(), Download { url, sha256, file }))
    });
    all.collect()
}

pub fn newest<'a>(
    shipped: impl Into<Shipped<'a>>,
    tag: &Tag,
    releases: &[Value],
    rule: Rule,
) -> Result<Option<NewerCommand>, String> {
    let shipped = shipped.into();
    let its = releases.iter().filter_map(|release| {
        let first = release["assets"].as_array()?.first()?;
        let url = first["browser_download_url"].as_str()?;
        Some((tag.version_at(url)?, release))
    });
    let its: Vec<_> = its.collect();
    if its.is_empty() {
        return Err("none of its releases are where this meh looks for them".to_owned());
    }
    let newer = its.into_iter().filter_map(|(version, release)| {
        let is_finished = release["draft"] == false && release["prerelease"] == false;
        let published = release["published_at"].as_str().filter(|_| is_finished);
        let its = rule.takes(version, shipped.version, published)?;
        let get = downloads(shipped, version, release)?;
        let version = version.to_owned();
        Some((its, NewerCommand { version, get }))
    });
    let newest = newer.max_by_key(|(version, _)| *version);
    Ok(newest.map(|(_, newest)| newest))
}
