use crate::{
    build::{Build, Proof},
    pairing::Bytes,
    release::{BuildNumber, Channel, ReleaseError, Version, is_signed},
};
use meh_proto::system::System;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const LARGEST_LIST: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseKeys {
    pub release: &'static str,
    pub nightly: &'static str,
}

impl ReleaseKeys {
    pub const BUILT_IN: Option<Self> = match option_env!("MEH_RELEASE_KEYS") {
        Some(release) => Some(Self {
            release,
            nightly: match option_env!("MEH_NIGHTLY_KEYS") {
                Some(nightly) => nightly,
                None => "",
            },
        }),
        None => None,
    };

    pub const fn of_releases(release: &'static str) -> Self {
        Self {
            release,
            nightly: "",
        }
    }

    pub const fn release_only(self) -> Self {
        Self::of_releases(self.release)
    }

    pub fn have_nightlies(self) -> bool {
        !self.nightly.trim().is_empty()
    }

    fn who_signed(self, text: &[u8], signature: &[u8]) -> Option<Channel> {
        let has = |keys: &str| {
            let mut keys = keys.split_whitespace();
            keys.any(|key| is_signed(text, signature, key))
        };
        if has(self.release) {
            return Some(Channel::Stable);
        }
        has(self.nightly).then_some(Channel::Nightly)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseManifest {
    pub release: String,
    pub version: Version,
    pub number: BuildNumber,
    pub is_for: Channel,
    pub files: BTreeMap<String, ManifestEntry>,
    keys: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestEntry {
    pub sum: String,
    pub size: u64,
}

impl ReleaseManifest {
    pub fn read(text: &str) -> Result<Self, ReleaseError> {
        let mut lines = text.lines();
        let first = lines.next().and_then(|line| line.strip_prefix("mehd "));
        let release = first.ok_or(ReleaseError::Unreadable)?.trim().to_owned();
        let version = release.parse().map_err(|()| ReleaseError::Unreadable)?;
        let (mut files, mut keys) = (BTreeMap::new(), vec![]);
        let mut number = BuildNumber::of(&release);
        let mut is_for = Channel::Stable;
        for line in lines {
            let mut parts = line.split("  ");
            if let (Some(sum), Some(file), Some(size)) = (parts.next(), parts.next(), parts.next())
            {
                let size = size.parse().map_err(|_| ReleaseError::Unreadable)?;
                let sum = sum.to_owned();
                files.insert(file.to_owned(), ManifestEntry { sum, size });
                continue;
            }
            match line.split_once(' ') {
                Some(("build", its)) => number = its.parse().ok(),
                Some(("for", its)) => {
                    is_for = its.parse().map_err(|()| ReleaseError::Unreadable)?
                }
                Some(("key", its)) => keys.push(its.to_owned()),
                _ => {}
            }
        }
        Ok(Self {
            release,
            version,
            number: number.ok_or(ReleaseError::Unreadable)?,
            is_for,
            files,
            keys,
        })
    }

    pub fn signed(text: &[u8], signature: &[u8], keys: ReleaseKeys) -> Result<Self, ReleaseError> {
        let by = keys.who_signed(text, signature);
        let by = by.ok_or(ReleaseError::Signature)?;
        let text = std::str::from_utf8(text).map_err(|_| ReleaseError::Unreadable)?;
        let set = Self::read(text)?;
        match set.is_for == by {
            true => Ok(set),
            false => Err(ReleaseError::Signature),
        }
    }

    pub fn trusts_one_of(&self, keys: ReleaseKeys) -> bool {
        let mut release = keys.release.split_whitespace();
        release.any(|key| self.keys.iter().any(|its| its == key))
    }

    pub fn listed(&self, file: &str) -> Result<&ManifestEntry, ReleaseError> {
        let listed = self.files.get(file);
        listed.ok_or_else(|| ReleaseError::System(file.to_owned()))
    }

    pub fn sum_of(&self, file: &str) -> Option<&str> {
        self.files.get(file).map(|listed| listed.sum.as_str())
    }

    pub fn has(&self, build: &Build) -> bool {
        let listed = self.files.get(&build.file);
        listed.is_some_and(|its| its.sum == build.sum && its.size == build.size)
    }

    pub fn mehds(&self) -> impl Iterator<Item = &'static str> + '_ {
        let all = System::ALL.iter().map(|system| system.mehd());
        all.filter(|file| self.files.contains_key(*file))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedManifest {
    pub text: String,
    #[serde(default)]
    pub signature: Option<Bytes>,
    #[serde(default)]
    pub notice: String,
}

impl SignedManifest {
    pub fn own(text: String) -> Self {
        Self {
            text,
            signature: None,
            notice: String::new(),
        }
    }

    pub fn id(&self) -> String {
        crate::build::hex(Sha256::new_with_prefix(&self.text))
    }

    pub fn build(&self, set: &ReleaseManifest, file: &str, channel: Channel) -> Option<Build> {
        let ManifestEntry { sum, size } = set.files.get(file)?;
        Some(Build {
            file: file.to_owned(),
            version: set.release.clone(),
            number: Some(set.number),
            sum: sum.clone(),
            size: *size,
            proof: self.signature.clone().map(|signature| Proof {
                release: self.text.clone(),
                signature,
                notice: self.notice.clone(),
            }),
            channel: Some(channel),
            goes: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::Signer;

    const OWN: &str = "mehd 0.1.1-dev.1520+abcdef0.changed\nbuild 1520\ncommit abcdef\nfor dev\n\
                       key one\nkey two\naa  mehd-linux-x64  7\nbb  meh-mac-arm64.dmg  8\n";

    #[test]
    fn a_set_lists_all_that_belongs_to_one_build() {
        let set = ReleaseManifest::read(OWN).unwrap();
        assert_eq!(set.number, BuildNumber::new(1520));
        assert_eq!(set.is_for, Channel::Dev);
        assert_eq!(set.sum_of("mehd-linux-x64"), Some("aa"));
        assert_eq!(set.sum_of("mehd-darwin-x64"), None);
        assert_eq!(set.mehds().collect::<Vec<_>>(), ["mehd-linux-x64"]);
        assert!(set.trusts_one_of(ReleaseKeys::of_releases("three two")));
        assert!(!set.trusts_one_of(ReleaseKeys::of_releases("three")));
    }

    #[test]
    fn a_list_from_before_numbers_is_read_if_its_known() {
        let first = ReleaseManifest::read("mehd 0.1.0\naa  mehd-linux-x64  7\n").unwrap();
        assert_eq!(first.number, BuildNumber::new(1441));
        assert_eq!(first.is_for, Channel::Stable);
        for wrong in ["", "mehd 0.1.1\n", "meh 0.1.0\n", "mehd 0.1.0\nfor all\n"] {
            assert!(ReleaseManifest::read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn each_key_signs_for_its_own_channel_only() {
        let (release, nightly) = (Signer::new(), Signer::new());
        let keys = ReleaseKeys {
            release: release.public().leak(),
            nightly: nightly.public().leak(),
        };
        let read = |signer: &Signer, is_for: &str| {
            let text = format!("mehd 0.1.2-dev.1520\nfor {is_for}\n");
            ReleaseManifest::signed(text.as_bytes(), &signer.sign(text.as_bytes()), keys)
        };
        assert!(read(&release, "production").is_ok());
        assert!(read(&release, "stable").is_ok());
        assert!(read(&nightly, "nightly").is_ok());
        for (signer, is_for) in [
            (&nightly, "production"),
            (&nightly, "dev"),
            (&release, "nightly"),
            (&Signer::new(), "production"),
        ] {
            assert!(matches!(read(signer, is_for), Err(ReleaseError::Signature)));
        }
        let without = ReleaseKeys::of_releases(keys.release);
        assert!(!without.have_nightlies() && keys.have_nightlies());
    }
}
