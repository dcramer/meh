//! Installs the agents, and the Node they need, in meh's own folder (ON1, ON8). Each one
//! only comes to a computer that uses it, because each is hundreds of megabytes.
//!
//! Nothing here is system-wide, and nothing is trusted because of where it came
//! from: Node is checked against a hash below, and npm checks every other file
//! against `agents/package-lock.json`.

use crate::{adapter::agents::Programs, desk::Home};
use meh_proto::profile::Harness;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    sync::{Mutex, watch},
};

const PACKAGE: &str = include_str!("../../../agents/package.json");
const LOCK: &str = include_str!("../../../agents/package-lock.json");
const SIDECAR: &str = include_str!("../../../agents/claude.mjs");

const NODE: &str = "26.15.0";
const NODE_SUMS: [(&str, &str); 4] = [
    (
        "darwin-arm64",
        "6de622de10ad1bd66a25d6d5d9cef09aafc9b9985a79e83dfa0d52f0c93be406",
    ),
    (
        "darwin-x64",
        "4cb7bb2d4757f21159359588d340a77df31c6055af4948e0891de910474f7f06",
    ),
    (
        "linux-arm64",
        "7fee839b2ac4e5f1ed4cf56c2e484b317e9ca8e06b7829fa10ba465a98251e67",
    ),
    (
        "linux-x64",
        "a531f5c08156828506cb0db029ef0ed4c4411482a2961763bcb1408ff2dbc0c0",
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("meh has no agents for {0}")]
    System(String),
    #[error("couldn't reach {0}")]
    Unreachable(String),
    #[error("couldn't download {url}: {error}")]
    Download { url: String, error: String },
    #[error("{0} doesn't match its checksum, so it wasn't used")]
    Checksum(String),
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

type Result<T> = std::result::Result<T, InstallError>;

/// Changes whenever anything that would be installed does.
fn version(of: Harness) -> String {
    let (package, lock) = only(of);
    let mut hash = Sha256::new();
    for part in [NODE, &package, &lock, sidecar(of).unwrap_or_default()] {
        hash.update(part);
        hash.update([0]);
    }
    let name = match of {
        Harness::ClaudeCode => "claude",
        Harness::Codex => "codex",
    };
    format!("{name}-{}", &hex(&hash.finalize())[..12])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How meh talks to it, if it needs something of ours for that.
fn sidecar(of: Harness) -> Option<&'static str> {
    (of == Harness::ClaudeCode).then_some(SIDECAR)
}

/// The package and lockfile with only what one agent needs. Codex is one program that
/// depends on nothing, so everything else is Claude Code's.
fn only(of: Harness) -> (String, String) {
    let its = |name: &str| name.starts_with("@openai/") == (of == Harness::Codex);
    let keep = |list: &mut Value| {
        if let Some(list) = list.as_object_mut() {
            list.retain(|name, _| its(name));
        }
    };
    let read = |text| serde_json::from_str::<Value>(text).unwrap_or_default();
    let (mut package, mut lock) = (read(PACKAGE), read(LOCK));
    keep(&mut package["dependencies"]);
    keep(&mut lock["packages"][""]["dependencies"]);
    if let Some(packages) = lock["packages"].as_object_mut() {
        packages.retain(|path, _| path.is_empty() || its(path.trim_start_matches("node_modules/")));
    }
    (package.to_string(), lock.to_string())
}

/// Where the agents are, or will be. `MEH_AGENTS`, `MEH_NODE` and `MEH_OPENAI_API` point
/// somewhere else, for working on meh.
pub fn programs(home: &Home) -> Programs {
    let given = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let all = home.0.join("agents");
    let own = given("MEH_AGENTS");
    let folder = |of| own.clone().unwrap_or_else(|| all.join(version(of)));
    Programs {
        node: given("MEH_NODE").unwrap_or_else(|| all.join(node_name()).join("bin/node")),
        claude: folder(Harness::ClaudeCode),
        codex: folder(Harness::Codex),
        openai: std::env::var("MEH_OPENAI_API")
            .unwrap_or_else(|_| "https://api.openai.com/v1".to_owned()),
        installer: Some(Arc::new(Installer::new(all, own.is_some()))),
    }
}

fn node_name() -> String {
    format!("node-{NODE}")
}

/// Which agents are here, and which are on their way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Agents {
    pub installed: BTreeSet<Harness>,
    pub installing: BTreeSet<Harness>,
    /// Why one couldn't be installed, until it is.
    pub failed: BTreeMap<Harness, String>,
}

