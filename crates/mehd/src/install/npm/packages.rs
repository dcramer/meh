use super::{NpmError, Registry};
use crate::{
    install::{InstallError, Result, finish},
    search_path,
};
use meh_link::release::Version;
use meh_proto::{extension::NpmPackage, words::read_time};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, os::unix::ffi::OsStrExt, path::Path, time::Duration};
use tokio::{process::Command, task::JoinSet};

const NODE: &str = "node";
const WHICH_NODE: &str = "which-node";
const STARTS: &str = "start";
const CACHE: &str = "cache";
const APPEARS_WITHIN: Duration = Duration::from_mins(10);
const ASKED_AT_ONCE: usize = 16;
const SETTINGS: &str = "npm_config_";

#[derive(Deserialize)]
struct Lock {
    packages: BTreeMap<String, Settled>,
}

#[derive(Deserialize)]
struct Settled {
    name: Option<String>,
    #[serde(default)]
    version: String,
    #[serde(default)]
    resolved: String,
    #[serde(default)]
    integrity: String,
    #[serde(default, rename = "inBundle")]
    is_in_another: bool,
}

impl Settled {
    fn comes_inside_another(&self) -> bool {
        self.is_in_another && self.resolved.is_empty() && self.integrity.is_empty()
    }

    fn name<'a>(&'a self, path: &'a str) -> &'a str {
        let last = path.rsplit("node_modules/").next();
        self.name.as_deref().or(last).unwrap_or(path)
    }
}

pub struct Npm<'a> {
    pub node: &'a Path,
    pub folder: &'a Path,
    pub registry: &'a Registry,
}

impl Npm<'_> {
    pub async fn runs(&self, what: &[&str], doing: &str) -> Result<()> {
        let bin = self.node.parent().unwrap_or(self.node);
        let path = search_path::latest().map(|(_, path)| path);
        let path = path.or_else(|| std::env::var("PATH").ok());
        let path = path.unwrap_or_default();
        let mut command = Command::new(self.node);
        for (name, _) in std::env::vars_os() {
            let is_a_setting = |name: &str| name.to_ascii_lowercase().starts_with(SETTINGS);
            if name.to_str().is_some_and(is_a_setting) {
                command.env_remove(name);
            }
        }
        command
            .arg(bin.join("../lib/node_modules/npm/bin/npm-cli.js"))
            .args(what)
            .args(["--ignore-scripts", "--no-audit", "--no-fund", "--omit=dev"])
            .args(["--no-update-notifier", "--registry", &self.registry.at])
            .arg("--cache")
            .arg(self.folder.join(CACHE))
            .arg("--userconfig")
            .arg(self.folder.join("no-settings-of-theirs"))
            .arg("--globalconfig")
            .arg(self.folder.join("no-settings-of-the-device"))
            .current_dir(self.folder)
            .env("PATH", format!("{}:{path}", bin.display()));
        finish(command, doing, npms_reason).await
    }

    pub async fn forgets_what_it_fetched(&self) -> Result<()> {
        Ok(tokio::fs::remove_dir_all(self.folder.join(CACHE)).await?)
    }

    pub async fn installs(
        &self,
        package: &NpmPackage,
        version: Version,
        sum: &str,
    ) -> Result<String> {
        let its = package.at(&version.to_string());
        let (name, folder) = (&*package.name, self.folder);
        let unreadable = || NpmError::Unreadable(name.to_owned());
        let settled_by = self.registry.settled_by(name, &its).await?;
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
            &settled_by,
            &wanted,
        ];
        self.runs(&settles, "finding what it needs").await?;
        let lock = tokio::fs::read(folder.join("package-lock.json")).await?;
        let lock: Lock = serde_json::from_slice(&lock).map_err(|_| unreadable())?;
        let there = format!("node_modules/{name}");
        let whole = lock.packages.get(&there);
        let is_the_one = whole.is_some_and(|whole| whole.version == its && whole.integrity == sum);
        is_the_one.then_some(()).ok_or(InstallError::AnotherOne)?;
        self.registry.made_all(lock).await?;
        self.runs(&["ci"], "installing its packages").await?;
        self.forgets_what_it_fetched().await?;
        let about = tokio::fs::read(folder.join(&there).join("package.json")).await?;
        let about: Value = serde_json::from_slice(&about).map_err(|_| unreadable())?;
        let program = started_by(name, &about["bin"]).ok_or_else(unreadable)?;
        self.starts(&format!("{there}/{program}")).await
    }

    async fn starts(&self, program: &str) -> Result<String> {
        let text = tokio::fs::read(self.folder.join(program)).await?;
        let first = text.split(|byte| *byte == b'\n').next().unwrap_or_default();
        let first = String::from_utf8_lossy(first);
        if !(first.starts_with("#!") && first.contains("node")) {
            return Ok(program.to_owned());
        }
        puts_node_in(self.folder, self.node).await?;
        let starts = self.folder.join(STARTS);
        let script = format!(
            "#!/bin/sh\nhere=${{0%/*}}\nexec \"$here/{NODE}\" \"$here/{program}\" \"$@\"\n"
        );
        tokio::fs::write(&starts, script).await?;
        let may_start = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        tokio::fs::set_permissions(&starts, may_start).await?;
        Ok(STARTS.to_owned())
    }
}

