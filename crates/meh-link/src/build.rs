use crate::{
    pairing::Bytes,
    release::{BuildNumber, Channel, ReleaseError, ReleaseKeys, Version, name},
    release_manifest::ReleaseManifest,
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read as _, Write as _},
    path::Path,
};

pub const MOST_REPEATS: u32 = 3;
pub const PART: usize = 512 * 1024;
pub const MOST: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub file: String,
    pub sum: String,
    pub unpacks: bool,
    pub follows_channels: bool,
    pub cant_be_replaced: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub file: String,
    pub version: String,
    #[serde(default)]
    pub number: Option<BuildNumber>,
    pub sum: String,
    pub size: u64,
    #[serde(default)]
    pub proof: Option<Proof>,
    #[serde(default)]
    pub channel: Option<Channel>,
    #[serde(default)]
    pub goes: bool,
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
    #[error("{} isn't on offer any more", name(.0))]
    NotOffered(String),
    #[error("this device only takes signed releases")]
    Unsigned,
    #[error("it's not from the channel your gateway is on")]
    OtherChannel,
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

    pub fn number(&self) -> Option<BuildNumber> {
        self.number.or_else(|| BuildNumber::of(&self.version))
    }

    pub fn fits(&self, running: &Running, own: BuildNumber) -> Result<(), Unfit> {
        if self.file != running.file {
            return Err(Unfit::OtherKind(self.file.clone(), running.file.clone()));
        }
        if self.sum == running.sum {
            return Err(Unfit::Same);
        }
        if self.size > MOST {
            return Err(Unfit::TooBig);
        }
        match self.number().ok_or(Unfit::Unreadable)? < own {
            true => Err(Unfit::Older),
            false => Ok(()),
        }
    }

    pub fn is_signed_for(
        &self,
        channel: Channel,
        keys: ReleaseKeys,
    ) -> Result<ReleaseManifest, Unfit> {
        let proof = self.proof.as_ref().ok_or(Unfit::Unsigned)?;
        let set = ReleaseManifest::signed(proof.release.as_bytes(), &proof.signature.0, keys)?;
        if set.version != self.version().ok_or(Unfit::Unreadable)? || !set.has(self) {
            return Err(Unfit::Unsigned);
        }
        match (channel, set.is_for) {
            (Channel::Stable, Channel::Stable)
            | (Channel::Nightly, Channel::Stable | Channel::Nightly) => Ok(set),
            _ => Err(Unfit::OtherChannel),
        }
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
    use meh_testing::Signer;

    fn build(version: &str, sum: &str, proof: Option<Proof>) -> Build {
        Build {
            file: "mehd-linux-x64".into(),
            version: version.into(),
            number: None,
            sum: sum.into(),
            size: 7,
            proof,
            channel: None,
            goes: false,
        }
    }

    fn running() -> Running {
        Running {
            file: "mehd-linux-x64".into(),
            sum: "own".into(),
            unpacks: true,
            follows_channels: true,
            cant_be_replaced: false,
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
    fn an_older_mehd_says_less_of_a_build() {
        let older: Running = serde_json::from_str(r#"{"file":"a","sum":"b"}"#).unwrap();
        assert!(!older.unpacks);
        let sent = r#"{"file":"a","version":"0.1.0-dev.7","sum":"b","size":1}"#;
        let sent: Build = serde_json::from_str(sent).unwrap();
        assert_eq!(sent.number(), Some(BuildNumber::new(7)));
        assert!(!sent.goes && sent.channel.is_none());
    }

    #[test]
    fn a_build_fits_unless_its_number_is_lower() {
        let own = BuildNumber::new(141);
        let fits = |version: &str, sum: &str| build(version, sum, None).fits(&running(), own);
        assert!(fits("0.1.0-dev.142+abc", "new").is_ok());
        assert!(fits("0.0.9-dev.141+abc.changed", "new").is_ok());
        assert!(matches!(fits("0.1.0-dev.142", "own"), Err(Unfit::Same)));
        assert!(matches!(fits("9.1.0-dev.140", "new"), Err(Unfit::Older)));
        assert!(matches!(fits("0.4.0", "new"), Err(Unfit::Unreadable)));
        let release = Build {
            number: Some(BuildNumber::new(141)),
            ..build("0.4.0", "new", None)
        };
        assert!(release.fits(&running(), own).is_ok());
        let elsewhere = Running {
            file: "mehd-darwin-arm64".into(),
            ..running()
        };
        let other = release.fits(&elsewhere, own);
        assert!(matches!(other, Err(Unfit::OtherKind(..))));
    }

    #[test]
    fn proof_covers_one_file_of_one_version_for_its_channel() {
        let (release, nightly, other) = (Signer::new(), Signer::new(), Signer::new());
        let keys = ReleaseKeys {
            release: release.public().leak(),
            nightly: nightly.public().leak(),
        };
        let list = |is_for| {
            format!(
                "mehd 0.4.2\nbuild 9\nfor {is_for}\nabc  mehd-linux-x64  7\ndef  mehd-linux-arm64  7\n"
            )
        };
        let signed = |version: &str, sum: &str, by: &Signer, is_for, channel| {
            let proof = proof(by, &list(is_for));
            build(version, sum, Some(proof)).is_signed_for(channel, keys)
        };
        use Channel::{Dev, Nightly, Stable};
        assert!(signed("0.4.2", "abc", &release, "production", Stable).is_ok());
        assert!(signed("0.4.2", "abc", &release, "production", Nightly).is_ok());
        assert!(signed("0.4.2", "abc", &nightly, "nightly", Nightly).is_ok());
        for channel in [Stable, Dev] {
            let refused = signed("0.4.2", "abc", &nightly, "nightly", channel);
            assert!(matches!(refused, Err(Unfit::OtherChannel)));
        }
        assert!(signed("0.4.2", "def", &release, "production", Stable).is_err());
        assert!(signed("0.4.3", "abc", &release, "production", Stable).is_err());
        assert!(signed("0.4.2", "abc", &other, "production", Stable).is_err());
        let unsigned = build("0.4.2", "abc", None).is_signed_for(Stable, keys);
        assert!(matches!(unsigned, Err(Unfit::Unsigned)));
    }
}
