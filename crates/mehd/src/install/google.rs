use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::release::{FetchError, Version, download, fetch};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const MANIFESTS: &str =
    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests";

#[derive(Debug, thiserror::Error)]
pub enum GoogleError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("Google didn't say which Antigravity is the newest")]
    Unreadable,
    #[error("Google has a newer Antigravity than a moment ago, so this one wasn't installed")]
    Moved,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    url: String,
    sha512: String,
}

#[derive(Clone, Debug)]
pub struct Downloads {
    pub at: String,
}

impl Default for Downloads {
    fn default() -> Self {
        Self {
            at: MANIFESTS.to_owned(),
        }
    }
}

fn platform(system: &str) -> String {
    system.replace("-x64", "_amd64").replace("-arm64", "_arm64")
}

impl Downloads {
    async fn manifest(&self, system: &str) -> Result<(Version, Manifest), GoogleError> {
        let text = fetch(&format!("{}/{}.json", self.at, platform(system))).await?;
        let manifest = serde_json::from_slice::<Manifest>(&text);
        let manifest = manifest.map_err(|_| GoogleError::Unreadable)?;
        let version = manifest.version.parse();
        let version = version.map_err(|()| GoogleError::Unreadable)?;
        Ok((version, manifest))
    }

    pub async fn newest(&self, system: &str) -> Result<Version, GoogleError> {
        Ok(self.manifest(system).await?.0)
    }

    pub async fn get(&self, version: Version, system: &str, to: &Path) -> Result<(), GoogleError> {
        let (newest, manifest) = self.manifest(system).await?;
        if newest != version {
            return Err(GoogleError::Moved);
        }
        let sum = bytes(&manifest.sha512).ok_or(GoogleError::Unreadable)?;
        let sum = format!("sha512-{}", STANDARD.encode(sum));
        Ok(download(&manifest.url, &sum, to).await?)
    }
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let is_a_sum = hex.len() == 128 && hex.is_ascii();
    let pairs = (0..hex.len()).step_by(2).filter(|_| is_a_sum);
    let read: Option<Vec<_>> = pairs
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).ok())
        .collect();
    read.filter(|bytes| !bytes.is_empty())
}

pub fn program(folder: &Path) -> Option<PathBuf> {
    let program = folder.join("antigravity");
    program.is_file().then_some(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_system_has_googles_name_for_it() {
        assert_eq!(platform("linux-x64"), "linux_amd64");
        assert_eq!(platform("darwin-arm64"), "darwin_arm64");
    }

    #[test]
    fn a_sum_is_read_whole_or_not_at_all() {
        assert_eq!(bytes(&"0f".repeat(64)), Some(vec![15; 64]));
        for wrong in ["", "0f", &"zz".repeat(64), &"é".repeat(64)] {
            assert_eq!(bytes(wrong), None, "{wrong}");
        }
    }
}
