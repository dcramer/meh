use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    api::agents::AgentFile,
    release::{FetchError, Version, fetch, is_signed},
};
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

struct Sum<'a> {
    integrity: &'a str,
    signature: Option<&'a str>,
}

impl Dist {
    fn sum(&self) -> Sum<'_> {
        let mut signatures = self.signatures.iter();
        let its = signatures.find(|its| its.keyid == KEY_NAME);
        Sum {
            integrity: &self.integrity,
            signature: its.map(|its| its.sig.as_str()),
        }
    }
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

pub struct Package {
    pub name: &'static str,
    pub for_system: fn(&str, Version, &str) -> (String, String),
    pub program: fn(&Path) -> Option<PathBuf>,
    pub setup: Setup,
}

pub struct Setup {
    pub scope: &'static str,
    pub about: &'static str,
    pub version: &'static str,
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
        self.vouches(name, &listing.version, &listing.dist.sum())?;
        Ok(listing)
    }

    fn vouches(&self, name: &str, version: &str, sum: &Sum) -> Result<(), NpmError> {
        let signed = format!("{name}@{version}:{}", sum.integrity);
        let bytes = sum.signature.and_then(|its| STANDARD.decode(its).ok());
        let is_npms = is_signed(signed.as_bytes(), &bytes.unwrap_or_default(), &self.key);
        let is_hashed = sum.integrity.starts_with("sha512-");
        (is_npms && is_hashed)
            .then_some(())
            .ok_or_else(|| NpmError::Signature(name.to_owned()))
    }

    pub fn made(
        &self,
        of: &Package,
        version: Version,
        system: &str,
        file: &AgentFile,
    ) -> Result<(), NpmError> {
        let (name, version) = (of.for_system)(of.name, version, system);
        let sum = Sum {
            integrity: &file.sum,
            signature: file.signature.as_deref(),
        };
        self.vouches(&name, &version, &sum)
    }

    pub async fn newest(&self, of: &Package) -> Result<Version, NpmError> {
        let listing = self.listing(of.name, "latest").await?;
        let version = listing.version.parse();
        version.map_err(|()| NpmError::Unreadable(listing.name))
    }

    pub async fn file(
        &self,
        of: &Package,
        version: Version,
        system: &str,
    ) -> Result<AgentFile, NpmError> {
        let (name, its) = (of.for_system)(of.name, version, system);
        let listing = self.listing(&name, &its).await?;
        if listing.version != its {
            return Err(NpmError::Unreadable(name));
        }
        let signature = listing.dist.sum().signature.map(str::to_owned);
        Ok(AgentFile {
            version: version.to_string(),
            url: listing.dist.tarball,
            sum: listing.dist.integrity,
            signature,
            program: None,
        })
    }
}

pub fn program(of: &Package, folder: &Path) -> Option<PathBuf> {
    (of.program)(folder).filter(|program| program.is_file())
}
