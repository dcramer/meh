//! Keeps mehd up to date (ON6). A gateway looks for new releases and updates itself. A
//! worker takes the version of the gateway it's linked to (AD5).
//!
//! A release is a folder with a program for each system and `release.txt`, which names
//! the version and every program's checksum. That file is signed. The key to check it
//! with is built in, so a build without one never updates itself.

use crate::{
    desk::{Desk, Home},
    install::{self, InstallError},
};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_telemetry::Environment;
use std::{
    collections::BTreeMap,
    fmt, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};
use tokio::{sync::watch, time::Instant};

/// The public key releases are signed with, as in its PEM file, without the first and
/// last lines.
const KEY: Option<&str> = option_env!("MEH_RELEASE_KEY");
const RELEASES: &str = "https://meh.tools/releases";
const LOOK: Duration = Duration::from_secs(6 * 60 * 60);
/// How often to see whether nothing is running.
const QUIET: Duration = Duration::from_secs(5);
/// After this, it doesn't wait for turns to end any more.
const PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    pub fn own() -> Self {
        env!("CARGO_PKG_VERSION").parse().unwrap_or(Self([0; 3]))
    }
}

impl FromStr for Version {
    type Err = ();

    /// Only plain versions, so one can't name some other folder.
    fn from_str(text: &str) -> Result<Self, ()> {
        let mut parts = text.trim().split('.');
        let mut part = || {
            let part = parts
                .next()
                .filter(|part| part.bytes().all(|b| b.is_ascii_digit()));
            part.and_then(|part| part.parse().ok()).ok_or(())
        };
        let version = [part()?, part()?, part()?];
        if parts.next().is_some() {
            Err(())
        } else {
            Ok(Self(version))
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Install(#[from] InstallError),
    #[error("the release isn't signed with meh's key, so it wasn't used")]
    Signature,
    #[error("the release has nothing for {0}")]
    System(String),
    #[error("the release doesn't say what it is")]
    Unreadable,
    #[error("the new version doesn't start: {0}")]
    Broken(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// What `release.txt` says: "mehd 0.4.2", then a checksum and a file name on each line.
#[derive(Debug, PartialEq, Eq)]
struct Release {
    version: Version,
    sums: BTreeMap<String, String>,
}

fn read(text: &[u8], signature: &[u8], key: &str) -> Result<Release, UpdateError> {
    let key = STANDARD
        .decode(key.trim())
        .map_err(|_| UpdateError::Signature)?;
    // The key's own bytes are the end of what a PEM file holds.
    let point = key
        .len()
        .checked_sub(65)
        .map(|start| &key[start..])
        .ok_or(UpdateError::Signature)?;
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point)
        .verify(text, signature)
        .map_err(|_| UpdateError::Signature)?;
    let text = std::str::from_utf8(text).map_err(|_| UpdateError::Unreadable)?;
    let mut lines = text.lines();
    let version = lines
        .next()
        .and_then(|line| line.strip_prefix("mehd ")?.parse().ok());
    let version = version.ok_or(UpdateError::Unreadable)?;
    let sums = lines
        .filter_map(|line| line.split_once("  "))
        .map(|(sum, file)| (file.to_owned(), sum.to_owned()));
    Ok(Release {
        version,
        sums: sums.collect(),
    })
}

/// What this computer's program is called in a release.
pub fn file_name() -> String {
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let chip = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    format!("mehd-{system}-{chip}")
}

#[derive(Clone)]
pub struct Updates {
    /// The version to be, if it's newer than this one.
    wanted: watch::Sender<Option<Version>>,
    /// `MEH_RELEASES` points somewhere else, for working on meh. It has to be signed all
    /// the same.
    releases: String,
}

/// A new version, checked and in place. Nothing is running, and nothing can start.
pub struct Ready {
    pub program: PathBuf,
    pub version: Version,
}

impl Default for Updates {
    fn default() -> Self {
        let releases = std::env::var("MEH_RELEASES").unwrap_or_else(|_| RELEASES.to_owned());
        Self {
            wanted: watch::Sender::new(None),
            releases,
        }
    }
}

impl Updates {
    /// Never goes back to an older one, whoever asks.
    pub fn want(&self, version: Version) {
        self.wanted.send_if_modified(|wanted| {
            let newer = version > wanted.unwrap_or(Version::own());
            if newer {
                *wanted = Some(version);
            }
            newer
        });
    }

    /// For a gateway: see what's new, now and a few times a day.
    pub async fn look(self) {
        if KEY.is_none() {
            return;
        }
        loop {
            match install::fetch(&format!("{}/latest", self.releases)).await {
                Ok(latest) => match String::from_utf8_lossy(&latest).parse() {
                    Ok(version) => self.want(version),
                    Err(()) => tracing::warn!("couldn't tell what the latest release is"),
                },
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't look for updates")
                }
            }
            // Spread out, so every gateway doesn't ask at once.
            tokio::time::sleep(LOOK.mul_f32(rand::random_range(0.8..1.2))).await;
        }
    }

    /// Wait for a new version, get it, and wait until no turn is running. Returns once
    /// it's time to start again as the new one.
    pub async fn ready(&self, home: &Home, desk: &Desk) -> Ready {
        let Some(key) = KEY else {
            return std::future::pending().await;
        };
        let mut wanted = self.wanted.subscribe();
        let mut since: Option<(Version, Instant)> = None;
        loop {
            let version = *wanted.borrow_and_update();
            let Some(version) = version else {
                if wanted.changed().await.is_err() {
                    return std::future::pending().await;
                }
                continue;
            };
            match self.get(version, key, home).await {
                Ok(program) => {
                    // A day from the first time it could have, even if another comes out.
                    let (_, start) = *since.get_or_insert_with(|| (version, Instant::now()));
                    tracing::info!("{version} is ready, and starts once nothing is running");
                    tokio::select! {
                        () = quiet(desk, start + PATIENCE) => return Ready { program, version },
                        _ = wanted.changed() => {}
                    }
                }
                Err(error) => {
                    tracing::error!("exception.message" = %error, %version, "couldn't update");
                    let _ = tokio::time::timeout(LOOK, wanted.changed()).await;
                }
            }
        }
    }

    /// Download it, check it, and see that it runs here.
    async fn get(&self, version: Version, key: &str, home: &Home) -> Result<PathBuf, UpdateError> {
        let at = format!("{}/{version}", self.releases);
        let text = install::fetch(&format!("{at}/release.txt")).await?;
        let signature = install::fetch(&format!("{at}/release.txt.sig")).await?;
        let release = read(&text, &signature, key)?;
        // An old release is signed too. It mustn't pass for the one asked for.
        if release.version != version {
            return Err(UpdateError::Unreadable);
        }
        let name = file_name();
        let sum = release
            .sums
            .get(&name)
            .ok_or_else(|| UpdateError::System(name.clone()))?;
        let folder = home.0.join("updates");
        tokio::fs::create_dir_all(&folder).await?;
        let program = folder.join(format!("mehd-{version}"));
        install::download(&format!("{at}/{name}"), sum, &program).await?;
        tokio::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).await?;
        let output = tokio::process::Command::new(&program)
            .arg("--version")
            .output()
            .await?;
        let said = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || !said.trim().ends_with(&version.to_string()) {
            return Err(UpdateError::Broken(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        Ok(program)
    }
}

/// Until no turn is running, or the time is up. From then on none can start.
async fn quiet(desk: &Desk, deadline: Instant) {
    while Instant::now() < deadline {
        if desk.worker().hold_turns() {
            return;
        }
        tokio::time::sleep(QUIET).await;
    }
}

/// Take this program's place and carry on as the new one. Only returns if it couldn't.
pub fn become_new(ready: &Ready, own: &Path, given: &Environment) -> io::Error {
    if let Err(error) = replace(&ready.program, own) {
        // Installed by a package manager, say, or owned by somebody else.
        return io::Error::new(
            error.kind(),
            format!("couldn't replace {}: {error}", own.display()),
        );
    }
    start_over(own, given)
}

/// Begin again as what `meh.json` says now. The arguments aren't repeated: what they
/// asked for is in there, and a code only works once. Only returns if it couldn't.
pub fn start_over(own: &Path, given: &Environment) -> io::Error {
    std::process::Command::new(own).envs(given.taken()).exec()
}

fn replace(new: &Path, own: &Path) -> io::Result<()> {
    // Copied next to it first: a rename is all or nothing, but only on one disk.
    let beside = own.with_extension("new");
    std::fs::copy(new, &beside)?;
    std::fs::rename(&beside, own)?;
    std::fs::remove_file(new)
}

/// Whether this program is one meh may replace.
pub fn can_replace(own: &Path) -> bool {
    let probe = own.with_extension("new");
    let can = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(probe);
    can
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair},
    };

    fn sign(text: &[u8]) -> (String, Vec<u8>) {
        let random = SystemRandom::new();
        let pair = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pair.as_ref()).unwrap();
        let signature = pair.sign(&random, text).unwrap().as_ref().to_vec();
        (STANDARD.encode(pair.public_key().as_ref()), signature)
    }

    #[test]
    fn only_a_signed_release_is_read() {
        let text = b"mehd 0.4.2\nabc123  mehd-linux-x64\ndef456  mehd-darwin-arm64\n";
        let (key, signature) = sign(text);
        let release = read(text, &signature, &key).unwrap();
        assert_eq!(release.version.to_string(), "0.4.2");
        assert_eq!(release.sums["mehd-linux-x64"], "abc123");

        let changed = b"mehd 0.4.2\nevil00  mehd-linux-x64\ndef456  mehd-darwin-arm64\n";
        assert!(matches!(
            read(changed, &signature, &key),
            Err(UpdateError::Signature)
        ));
        let (other, _) = sign(text);
        assert!(matches!(
            read(text, &signature, &other),
            Err(UpdateError::Signature)
        ));
        assert!(matches!(
            read(text, &signature, ""),
            Err(UpdateError::Signature)
        ));
        assert!(matches!(read(text, b"", &key), Err(UpdateError::Signature)));
    }

    #[test]
    fn versions_are_only_versions() {
        let version = |text: &str| text.parse::<Version>();
        assert!(version("0.10.0").unwrap() > version("0.9.12").unwrap());
        assert_eq!(version("1.2.3\n").unwrap().to_string(), "1.2.3");
        for wrong in [
            "",
            "1.2",
            "1.2.3.4",
            "../1.2.3",
            "1.2.3-beta",
            "1..3",
            "+1.2.3",
            "v1.2.3",
        ] {
            assert!(version(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn it_never_wants_an_older_version() {
        let updates = Updates::default();
        updates.want(Version([0, 0, 1]));
        updates.want(Version::own());
        assert_eq!(*updates.wanted.borrow(), None);
        updates.want(Version([99, 1, 0]));
        updates.want(Version([99, 0, 0]));
        assert_eq!(*updates.wanted.borrow(), Some(Version([99, 1, 0])));
    }

    #[test]
    fn a_program_is_replaced_whole() {
        let folder = std::env::temp_dir().join(format!("meh-replace-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&folder).unwrap();
        let (new, own) = (folder.join("mehd-9.9.9"), folder.join("mehd"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&own, "old").unwrap();
        assert!(can_replace(&own));
        replace(&new, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
