use crate::{
    pairing::Bytes,
    release::{Release, ReleaseError, Version, name},
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read as _, Write as _},
    path::Path,
};

pub const MOST_REPEATS: u32 = 3;
pub const KINDS: [&str; 4] = [
    "mehd-linux-x64",
    "mehd-linux-arm64",
    "mehd-darwin-x64",
    "mehd-darwin-arm64",
];
pub const PART: usize = 512 * 1024;
pub const MOST: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub file: String,
    pub sum: String,
    pub takes_any: bool,
    pub unpacks: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub file: String,
    pub version: String,
    pub sum: String,
    pub size: u64,
    #[serde(default)]
    pub proof: Option<Proof>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proof {
    pub release: String,
    pub signature: Bytes,
    pub notice: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Unfit {
    #[error("it's {0}, and this device needs {1}")]
    OtherKind(String, String),
    #[error("this device runs it already")]
    Same,
    #[error("it's older than what this device runs")]
    Older,
    #[error("{} is on offer, not {}", .offered.name(), name(.build))]
    NotOffered { offered: Version, build: String },
    #[error("this device only takes signed releases")]
    Unsigned,
    #[error("it doesn't say which version it is")]
    Unreadable,
    #[error("it's too big to be meh")]
    TooBig,
    #[error(transparent)]
    Release(#[from] ReleaseError),
}

impl Build {
    pub fn version(&self) -> Option<Version> {
        self.version.parse().ok()
    }

    pub fn fits(&self, running: &Running, own: Version) -> Result<Version, Unfit> {
        if self.file != running.file {
            return Err(Unfit::OtherKind(self.file.clone(), running.file.clone()));
        }
        if self.sum == running.sum {
            return Err(Unfit::Same);
        }
        if self.size > MOST {
            return Err(Unfit::TooBig);
        }
        let version = self.version().ok_or(Unfit::Unreadable)?;
        if version < own {
            return Err(Unfit::Older);
        }
        if running.takes_any {
            return Ok(version);
        }
        if self.proof.is_none() {
            return Err(Unfit::Unsigned);
        }
        match version == own {
            true => Err(Unfit::Same),
            false => Ok(version),
        }
    }

    pub fn is_released(&self, offered: Version, keys: &str) -> Result<(), Unfit> {
        let proof = self.proof.as_ref().ok_or(Unfit::Unsigned)?;
        let release = Release::read(proof.release.as_bytes(), &proof.signature.0, keys)?;
        let listed = release.listed(&self.file)?;
        let is_listed = listed.sum == self.sum && listed.size == self.size;
        if Some(release.version) != self.version() || !is_listed {
            return Err(Unfit::Unsigned);
        }
        if release.version != offered {
            return Err(Unfit::NotOffered {
                offered,
                build: self.version.clone(),
            });
        }
        Ok(())
    }
}

pub fn sum_of(program: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(program)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(hash)),
            read => hash.update(&buffer[..read]),
        }
    }
}

pub fn pack(part: &[u8]) -> io::Result<Vec<u8>> {
    const QUICK_AND_SMALL: u32 = 4;
    let mut packed = DeflateEncoder::new(vec![], Compression::new(QUICK_AND_SMALL));
    packed.write_all(part)?;
    packed.finish()
}

pub fn unpack(packed: &[u8]) -> io::Result<Vec<u8>> {
    unpack_at_most(packed, PART)
}

pub fn unpack_at_most(packed: &[u8], most: usize) -> io::Result<Vec<u8>> {
    let mut part = vec![];
    let read = DeflateDecoder::new(packed)
        .take(most as u64 + 1)
        .read_to_end(&mut part)?;
    match read > most {
        true => Err(io::Error::other("it's bigger than it can be")),
        false => Ok(part),
    }
}

