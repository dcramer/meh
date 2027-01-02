use super::{NODE_VERSION, release_policy::ReleasePolicy};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use meh_link::{
    api::agents::AgentFile,
    release::{FetchError, Version, downloads, fetch, is_signed},
};
use meh_proto::{extension::NpmPackage, formatting::read_time};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    time::Duration,
};

const REGISTRY_URL: &str = "https://registry.npmjs.org";
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
pub const KEY_ID: &str = "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U";
const KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==";
pub const RETIRED_KEY_ID: &str = "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA";
const RETIRED_KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==";

#[derive(Debug, thiserror::Error)]
pub enum NpmError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("{0} isn't signed with npm's key, so it wasn't used")]
    Signature(String),
    #[error("npm returned no details for {0}")]
    Unreadable(String),
    #[error("couldn't ask npm about {0}")]
    Unreachable(String),
}

pub struct PackageVersions(BTreeMap<String, PackageDocument>);

impl PackageVersions {
    fn has(
        &self,
        of: &NpmPackage,
        version: Version,
        shipped: &str,
        policy: &ReleasePolicy,
    ) -> Option<Version> {
        let list = self.0.get(&of.name)?;
        let name = of.at(&version.to_string());
        let its = list.versions.get(&name);
        its.filter(|its| !its.is_deprecated() && its.runs_on(NODE_VERSION))?;
        let published = list.time.get(&name).and_then(Value::as_str);
        policy.accepts(&version.to_string(), shipped, published)
    }

    pub fn newest(
        &self,
        packages: &[NpmPackage],
        shipped: &str,
        policy: &ReleasePolicy,
    ) -> Option<Version> {
        let first = packages.first()?;
        let all = self.0.get(&first.name)?.versions.keys();
        let all = all.filter_map(|name| first.version_in(name)?.parse().ok());
        let is_everywhere = |version: &Version| {
            let mut all = packages.iter();
            all.all(|of| self.has(of, *version, shipped, policy).is_some())
        };
        all.filter(is_everywhere).max()
    }
}

#[derive(Debug, Deserialize)]
struct PackageDocument {
    name: String,
    versions: BTreeMap<String, VersionInfo>,
    time: BTreeMap<String, Value>,
}

fn to_cargo_range(range: &str) -> String {
    if let Some((from, to)) = range.split_once(" - ") {
        return format!(">={}, <={}", from.trim(), to.trim());
    }
    let is_a_number = |c: char| c.is_ascii_digit();
    let mut said = String::new();
    for word in range.split_whitespace() {
        let begins =
            said.is_empty() || said.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '*');
        if begins && !said.is_empty() {
            said.push(',');
        }
        let at = word.find(is_a_number).unwrap_or(word.len());
        let (how, version) = word.split_at(at);
        let how = how.trim_end_matches('v');
        let is_exact = begins && how.is_empty() && !version.contains(['x', 'X', '*']);
        if is_exact && !version.is_empty() {
            said.push('=');
        }
        said.push_str(how);
        said.push_str(version);
    }
    said
}

#[derive(Debug, Deserialize)]
struct VersionInfo {
    #[serde(default)]
    deprecated: Value,
    #[serde(default)]
    engines: Value,
}

impl VersionInfo {
    fn is_deprecated(&self) -> bool {
        match &self.deprecated {
            Value::String(why) => !why.is_empty(),
            its => *its == true,
        }
    }

    fn runs_on(&self, node: &str) -> bool {
        let Ok(node) = semver::Version::parse(node) else {
            return true;
        };
        let wanted = self.engines["node"].as_str().unwrap_or_default();
        wanted.split("||").any(|all| {
            let range = semver::VersionReq::parse(&to_cargo_range(all));
            range.map_or(true, |range| range.matches(&node))
        })
    }
}

#[derive(Debug, Deserialize)]
struct VersionListing {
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

struct SignedSum<'a> {
    integrity: &'a str,
    signature: Option<&'a str>,
}

