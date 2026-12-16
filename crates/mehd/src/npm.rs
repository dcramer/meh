use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::release::{FetchError, Version, download, fetch, is_signed};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const REGISTRY: &str = "https://registry.npmjs.org";
const KEY_NAME: &str = "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U";
const KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==";

#[derive(Debug, thiserror::Error)]
pub enum NpmError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("{0} isn't signed with npm's key, so it wasn't used")]
    Signature(String),
    #[error("npm didn't say what {0} is")]
    Unreadable(String),
}

#[derive(Debug, Deserialize)]
struct Listing {
    name: String,
    version: String,
    dist: Dist,
}

#[derive(Debug, Deserialize)]
struct Dist {
    tarball: String,
    integrity: String,
    #[serde(default)]
    signatures: Vec<Signature>,
}

#[derive(Debug, Deserialize)]
struct Signature {
    keyid: String,
    sig: String,
}

#[derive(Clone, Debug)]
pub struct Registry {
    pub at: String,
    pub key: String,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            at: REGISTRY.to_owned(),
            key: KEY.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

fn package(of: Agent) -> &'static str {
    match of {
        Agent::Claude => "@anthropic-ai/claude-code",
        Agent::Codex => "@openai/codex",
    }
}

fn package_for(of: Agent, version: Version, system: &str) -> (String, String) {
    let name = package(of);
    match of {
        Agent::Claude => (format!("{name}-{system}"), version.to_string()),
        Agent::Codex => (name.to_owned(), format!("{version}-{system}")),
    }
}

impl Registry {
    async fn listing(&self, name: &str, version: &str) -> Result<Listing, NpmError> {
        let path = name.replace('/', "%2f");
        let text = fetch(&format!("{}/{path}/{version}", self.at)).await?;
        let listing = serde_json::from_slice::<Listing>(&text);
        let listing = listing
            .ok()
            .filter(|listing| listing.name == name)
            .ok_or_else(|| NpmError::Unreadable(name.to_owned()))?;
        let Listing { version, dist, .. } = &listing;
        let signed = format!("{name}@{version}:{}", dist.integrity);
        let is_npms = dist.signatures.iter().any(|signature| {
            let bytes = STANDARD.decode(&signature.sig).unwrap_or_default();
            signature.keyid == KEY_NAME && is_signed(signed.as_bytes(), &bytes, &self.key)
        });
        let is_hashed = dist.integrity.starts_with("sha512-");
        (is_npms && is_hashed)
            .then_some(listing)
            .ok_or_else(|| NpmError::Signature(name.to_owned()))
    }

    pub async fn newest(&self, of: Agent) -> Result<Version, NpmError> {
        let listing = self.listing(package(of), "latest").await?;
        let version = listing.version.parse();
        version.map_err(|()| NpmError::Unreadable(listing.name))
    }

    pub async fn get(
        &self,
        of: Agent,
        version: Version,
        system: &str,
        to: &Path,
    ) -> Result<(), NpmError> {
        let (name, version) = package_for(of, version, system);
        let listing = self.listing(&name, &version).await?;
        if listing.version != version {
            return Err(NpmError::Unreadable(name));
        }
        Ok(download(&listing.dist.tarball, &listing.dist.integrity, to).await?)
    }
}

pub fn program(of: Agent, folder: &Path) -> Option<PathBuf> {
    let program = match of {
        Agent::Claude => folder.join("claude"),
        Agent::Codex => {
            let mut systems = std::fs::read_dir(folder.join("vendor")).ok()?.flatten();
            systems.next()?.path().join("bin/codex")
        }
    };
    program.is_file().then_some(program)
}
