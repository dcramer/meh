use meh_daemon_common::agent_releases::release_policy::ReleasePolicy;
use meh_proto::extension::{AtGitHub, Download, version_of};
use serde_json::Value;
use std::collections::BTreeMap;

type GitHubRelease = (String, BTreeMap<String, Download>);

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
    github: &AtGitHub,
    shipped: &str,
    releases: &[Value],
    policy: ReleasePolicy,
) -> Result<GitHubRelease, String> {
    let all = releases.iter().filter_map(|release| {
        let is_finished = release["draft"] == false && release["prerelease"] == false;
        let version = version_of(release["tag_name"].as_str().filter(|_| is_finished)?)?;
        let its = match version == shipped {
            true => version.parse().ok()?,
            false => policy.accepts(version, shipped, release["published_at"].as_str())?,
        };
        let get = downloads(github, version, release)?;
        let version = version.to_owned();
        Some((its, (version, get)))
    });
    let newest = all.max_by_key(|(version, _)| *version);
    let newest = newest.map(|(_, newest)| newest);
    newest.ok_or_else(|| {
        let repository = github.repository();
        format!("no release of {repository} has all of its files since {shipped}")
    })
}
