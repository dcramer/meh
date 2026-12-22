use super::{NODE, Result, finish, hex};
use crate::{
    harness::{Source, on_device},
    search_path,
};
use meh_proto::profile::Harness;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::process::Command;

const PACKAGE: &str = include_str!("../../../../agents/package.json");
const LOCK: &str = include_str!("../../../../agents/package-lock.json");
const SIDECAR: &str = include_str!("../../../../agents/claude.mjs");
pub const PROGRAM: &str = "claude.mjs";

fn scopes_of_the_others() -> impl Iterator<Item = String> {
    let all = Harness::IN_MEH.into_iter().map(on_device);
    let others = all.filter(|its| !its.needs_sidecar());
    others.filter_map(|its| match its.source() {
        Source::Npm(package) => Some(format!("{}/", package.setup.scope)),
        Source::Google | Source::ItsExtension => None,
    })
}

fn packages() -> (String, String) {
    let others: Vec<_> = scopes_of_the_others().collect();
    let without_others = |list: &mut Value| {
        let is_others = |name: &str| others.iter().any(|scope| name.starts_with(scope));
        if let Some(list) = list.as_object_mut() {
            list.retain(|name, _| !is_others(name.trim_start_matches("node_modules/")));
        }
    };
    let read = |text| serde_json::from_str::<Value>(text).unwrap_or_default();
    let (mut package, mut lock) = (read(PACKAGE), read(LOCK));
    without_others(&mut package["dependencies"]);
    without_others(&mut lock["packages"][""]["dependencies"]);
    without_others(&mut lock["packages"]);
    (package.to_string(), lock.to_string())
}

pub fn name() -> String {
    let (package, lock) = packages();
    let mut hash = Sha256::new();
    for part in [NODE, &package, &lock, SIDECAR] {
        hash.update(part);
        hash.update([0]);
    }
    format!("claude-sdk-{}", &hex(&hash.finalize())[..12])
}

pub async fn install(folder: &Path, node: &Path) -> Result<()> {
    let (package, lock) = packages();
    for (name, text) in [
        ("package.json", &*package),
        ("package-lock.json", &*lock),
        (PROGRAM, SIDECAR),
    ] {
        tokio::fs::write(folder.join(name), text).await?;
    }
    let bin = node.parent().unwrap_or(node);
    let npm = bin.join("../lib/node_modules/npm/bin/npm-cli.js");
    let path = search_path::latest().map(|(_, path)| path);
    let path = path.or_else(|| std::env::var("PATH").ok());
    let path = path.unwrap_or_default();
    let mut command = Command::new(node);
    command
        .arg(npm)
        .args([
            "ci",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--omit=dev",
            "--omit=optional",
        ])
        .arg("--cache")
        .arg(folder.join("cache"))
        .current_dir(folder)
        .env("PATH", format!("{}:{path}", bin.display()));
    finish(command, "installing its packages").await?;
    Ok(tokio::fs::remove_dir_all(folder.join("cache")).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lockfile_checks_every_download() {
        let lock: Value = serde_json::from_str(LOCK).unwrap();
        for (path, package) in lock["packages"].as_object().unwrap() {
            assert!(
                path.is_empty() || package["integrity"].is_string(),
                "{path} has no checksum"
            );
        }
    }

    #[test]
    fn the_way_to_claude_comes_with_all_it_needs() {
        let (package, lock) = packages();
        let [package, lock] = [package, lock].map(|t| serde_json::from_str::<Value>(&t).unwrap());
        let packages = lock["packages"].as_object().unwrap();
        assert_eq!(package["dependencies"], packages[""]["dependencies"]);
        assert!(packages.keys().all(|path| !path.contains("@openai/")));
        for (path, about) in packages {
            let needs = about["dependencies"].as_object().into_iter().flatten();
            for (name, _) in needs {
                let mut under = path.as_str();
                let found = loop {
                    let slash = if under.is_empty() { "" } else { "/" };
                    if packages.contains_key(&format!("{under}{slash}node_modules/{name}")) {
                        break true;
                    }
                    match under.rfind("node_modules/") {
                        Some(at) => under = under[..at].trim_end_matches('/'),
                        None => break false,
                    }
                };
                assert!(found, "{path} needs {name}");
            }
        }
    }
}
