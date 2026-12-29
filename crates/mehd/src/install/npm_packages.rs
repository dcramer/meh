use super::{InstallError, Result, finish};
use crate::search_path;
use meh_daemon_common::agent_releases::npm_registry::{NpmError, NpmRegistry};
use meh_link::release::Version;
use meh_proto::extension::NpmPackage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, os::unix::ffi::OsStrExt, path::Path, time::Duration};
use tokio::{process::Command, task::JoinSet};

const NODE: &str = "node";
const NODE_SOURCE: &str = "which-node";
const LAUNCHER: &str = "start";
const CACHE: &str = "cache";
const PUBLISH_DELAY: Duration = Duration::from_mins(10);
const CONCURRENT_CHECKS: usize = 16;
const SETTING_PREFIX: &str = "npm_config_";

#[derive(Deserialize)]
struct Lockfile {
    packages: BTreeMap<String, LockedPackage>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: Option<String>,
    #[serde(default)]
    version: String,
    #[serde(default)]
    resolved: String,
    #[serde(default)]
    integrity: String,
    #[serde(default, rename = "inBundle")]
    in_bundle: bool,
}

impl LockedPackage {
    fn is_bundled(&self) -> bool {
        self.in_bundle && self.resolved.is_empty() && self.integrity.is_empty()
    }

    fn name<'a>(&'a self, path: &'a str) -> &'a str {
        let last = path.rsplit("node_modules/").next();
        self.name.as_deref().or(last).unwrap_or(path)
    }
}

pub struct NpmInstaller<'a> {
    pub node: &'a Path,
    pub folder: &'a Path,
    pub registry: &'a NpmRegistry,
}

impl NpmInstaller<'_> {
    pub async fn run(&self, what: &[&str], doing: &str) -> Result<()> {
        let bin = self.node.parent().unwrap_or(self.node);
        let path = search_path::latest().map(|(_, path)| path);
        let path = path.or_else(|| std::env::var("PATH").ok());
        let path = path.unwrap_or_default();
        let mut command = Command::new(self.node);
        for (name, _) in std::env::vars_os() {
            let is_a_setting = |name: &str| name.to_ascii_lowercase().starts_with(SETTING_PREFIX);
            if name.to_str().is_some_and(is_a_setting) {
                command.env_remove(name);
            }
        }
        command
            .arg(bin.join("../lib/node_modules/npm/bin/npm-cli.js"))
            .args(what)
            .args(["--ignore-scripts", "--no-audit", "--no-fund", "--omit=dev"])
            .args(["--no-update-notifier", "--registry", &self.registry.url])
            .arg("--cache")
            .arg(self.folder.join(CACHE))
            .arg("--userconfig")
            .arg(self.folder.join("no-settings-of-theirs"))
            .arg("--globalconfig")
            .arg(self.folder.join("no-settings-of-the-device"))
            .current_dir(self.folder)
            .env("PATH", format!("{}:{path}", bin.display()));
        finish(command, doing, npm_error_reason).await
    }

    pub async fn clear_cache(&self) -> Result<()> {
        Ok(tokio::fs::remove_dir_all(self.folder.join(CACHE)).await?)
    }

    pub async fn install(
        &self,
        package: &NpmPackage,
        version: Version,
        sum: &str,
    ) -> Result<String> {
        let its = package.at(&version.to_string());
        let (name, folder) = (&*package.name, self.folder);
        let unreadable = || NpmError::Unreadable(name.to_owned());
        let cutoff = dependency_cutoff(self.registry, name, &its).await?;
        tokio::fs::write(
            folder.join("package.json"),
            json!({"private": true}).to_string(),
        )
        .await?;
        let wanted = format!("{name}@{its}");
        let settles = [
            "install",
            "--package-lock-only",
            "--before",
            &cutoff,
            &wanted,
        ];
        self.run(&settles, "finding what it needs").await?;
        let lockfile = tokio::fs::read(folder.join("package-lock.json")).await?;
        let lockfile: Lockfile = serde_json::from_slice(&lockfile).map_err(|_| unreadable())?;
        let there = format!("node_modules/{name}");
        let whole = lockfile.packages.get(&there);
        let is_the_one = whole.is_some_and(|whole| whole.version == its && whole.integrity == sum);
        is_the_one.then_some(()).ok_or(InstallError::AnotherOne)?;
        verify_lockfile(self.registry, lockfile).await?;
        self.run(&["ci"], "installing its packages").await?;
        self.clear_cache().await?;
        let about = tokio::fs::read(folder.join(&there).join("package.json")).await?;
        let about: Value = serde_json::from_slice(&about).map_err(|_| unreadable())?;
        let program = bin_entry(name, &about["bin"]).ok_or_else(unreadable)?;
        self.write_launcher(&format!("{there}/{program}")).await
    }

    async fn write_launcher(&self, program: &str) -> Result<String> {
        let text = tokio::fs::read(self.folder.join(program)).await?;
        let first = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
        let first = String::from_utf8_lossy(first);
        if !(first.starts_with("#!") && first.contains("node")) {
            return Ok(program.to_owned());
        }
        link_node(self.folder, self.node).await?;
        let starts = self.folder.join(LAUNCHER);
        let script = format!(
            "#!/bin/sh\nhere=${{0%/*}}\nexec \"$here/{NODE}\" \"$here/{program}\" \"$@\"\n"
        );
        tokio::fs::write(&starts, script).await?;
        let may_start = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        tokio::fs::set_permissions(&starts, may_start).await?;
        Ok(LAUNCHER.to_owned())
    }
}