impl Dist {
    fn signed_sum(&self, key: &str) -> SignedSum<'_> {
        let mut signatures = self.signatures.iter();
        let its = signatures.find(|its| its.keyid == key);
        SignedSum {
            integrity: &self.integrity,
            signature: its.map(|its| its.sig.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NpmRegistry {
    pub url: String,
    pub key: String,
    pub retired_key: String,
}

impl Default for NpmRegistry {
    fn default() -> Self {
        Self {
            url: REGISTRY_URL.to_owned(),
            key: KEY.to_owned(),
            retired_key: RETIRED_KEY.to_owned(),
        }
    }
}

impl NpmRegistry {
    async fn fetch_listing(&self, name: &str, version: &str) -> Result<VersionListing, NpmError> {
        let path = name.replace('/', "%2f");
        let text = fetch(&format!("{}/{path}/{version}", self.url)).await?;
        let listing = serde_json::from_slice::<VersionListing>(&text);
        listing
            .ok()
            .filter(|listing| listing.name == name)
            .ok_or_else(|| NpmError::Unreadable(name.to_owned()))
    }

    async fn verified_listing(
        &self,
        name: &str,
        version: &str,
    ) -> Result<VersionListing, NpmError> {
        let listing = self.fetch_listing(name, version).await?;
        let sum = listing.dist.signed_sum(KEY_ID);
        self.verify_signature(&self.key, name, &listing.version, &sum)?;
        Ok(listing)
    }

    async fn verified_listing_with_any_key(
        &self,
        name: &str,
        version: &str,
    ) -> Result<VersionListing, NpmError> {
        let listing = self.fetch_listing(name, version).await?;
        let now = self.verify_signature(&self.key, name, version, &listing.dist.signed_sum(KEY_ID));
        now.or_else(|_| {
            self.verify_signature(
                &self.retired_key,
                name,
                version,
                &listing.dist.signed_sum(RETIRED_KEY_ID),
            )
        })?;
        Ok(listing)
    }

    fn verify_signature(
        &self,
        key: &str,
        name: &str,
        version: &str,
        sum: &SignedSum,
    ) -> Result<(), NpmError> {
        let signed = format!("{name}@{version}:{}", sum.integrity);
        let bytes = sum.signature.and_then(|its| STANDARD.decode(its).ok());
        let is_npms = is_signed(signed.as_bytes(), &bytes.unwrap_or_default(), key);
        let is_hashed = sum.integrity.starts_with("sha512-");
        (is_npms && is_hashed)
            .then_some(())
            .ok_or_else(|| NpmError::Signature(name.to_owned()))
    }

    pub fn verify_file(
        &self,
        of: &NpmPackage,
        version: Version,
        file: &AgentFile,
    ) -> Result<(), NpmError> {
        let sum = SignedSum {
            integrity: &file.sum,
            signature: file.signature.as_deref(),
        };
        self.verify_signature(&self.key, &of.name, &of.at(&version.to_string()), &sum)
    }

    pub async fn newest(&self, all: &[NpmPackage]) -> Result<Option<Version>, NpmError> {
        let names: BTreeSet<_> = all.iter().map(|of| &*of.name).collect();
        let mut newest = None;
        for name in names {
            let listing = self.verified_listing(name, "latest").await?;
            let version: Result<Version, ()> = listing.version.parse();
            let version = version.map_err(|()| NpmError::Unreadable(listing.name))?;
            newest = Some(newest.map_or(version, |its: Version| its.min(version)));
        }
        Ok(newest)
    }

    async fn package_document(&self, name: &str) -> Result<PackageDocument, NpmError> {
        let unreachable = |_| NpmError::Unreachable(name.to_owned());
        let unreadable = || NpmError::Unreadable(name.to_owned());
        let url = format!("{}/{}", self.url, name.replace('/', "%2f"));
        let http = downloads(&url).timeout(TIMEOUT).build();
        let asked = http
            .map_err(unreachable)?
            .get(url)
            .header("accept-encoding", "gzip");
        let reply = asked.send().await.and_then(|its| its.error_for_status());
        let mut reply = reply.map_err(unreachable)?;
        let is_packed = reply.headers().get("content-encoding");
        let is_packed = is_packed.is_some_and(|its| its == "gzip");
        let mut bytes = vec![];
        while let Some(more) = reply.chunk().await.map_err(unreachable)? {
            bytes.extend_from_slice(&more);
            if bytes.len() > MAX_BYTES {
                return Err(unreadable());
            }
        }
        let read = move || match is_packed {
            true => serde_json::from_reader(std::io::BufReader::new(
                GzDecoder::new(&*bytes).take(MAX_UNPACKED_BYTES),
            )),
            false => serde_json::from_slice(&bytes),
        };
        let whole = meh_telemetry::blocking(read)
            .await
            .map_err(|_| unreadable())?;
        whole
            .ok()
            .filter(|its: &PackageDocument| its.name == name)
            .ok_or_else(unreadable)
    }

    pub async fn package_versions(&self, all: &[NpmPackage]) -> Result<PackageVersions, NpmError> {
        let mut lists = BTreeMap::new();
        for of in all {
            if !lists.contains_key(&of.name) {
                lists.insert(of.name.clone(), self.package_document(&of.name).await?);
            }
        }
        Ok(PackageVersions(lists))
    }

    pub async fn file(&self, of: &NpmPackage, version: Version) -> Result<AgentFile, NpmError> {
        let its = of.at(&version.to_string());
        let listing = self.verified_listing(&of.name, &its).await?;
        if listing.version != its {
            return Err(NpmError::Unreadable(of.name.clone()));
        }
        let signature = listing.dist.signed_sum(KEY_ID).signature.map(str::to_owned);
        Ok(AgentFile {
            version: version.to_string(),
            url: listing.dist.tarball,
            sum: listing.dist.integrity,
            signature,
            program: None,
        })
    }

    pub async fn published_ms(&self, name: &str, version: &str) -> Result<u64, NpmError> {
        let document = self.package_document(name).await?;
        let published = document.time.get(version).and_then(Value::as_str);
        let published = published.and_then(read_time);
        published.ok_or_else(|| NpmError::Unreadable(name.to_owned()))
    }

    pub async fn verify_dependency(
        &self,
        name: &str,
        version: &str,
        tarball: &str,
        integrity: &str,
    ) -> Result<(), NpmError> {
        let listing = self.verified_listing_with_any_key(name, version).await?;
        let is_from_here = tarball.starts_with(&format!("{}/", self.url));
        let is_listed = (tarball, integrity) == (&*listing.dist.tarball, &*listing.dist.integrity);
        (is_from_here && is_listed)
            .then_some(())
            .ok_or_else(|| NpmError::Signature(name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_version_that_needs_another_node_isnt_taken() {
        let runs = |engines: Value| {
            let its = json!({"engines": engines});
            let its: VersionInfo = serde_json::from_value(its).unwrap();
            its.runs_on("24.24.0")
        };
        for fits in [
            json!(null),
            json!([]),
            json!({}),
            json!({"node": "*"}),
            json!({"node": ">=22.19.0"}),
            json!({"node": ">= 22 < 25"}),
            json!({"node": "^20.19.0 || >=22.12"}),
            json!({"node": "24.x"}),
            json!({"node": "24"}),
            json!({"node": ">=v22.19.0"}),
            json!({"node": "20.0.0 - 24.99.0"}),
            json!({"node": "24.24.0"}),
            json!({"node": "whatever you have"}),
        ] {
            assert!(runs(fits.clone()), "{fits}");
        }
        for another in [
            "26",
            ">=26.0.0",
            ">= v26",
            "^22 || ^26",
            ">=20 <24",
            "24.20",
            "24.20.0",
            "20.0.0 - 22.0.0",
            "22.x",
        ] {
            assert!(!runs(json!({"node": another})), "{another}");
        }
    }
}
