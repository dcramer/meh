//! Installs the agents, and the Node they need, in meh's own folder (ON1, ON8).
//!
//! Nothing here is system-wide, and nothing is trusted because of where it came
//! from: Node is checked against a hash below, and npm checks every other file
//! against `agents/package-lock.json`.

use crate::{adapter::agents::Programs, desk::Home};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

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
fn version() -> String {
    let mut hash = Sha256::new();
    for part in [NODE, PACKAGE, LOCK, SIDECAR] {
        hash.update(part);
        hash.update([0]);
    }
    hex(&hash.finalize())[..12].to_owned()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Where the agents are, or will be. `MEH_AGENTS`, `MEH_NODE` and `MEH_OPENAI_API` point
/// somewhere else, for working on meh.
pub fn programs(home: &Home) -> Programs {
    let given = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let folder = home.0.join("agents").join(version());
    Programs {
        node: given("MEH_NODE").unwrap_or_else(|| folder.join("node/bin/node")),
        folder: given("MEH_AGENTS").unwrap_or(folder),
        openai: std::env::var("MEH_OPENAI_API")
            .unwrap_or_else(|_| "https://api.openai.com/v1".to_owned()),
    }
}

/// Install them if they aren't, and remove versions nothing uses.
pub async fn agents(home: &Home) -> Result<()> {
    if std::env::var_os("MEH_AGENTS").is_some() {
        return Ok(());
    }
    let all = home.0.join("agents");
    let folder = all.join(version());
    if !folder.is_dir() {
        // Put together elsewhere and moved into place, so half an install is never
        // mistaken for a whole one.
        let partial = all.join("partial");
        let _ = tokio::fs::remove_dir_all(&partial).await;
        tokio::fs::create_dir_all(&partial).await?;
        tracing::info!("installing the agents");
        node(&partial).await?;
        packages(&partial).await?;
        tokio::fs::rename(&partial, &folder).await?;
        tracing::info!("installed the agents");
    }
    for entry in std::fs::read_dir(&all)?.flatten() {
        // Agents only start from the current one, and an older mehd isn't running.
        if entry.path() != folder {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
    Ok(())
}

async fn node(folder: &Path) -> Result<()> {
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
    let archive = folder.join("node.tar.gz");
    let url = format!("https://nodejs.org/dist/v{NODE}/{name}.tar.gz");
    download(&url, sum.unwrap_or_default(), &archive).await?;
    let node = folder.join("node");
    tokio::fs::create_dir(&node).await?;
    let mut tar = Command::new("tar");
    tar.arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&node)
        .arg("--strip-components=1");
    finish(tar, "unpacking Node").await?;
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

async fn packages(folder: &Path) -> Result<()> {
    for (name, text) in [
        ("package.json", PACKAGE),
        ("package-lock.json", LOCK),
        ("claude.mjs", SIDECAR),
    ] {
        tokio::fs::write(folder.join(name), text).await?;
    }
    let bin = folder.join("node/bin");
    let path = std::env::var("PATH").unwrap_or_default();
    let mut npm = Command::new(bin.join("node"));
    npm.arg(folder.join("node/lib/node_modules/npm/bin/npm-cli.js"))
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
    finish(npm, "installing the agents' packages").await?;
    // npm brings Claude Code for both C libraries, and Node itself needs glibc. Nothing
    // is compiled here either, so the headers can go.
    let mut packages = tokio::fs::read_dir(folder.join("node_modules/@anthropic-ai")).await?;
    while let Some(package) = packages.next_entry().await? {
        if package.file_name().to_string_lossy().ends_with("-musl") {
            tokio::fs::remove_dir_all(package.path()).await?;
        }
    }
    let _ = tokio::fs::remove_dir_all(folder.join("node/include")).await;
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
}