fn npm_error_reason(said: &str) -> Option<&str> {
    let mut all = said
        .lines()
        .filter_map(|line| line.strip_prefix("npm error "));
    all.find(|line| {
        let first = line.split(' ').next().unwrap_or_default();
        !matches!(first, "code" | "errno" | "syscall" | "path")
    })
}

pub fn lacks_node(folder: &Path) -> bool {
    folder.join(NODE_SOURCE).exists() && !folder.join(NODE).is_file()
}

pub async fn has_current_node(folder: &Path, node: &Path) -> bool {
    let Ok(has) = tokio::fs::read(folder.join(NODE_SOURCE)).await else {
        return true;
    };
    has == node.as_os_str().as_bytes() && folder.join(NODE).is_file()
}

pub async fn update_node(folder: &Path, node: &Path) -> Result<()> {
    match has_current_node(folder, node).await {
        true => Ok(()),
        false => link_node(folder, node).await,
    }
}

async fn link_node(folder: &Path, node: &Path) -> Result<()> {
    let coming = folder.join("node.coming");
    let _ = tokio::fs::remove_file(&coming).await;
    if tokio::fs::hard_link(node, &coming).await.is_err() {
        tokio::fs::copy(node, &coming).await?;
    }
    tokio::fs::rename(coming, folder.join(NODE)).await?;
    let which = node.as_os_str().as_bytes();
    Ok(tokio::fs::write(folder.join(NODE_SOURCE), which).await?)
}

fn bin_entry<'a>(name: &str, bin: &'a Value) -> Option<&'a str> {
    let named = name.rsplit('/').next()?;
    let its = match bin {
        Value::Object(all) if all.len() == 1 => all.values().next()?,
        Value::Object(all) => all.get(named)?,
        its => its,
    };
    let its = its.as_str()?;
    let its = its.strip_prefix("./").unwrap_or(its);
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    let is_a_part =
        |part: &str| !part.is_empty() && part.bytes().all(is_fine) && !matches!(part, "." | "..");
    its.split('/').all(is_a_part).then_some(its)
}

async fn dependency_cutoff(registry: &NpmRegistry, name: &str, version: &str) -> Result<String> {
    let published = registry.published_ms(name, version).await?;
    let cutoff = published + PUBLISH_DELAY.as_millis() as u64;
    let cutoff = i64::try_from(cutoff).ok();
    let cutoff = cutoff.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok());
    let unreadable = || NpmError::Unreadable(name.to_owned());
    Ok(cutoff.ok_or_else(unreadable)?.to_string())
}

async fn verify_lockfile(registry: &NpmRegistry, lockfile: Lockfile) -> Result<()> {
    let packages = lockfile.packages.into_iter();
    let mut packages = packages
        .filter(|(path, package)| !path.is_empty() && !package.is_bundled())
        .peekable();
    while packages.peek().is_some() {
        let mut checks = JoinSet::new();
        for (path, package) in packages.by_ref().take(CONCURRENT_CHECKS) {
            let registry = registry.clone();
            checks.spawn(async move {
                let name = package.name(&path);
                let (version, integrity) = (&package.version, &package.integrity);
                registry
                    .verify_dependency(name, version, &package.resolved, integrity)
                    .await
            });
        }
        for checked in checks.join_all().await {
            checked?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_npm_failed_is_what_it_says_first() {
        let said = "npm warn deprecated a@1.0.0: it's old\nnpm error code E404\n\
                    npm error 404 Not Found - GET https://registry.npmjs.org/a\n\
                    npm error A complete log of this run can be found in: /tmp/a.log\n";
        let why = npm_error_reason(said);
        assert_eq!(
            why,
            Some("404 Not Found - GET https://registry.npmjs.org/a")
        );
        assert_eq!(npm_error_reason("sh: node: not found\n"), None);
    }

    #[test]
    fn its_program_is_the_one_that_npx_would_start() {
        let one = json!({"other": "./dist/cli.js"});
        let two = json!({"agent": "bin/agent.js", "helper": "bin/helper.js"});
        for (bin, program) in [
            (json!("cli.js"), Some("cli.js")),
            (one, Some("dist/cli.js")),
            (two, Some("bin/agent.js")),
            (json!({"a": "a.js", "b": "b.js"}), None),
            (json!(null), None),
            (json!("../../evil.js"), None),
            (json!("/bin/sh"), None),
            (json!("a\"; rm -rf ~; \".js"), None),
        ] {
            assert_eq!(bin_entry("@acme/agent", &bin), program, "{bin}");
        }
    }
}