fn npms_reason(said: &str) -> Option<&str> {
    let mut all = said
        .lines()
        .filter_map(|line| line.strip_prefix("npm error "));
    all.find(|line| {
        let first = line.split(' ').next().unwrap_or_default();
        !matches!(first, "code" | "errno" | "syscall" | "path")
    })
}

pub fn lacks_its_node(folder: &Path) -> bool {
    folder.join(WHICH_NODE).exists() && !folder.join(NODE).is_file()
}

pub async fn has_node_in(folder: &Path, node: &Path) -> bool {
    let Ok(has) = tokio::fs::read(folder.join(WHICH_NODE)).await else {
        return true;
    };
    has == node.as_os_str().as_bytes() && folder.join(NODE).is_file()
}

pub async fn renews_node_in(folder: &Path, node: &Path) -> Result<()> {
    match has_node_in(folder, node).await {
        true => Ok(()),
        false => puts_node_in(folder, node).await,
    }
}

async fn puts_node_in(folder: &Path, node: &Path) -> Result<()> {
    let coming = folder.join("node.coming");
    let _ = tokio::fs::remove_file(&coming).await;
    if tokio::fs::hard_link(node, &coming).await.is_err() {
        tokio::fs::copy(node, &coming).await?;
    }
    tokio::fs::rename(coming, folder.join(NODE)).await?;
    let which = node.as_os_str().as_bytes();
    Ok(tokio::fs::write(folder.join(WHICH_NODE), which).await?)
}

fn started_by<'a>(name: &str, bin: &'a Value) -> Option<&'a str> {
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

impl Registry {
    async fn settled_by(&self, name: &str, version: &str) -> Result<String> {
        let whole = self.whole(name).await?;
        let published = whole.time.get(version).and_then(Value::as_str);
        let published = published.and_then(read_time);
        let by = published.map(|ms| ms + APPEARS_WITHIN.as_millis() as u64);
        let by = by.and_then(|ms| jiff::Timestamp::from_millisecond(i64::try_from(ms).ok()?).ok());
        let unreadable = || NpmError::Unreadable(name.to_owned());
        Ok(by.map(|by| by.to_string()).ok_or_else(unreadable)?)
    }

    async fn made_all(&self, lock: Lock) -> Result<()> {
        let all = lock.packages.into_iter();
        let all = all.filter(|(path, its)| !path.is_empty() && !its.comes_inside_another());
        let mut all = all.peekable();
        while all.peek().is_some() {
            let mut checks = JoinSet::new();
            for (path, its) in all.by_ref().take(ASKED_AT_ONCE) {
                let registry = self.clone();
                checks.spawn(async move { registry.made_this(&path, &its).await });
            }
            for made in checks.join_all().await {
                made?;
            }
        }
        Ok(())
    }

    async fn made_this(&self, path: &str, its: &Settled) -> std::result::Result<(), NpmError> {
        let name = its.name(path);
        let listing = self.listing_of_any_age(name, &its.version).await?;
        let says = (&its.resolved, &its.integrity);
        let is_there = its.resolved.starts_with(&format!("{}/", self.at));
        let is_the_one = is_there && says == (&listing.dist.tarball, &listing.dist.integrity);
        let another = || NpmError::Signature(name.to_owned());
        is_the_one.then_some(()).ok_or_else(another)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_npm_failed_is_what_it_says_first() {
        let said = "npm warn deprecated a@1.0.0: it's old\nnpm error code E404\n\
                    npm error 404 Not Found - GET https://registry.npmjs.org/a\n\
                    npm error A complete log of this run can be found in: /tmp/a.log\n";
        let why = npms_reason(said);
        assert_eq!(
            why,
            Some("404 Not Found - GET https://registry.npmjs.org/a")
        );
        assert_eq!(npms_reason("sh: node: not found\n"), None);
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
            assert_eq!(started_by("@acme/agent", &bin), program, "{bin}");
        }
    }
}
