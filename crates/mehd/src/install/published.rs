use meh_link::{
    release::Version,
    shared::{NewerCommand, is_newer_than},
};
use meh_proto::{
    extension::{AtGitHub, Command, Download, version_of},
    words::read_time,
};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

const OLD_ENOUGH: Duration = Duration::from_secs(60 * 60);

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

fn downloads(
    github: &AtGitHub,
    version: &str,
    release: &Value,
) -> Option<BTreeMap<String, Download>> {
    let assets = release["assets"].as_array()?;
    let all = github.files(version).map(|(system, name)| {
        let its = assets.iter().find(|asset| asset["name"] == *name)?;
        let url = its["browser_download_url"].as_str()?;
        let sha256 = its["digest"].as_str()?.strip_prefix("sha256:")?;
        let download = Download {
            url: url.to_owned(),
            sha256: sha256.to_owned(),
            file: None,
        };
        github.has(url).then(|| (system.to_owned(), download))
    });
    all.collect()
}

pub fn newest(
    command: &Command,
    github: &AtGitHub,
    releases: &[Value],
    rule: Rule,
) -> Result<NewerCommand, String> {
    let shipped = command.version();
    let all = releases.iter().filter_map(|release| {
        let is_finished = release["draft"] == false && release["prerelease"] == false;
        let version = version_of(release["tag_name"].as_str().filter(|_| is_finished)?)?;
        let its = match version == shipped {
            true => version.parse().ok()?,
            false => rule.takes(version, shipped, release["published_at"].as_str())?,
        };
        let get = downloads(github, version, release)?;
        let version = version.to_owned();
        Some((its, NewerCommand { version, get }))
    });
    let newest = all.max_by_key(|(version, _)| *version);
    let newest = newest.map(|(_, newest)| newest);
    newest.ok_or_else(|| {
        let repository = github.repository();
        format!("no release of {repository} has all of its files since {shipped}")
    })
}