/// Installs an agent when it's first needed.
#[derive(Debug)]
pub struct Installer {
    all: PathBuf,
    /// They're in a folder of your own, so there's nothing to download.
    given: bool,
    now: watch::Sender<Agents>,
    node: Mutex<()>,
    claude: Mutex<()>,
    codex: Mutex<()>,
}

impl Installer {
    fn new(all: PathBuf, given: bool) -> Self {
        let mut now = Agents::default();
        if !given {
            let here = |of: &Harness| all.join(version(*of)).is_dir();
            now.installed = Harness::ALL.into_iter().filter(here).collect();
        }
        Self {
            all,
            given,
            now: watch::Sender::new(now),
            node: Mutex::default(),
            claude: Mutex::default(),
            codex: Mutex::default(),
        }
    }

    pub fn now(&self) -> Agents {
        self.now.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Agents> {
        self.now.subscribe()
    }

    /// Say that these are coming, before the first one starts.
    pub fn expect(&self, wanted: &BTreeSet<Harness>) {
        self.now.send_if_modified(|now| {
            let more: Vec<_> = wanted.difference(&now.installed).copied().collect();
            let before = now.installing.len();
            now.installing.extend(more);
            now.installing.len() != before
        });
    }

    /// Returns once it's installed, whoever started that.
    pub async fn need(&self, of: Harness) -> Result<()> {
        if self.now.borrow().installed.contains(&of) {
            return Ok(());
        }
        self.expect(&[of].into());
        let one_at_a_time = match of {
            Harness::ClaudeCode => &self.claude,
            Harness::Codex => &self.codex,
        };
        let _turn = one_at_a_time.lock().await;
        if self.now.borrow().installed.contains(&of) {
            return Ok(());
        }
        let done = self.install(of).await;
        self.now.send_modify(|now| {
            now.installing.remove(&of);
            match &done {
                Ok(()) => {
                    now.installed.insert(of);
                    now.failed.remove(&of);
                }
                Err(error) => drop(now.failed.insert(of, error.to_string())),
            }
        });
        done
    }

    async fn install(&self, of: Harness) -> Result<()> {
        let name = version(of);
        if self.given || self.all.join(&name).is_dir() {
            return Ok(());
        }
        tracing::info!("gen_ai.agent.name" = of.name(), "installing an agent");
        let node = {
            let _turn = self.node.lock().await;
            let node = self.all.join(node_name());
            if !node.is_dir() {
                self.put(&node_name(), async |folder| unpack_node(folder).await)
                    .await?;
            }
            node
        };
        self.put(&name, async |folder| packages(folder, of, &node).await)
            .await?;
        tracing::info!("gen_ai.agent.name" = of.name(), "installed an agent");
        Ok(())
    }

    /// Put together elsewhere and moved into place, so half an install is never mistaken
    /// for a whole one.
    async fn put(&self, name: &str, fill: impl AsyncFnOnce(&Path) -> Result<()>) -> Result<()> {
        let partial = self.all.join(format!("partial-{name}"));
        let _ = tokio::fs::remove_dir_all(&partial).await;
        tokio::fs::create_dir_all(&partial).await?;
        fill(&partial).await?;
        Ok(tokio::fs::rename(&partial, self.all.join(name)).await?)
    }

    /// Remove agents that aren't used here, and versions from before.
    pub async fn keep_only(&self, used: &BTreeSet<Harness>) {
        let mut keep = BTreeSet::new();
        self.now.send_if_modified(|now| {
            let before = now.clone();
            now.installed.retain(|of| used.contains(of));
            now.failed.retain(|of, _| used.contains(of));
            keep = now.installed.union(&now.installing).copied().collect();
            *now != before
        });
        if self.given {
            return;
        }
        let mut names: BTreeSet<_> = keep.into_iter().map(version).collect();
        if !names.is_empty() {
            names.insert(node_name());
        }
        let Ok(entries) = std::fs::read_dir(&self.all) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // What's still being put together counts too.
            if !names.contains(name.trim_start_matches("partial-")) {
                let _ = tokio::fs::remove_dir_all(entry.path()).await;
            }
        }
    }
}