pub fn hex(hash: Sha256) -> String {
    let bytes = hash.finalize();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::tests::Signer;

    fn build(version: &str, sum: &str, proof: Option<Proof>) -> Build {
        Build {
            file: "mehd-linux-x64".into(),
            version: version.into(),
            sum: sum.into(),
            size: 7,
            proof,
        }
    }

    fn running(takes_any: bool) -> Running {
        Running {
            file: "mehd-linux-x64".into(),
            sum: "own".into(),
            takes_any,
            unpacks: true,
        }
    }

    fn proof(signer: &Signer, release: &str) -> Proof {
        Proof {
            release: release.into(),
            signature: Bytes(signer.sign(release.as_bytes())),
            notice: String::new(),
        }
    }

    #[test]
    fn a_part_comes_out_as_it_went_in_and_never_bigger() {
        let part: Vec<u8> = (0..PART).map(|at| (at / 7) as u8).collect();
        let packed = pack(&part).unwrap();
        assert!(packed.len() * 4 < part.len(), "{}", packed.len());
        assert_eq!(unpack(&packed).unwrap(), part);
        assert!(unpack(&packed[..packed.len() / 2]).is_err());
        assert!(unpack(b"not packed").is_err());
        let bomb = pack(&vec![0; PART * 100]).unwrap();
        assert!(unpack(&bomb).is_err());
    }

    #[test]
    fn an_older_mehd_doesnt_say_it_unpacks() {
        let older: Running = serde_json::from_str(r#"{"file":"a","sum":"b"}"#).unwrap();
        assert!(!older.unpacks);
    }

    #[test]
    fn a_dev_build_takes_any_other_that_isnt_older() {
        let own: Version = "0.1.0-dev.141".parse().unwrap();
        let fits = |version: &str, sum: &str| build(version, sum, None).fits(&running(true), own);
        assert!(fits("0.1.0-dev.142+abc", "new").is_ok());
        assert!(fits("0.1.0-dev.141+abc.changed", "new").is_ok());
        assert!(fits("0.1.0", "new").is_ok(), "a release comes after it");
        assert!(matches!(fits("0.1.0-dev.142", "own"), Err(Unfit::Same)));
        assert!(matches!(fits("0.1.0-dev.140", "new"), Err(Unfit::Older)));
        assert!(matches!(fits("newest", "new"), Err(Unfit::Unreadable)));
        let elsewhere = Running {
            file: "mehd-darwin-arm64".into(),
            ..running(true)
        };
        let other = build("0.1.0", "new", None).fits(&elsewhere, own);
        assert!(matches!(other, Err(Unfit::OtherKind(..))));
    }

    #[test]
    fn a_release_only_takes_a_newer_one_that_comes_with_proof() {
        let own = Version::new(0, 4, 1);
        let signer = Signer::new();
        let some = || Some(proof(&signer, "mehd 0.4.2\n"));
        let fits = |version: &str, proof| build(version, "new", proof).fits(&running(false), own);
        assert!(fits("0.4.2", some()).is_ok());
        assert!(matches!(fits("0.4.2", None), Err(Unfit::Unsigned)));
        assert!(matches!(fits("0.4.1", some()), Err(Unfit::Same)));
        assert!(matches!(fits("0.4.0", some()), Err(Unfit::Older)));
    }

    #[test]
    fn proof_covers_one_file_of_one_version_thats_on_offer() {
        let (signer, other) = (Signer::new(), Signer::new());
        let (keys, offered) = (signer.public(), Version::new(0, 4, 2));
        let list = "mehd 0.4.2\nabc  mehd-linux-x64  7\ndef  mehd-linux-arm64  7\n";
        let good = proof(&signer, list);
        let released = |version: &str, sum: &str, proof: &Proof, offered| {
            build(version, sum, Some(proof.clone())).is_released(offered, &keys)
        };
        assert!(released("0.4.2", "abc", &good, offered).is_ok());
        assert!(released("0.4.2", "def", &good, offered).is_err());
        assert!(released("0.4.3", "abc", &good, offered).is_err());
        assert!(released("0.4.2", "abc", &proof(&other, list), offered).is_err());
        let withdrawn = released("0.4.2", "abc", &good, Version::new(0, 4, 1));
        assert!(matches!(withdrawn, Err(Unfit::NotOffered { .. })));
        assert!(
            build("0.4.2", "abc", None)
                .is_released(offered, &keys)
                .is_err()
        );
    }
}
