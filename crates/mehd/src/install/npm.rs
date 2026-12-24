mod packages;

pub use packages::{Npm, has_node_in, lacks_its_node, renews_node_in};

use super::{NODE, published::Rule};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::read::GzDecoder;
use meh_link::{
    api::agents::AgentFile,
    release::{FetchError, Version, downloads, fetch, is_signed},
};
use meh_proto::extension::NpmPackage;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    time::Duration,
};

const REGISTRY: &str = "https://registry.npmjs.org";
const LARGEST: usize = 32 * 1024 * 1024;
const LARGEST_UNPACKED: u64 = 512 * 1024 * 1024;
const LONGEST: Duration = Duration::from_secs(60);
pub const KEY_NAME: &str = "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U";
const KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==";
pub const RETIRED_NAME: &str = "SHA256:jl3bwswu80PjjokCgh0o2w5c2U4LhQAE57gj9cz1kzA";
const RETIRED: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE1Olb3zMAFFxXKHiIkQO5cJ3Yhl5i6UPp+IhuteBJbuHcA5UogKo0EWtlWwW6KSaKoTNEYL7JlCQiVnkhBktUgg==";

#[derive(Debug, thiserror::Error)]
pub enum NpmError {
    #[error(transparent)]
    Fetch(#[from] FetchError),
    #[error("{0} isn't signed with npm's key, so it wasn't used")]
    Signature(String),
    #[error("npm didn't say what {0} is")]
    Unreadable(String),
    #[error("couldn't ask npm about {0}")]
    Unreachable(String),
}

pub struct Lists(BTreeMap<String, Whole>);

impl Lists {
    fn has(
        &self,
        of: &NpmPackage,
        version: Version,
        shipped: &str,
        rule: &Rule,
    ) -> Option<Version> {
        let list = self.0.get(&of.name)?;
        let name = of.at(&version.to_string());
        let its = list.versions.get(&name);
        its.filter(|its| !its.is_deprecated() && its.runs_on(NODE))?;
        let published = list.time.get(&name).and_then(Value::as_str);
        rule.takes(&version.to_string(), shipped, published)
    }

    pub fn newest(&self, packages: &[NpmPackage], shipped: &str, rule: &Rule) -> Option<Version> {
        let first = packages.first()?;
        let all = self.0.get(&first.name)?.versions.keys();
        let all = all.filter_map(|name| first.version_in(name)?.parse().ok());
        let is_everywhere = |version: &Version| {
            let mut all = packages.iter();
            all.all(|of| self.has(of, *version, shipped, rule).is_some())
        };
        all.filter(is_everywhere).max()
    }
}

#[derive(Debug, Deserialize)]
struct Whole {
    name: String,
    versions: BTreeMap<String, OneOfThem>,
    time: BTreeMap<String, Value>,
}

fn as_cargo_says_it(range: &str) -> String {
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
struct OneOfThem {
    #[serde(default)]
    deprecated: Value,
    #[serde(default)]
    engines: Value,
}

impl OneOfThem {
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
            let range = semver::VersionReq::parse(&as_cargo_says_it(all));
            range.map_or(true, |range| range.matches(&node))
        })
    }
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
    fn sum(&self, key: &str) -> Sum<'_> {
        let mut signatures = self.signatures.iter();
        let its = signatures.find(|its| its.keyid == key);
        Sum {
            integrity: &self.integrity,
            signature: its.map(|its| its.sig.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Registry {
    pub at: String,
    pub key: String,
    pub retired: String,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            at: REGISTRY.to_owned(),
            key: KEY.to_owned(),
            retired: RETIRED.to_owned(),
        }
    }
}

impl Registry {
    async fn said(&self, name: &str, version: &str) -> Result<Listing, NpmError> {
        let path = name.replace('/', "%2f");
        let text = fetch(&format!("{}/{path}/{version}", self.at)).await?;
        let listing = serde_json::from_slice::<Listing>(&text);
        listing
            .ok()
            .filter(|listing| listing.name == name)
            .ok_or_else(|| NpmError::Unreadable(name.to_owned()))
    }