/// Whether somebody has signed in to it here, going by which files there are. What's in
/// them is the agent's business.
pub fn seems_signed_in(of: Harness) -> bool {
    let folder = |variable: &str, usual: &str| {
        let own = std::env::var_os(variable).map(PathBuf::from);
        own.unwrap_or_else(|| crate::desk::home_folder().join(usual))
    };
    match of {
        // On a Mac the sign-in itself is in the keychain, so this only sees that somebody
        // has used it.
        Harness::ClaudeCode if cfg!(target_os = "macos") => {
            let settings = folder("CLAUDE_CONFIG_DIR", "");
            settings.join(".claude.json").is_file()
        }
        Harness::ClaudeCode => folder("CLAUDE_CONFIG_DIR", ".claude")
            .join(".credentials.json")
            .is_file(),
        Harness::Codex => folder("CODEX_HOME", ".codex").join("auth.json").is_file(),
    }
}

async fn unpack_node(node: &Path) -> Result<()> {
    let system = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x64",
        (os, arch) => return Err(InstallError::System(format!("{os} on {arch}"))),
    };
    let sum = NODE_SUMS
        .iter()
        .find(|(name, _)| *name == system)
        .map(|(_, sum)| *sum);
    let name = format!("node-v{NODE}-{system}");
    let archive = node.join("node.tar.gz");
    let url = format!("https://nodejs.org/dist/v{NODE}/{name}.tar.gz");
    download(&url, sum.unwrap_or_default(), &archive).await?;
    let mut tar = Command::new("tar");
    tar.arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(node)
        .arg("--strip-components=1");
    finish(tar, "unpacking Node").await?;
    // Nothing is compiled here, so the headers can go.
    let _ = tokio::fs::remove_dir_all(node.join("include")).await;
    Ok(tokio::fs::remove_file(archive).await?)
}

fn failed(url: &str) -> impl Fn(reqwest::Error) -> InstallError {
    move |error| {
        if error.is_connect() || error.is_timeout() {
            let host = error.url().and_then(|url| url.host_str()).unwrap_or(url);
            return InstallError::Unreachable(host.to_owned());
        }
        InstallError::Download {
            url: url.to_owned(),
            // reqwest's own message repeats the address and hides the reason.
            error: std::error::Error::source(&error).map_or(error.to_string(), ToString::to_string),
        }
    }
}

async fn get(url: &str) -> reqwest::Result<reqwest::Response> {
    let http = meh_link::tls::internet()
        .read_timeout(Duration::from_secs(60))
        .build()?;
    http.get(url).send().await?.error_for_status()
}

/// A small file, such as a list of checksums. It's up to the caller to check it.
pub async fn fetch(url: &str) -> Result<Vec<u8>> {
    const MOST: usize = 64 * 1024;
    let mut response = get(url).await.map_err(failed(url))?;
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.map_err(failed(url))? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MOST {
            return Err(InstallError::Failed(format!(
                "{url} is too big to be what it should be"
            )));
        }
    }
    Ok(bytes)
}

/// Save a file, but only if it's exactly the one expected.
pub async fn download(url: &str, sum: &str, to: &Path) -> Result<()> {
    let mut response = get(url).await.map_err(failed(url))?;
    let mut file = tokio::fs::File::create(to).await?;
    let mut hash = Sha256::new();
    while let Some(chunk) = response.chunk().await.map_err(failed(url))? {
        hash.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    if hex(&hash.finalize()) != sum {
        tokio::fs::remove_file(to).await?;
        return Err(InstallError::Checksum(url.to_owned()));
    }
    Ok(())
}

async fn packages(folder: &Path, of: Harness, node: &Path) -> Result<()> {
    let (package, lock) = only(of);
    for (name, text) in [
        ("package.json", Some(&*package)),
        ("package-lock.json", Some(&*lock)),
        ("claude.mjs", sidecar(of)),
    ] {
        if let Some(text) = text {
            tokio::fs::write(folder.join(name), text).await?;
        }
    }
    let bin = node.join("bin");
    let path = std::env::var("PATH").unwrap_or_default();
    let mut npm = Command::new(bin.join("node"));
    npm.arg(node.join("lib/node_modules/npm/bin/npm-cli.js"))
        // Exactly what the lockfile says, and no package gets to run anything.
        .args([
            "ci",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--omit=dev",
        ])
        .arg("--cache")
        .arg(folder.join("cache"))
        .current_dir(folder)
        .env("PATH", format!("{}:{path}", bin.display()));
    finish(npm, "installing its packages").await?;
    if of == Harness::ClaudeCode {
        // npm brings it for both C libraries, and Node itself needs glibc.
        let mut packages = tokio::fs::read_dir(folder.join("node_modules/@anthropic-ai")).await?;
        while let Some(package) = packages.next_entry().await? {
            if package.file_name().to_string_lossy().ends_with("-musl") {
                tokio::fs::remove_dir_all(package.path()).await?;
            }
        }
    }
    Ok(tokio::fs::remove_dir_all(folder.join("cache")).await?)
}

async fn finish(mut command: Command, doing: &str) -> Result<()> {
    let output = command.kill_on_drop(true).output().await?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let last = said
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no reason given");
    Err(InstallError::Failed(format!("{doing} failed: {last}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn a_changed_file_is_never_kept() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 1024]).await;
                let reply =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
                socket.write_all(reply).await.unwrap();
            }
        });
        let to = std::env::temp_dir().join(format!("meh-download-{:x}", rand::random::<u64>()));
        let right = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        download(&url, right, &to).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
        let refused = download(&url, &right.replace('2', "3"), &to).await;
        assert!(matches!(refused, Err(InstallError::Checksum(_))));
        assert!(!to.exists());
    }

    #[test]
    fn the_lockfile_checks_every_download() {
        let lock: serde_json::Value = serde_json::from_str(LOCK).unwrap();
        for (path, package) in lock["packages"].as_object().unwrap() {
            assert!(
                path.is_empty() || package["integrity"].is_string(),
                "{path} has no checksum"
            );
        }
    }

    #[test]
    fn each_agent_comes_with_all_it_needs_and_not_the_other() {
        let mut seen = 0;
        for of in Harness::ALL {
            let (package, lock) = only(of);
            let [package, lock] =
                [package, lock].map(|t| serde_json::from_str::<Value>(&t).unwrap());
            let packages = lock["packages"].as_object().unwrap();
            assert_eq!(package["dependencies"], packages[""]["dependencies"]);
            assert!(!package["dependencies"].as_object().unwrap().is_empty());
            for (path, about) in packages {
                let needs = about["dependencies"].as_object().into_iter().flatten();
                for (name, _) in needs {
                    // Beside it, or anywhere above.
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
                    assert!(found, "{path} needs {name}, which {} leaves out", of.name());
                }
            }
            seen += packages.len() - 1;
        }
        let all: Value = serde_json::from_str(LOCK).unwrap();
        assert_eq!(seen, all["packages"].as_object().unwrap().len() - 1);
        assert_ne!(version(Harness::ClaudeCode), version(Harness::Codex));
    }

    #[tokio::test]
    async fn only_agents_in_use_stay() {
        let all = std::env::temp_dir().join(format!("meh-agents-{:x}", rand::random::<u64>()));
        let [claude, codex] = Harness::ALL.map(version);
        for name in [
            &*claude,
            &codex,
            &node_name(),
            "ee0c02644cb4",
            "partial-codex-old",
        ] {
            std::fs::create_dir_all(all.join(name)).unwrap();
        }
        let left = || {
            let mut names: Vec<_> = std::fs::read_dir(&all)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        let installer = Installer::new(all.clone(), false);
        assert_eq!(installer.now().installed, Harness::ALL.into());
        installer.keep_only(&[Harness::ClaudeCode].into()).await;
        assert_eq!(left(), [claude, node_name()]);
        assert_eq!(installer.now().installed, [Harness::ClaudeCode].into());
        installer.need(Harness::ClaudeCode).await.unwrap();
        // One that's on its way isn't in the way.
        installer.expect(&[Harness::Codex].into());
        std::fs::create_dir(all.join(format!("partial-{codex}"))).unwrap();
        installer.keep_only(&BTreeSet::new()).await;
        assert_eq!(left(), [node_name(), format!("partial-{codex}")]);
        std::fs::remove_dir_all(all).unwrap();
    }
}