    async fn listing(&self, name: &str, version: &str) -> Result<Listing, NpmError> {
        let listing = self.said(name, version).await?;
        let sum = listing.dist.sum(KEY_NAME);
        self.vouches(&self.key, name, &listing.version, &sum)?;
        Ok(listing)
    }

    async fn listing_of_any_age(&self, name: &str, version: &str) -> Result<Listing, NpmError> {
        let listing = self.said(name, version).await?;
        let now = self.vouches(&self.key, name, version, &listing.dist.sum(KEY_NAME));
        now.or_else(|_| {
            self.vouches(
                &self.retired,
                name,
                version,
                &listing.dist.sum(RETIRED_NAME),
            )
        })?;
        Ok(listing)
    }

    fn vouches(&self, key: &str, name: &str, version: &str, sum: &Sum) -> Result<(), NpmError> {
        let signed = format!("{name}@{version}:{}", sum.integrity);
        let bytes = sum.signature.and_then(|its| STANDARD.decode(its).ok());
        let is_npms = is_signed(signed.as_bytes(), &bytes.unwrap_or_default(), key);
        let is_hashed = sum.integrity.starts_with("sha512-");
        (is_npms && is_hashed)
            .then_some(())
            .ok_or_else(|| NpmError::Signature(name.to_owned()))
    }

    pub fn made(
        &self,
        of: &NpmPackage,
        version: Version,
        file: &AgentFile,
    ) -> Result<(), NpmError> {
        let sum = Sum {
            integrity: &file.sum,
            signature: file.signature.as_deref(),
        };
        self.vouches(&self.key, &of.name, &of.at(&version.to_string()), &sum)
    }

    pub async fn newest(&self, all: &[NpmPackage]) -> Result<Option<Version>, NpmError> {
        let names: BTreeSet<_> = all.iter().map(|of| &*of.name).collect();
        let mut newest = None;
        for name in names {
            let listing = self.listing(name, "latest").await?;
            let version: Result<Version, ()> = listing.version.parse();
            let version = version.map_err(|()| NpmError::Unreadable(listing.name))?;
            newest = Some(newest.map_or(version, |its: Version| its.min(version)));
        }
        Ok(newest)
    }

    async fn whole(&self, name: &str) -> Result<Whole, NpmError> {
        let unreachable = |_| NpmError::Unreachable(name.to_owned());
        let unreadable = || NpmError::Unreadable(name.to_owned());
        let url = format!("{}/{}", self.at, name.replace('/', "%2f"));
        let http = downloads(&url).timeout(LONGEST).build();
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
            if bytes.len() > LARGEST {
                return Err(unreadable());
            }
        }
        let read = move || match is_packed {
            true => serde_json::from_reader(std::io::BufReader::new(
                GzDecoder::new(&*bytes).take(LARGEST_UNPACKED),
            )),
            false => serde_json::from_slice(&bytes),
        };
        let whole = meh_telemetry::blocking(read)
            .await
            .map_err(|_| unreadable())?;
        whole
            .ok()
            .filter(|its: &Whole| its.name == name)
            .ok_or_else(unreadable)
    }

    pub async fn lists(&self, all: &[NpmPackage]) -> Result<Lists, NpmError> {
        let mut lists = BTreeMap::new();
        for of in all {
            if !lists.contains_key(&of.name) {
                lists.insert(of.name.clone(), self.whole(&of.name).await?);
            }
        }
        Ok(Lists(lists))
    }

    pub async fn file(&self, of: &NpmPackage, version: Version) -> Result<AgentFile, NpmError> {
        let its = of.at(&version.to_string());
        let listing = self.listing(&of.name, &its).await?;
        if listing.version != its {
            return Err(NpmError::Unreadable(of.name.clone()));
        }
        let signature = listing.dist.sum(KEY_NAME).signature.map(str::to_owned);
        Ok(AgentFile {
            version: version.to_string(),
            url: listing.dist.tarball,
            sum: listing.dist.integrity,
            signature,
            program: None,
        })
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
            let its: OneOfThem = serde_json::from_value(its).unwrap();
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
