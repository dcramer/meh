use super::{NewestAgent, endpoint::endpoint};
use crate::{
    build::{Build, PART, Running},
    pairing::Bytes,
    release::{Version, name as version_name},
};
use meh_proto::{id::DeviceId, profile::Harness};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateThere {
    pub release: String,
    pub build: Option<Running>,
    #[serde(rename = "update")]
    pub next: Option<NewVersion>,
    pub is_restarting: bool,
    pub is_proving: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub was_sent: bool,
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    pub rolled_back: Option<String>,
    #[serde(default)]
    pub failed_ms: Option<u64>,
    #[serde(default)]
    pub again_ms: Option<u64>,
}

impl NewVersion {
    pub fn went_wrong(&self) -> bool {
        self.rolled_back.is_some() || self.problem.is_some()
    }

    pub fn went_back(&self) -> bool {
        let was_never_tried = self.again_ms.is_some();
        self.rolled_back.is_some() || (self.was_sent && self.problem.is_some() && !was_never_tried)
    }

    pub fn is_given_up(&self) -> bool {
        self.was_sent && self.went_back()
    }

    pub fn went_back_from(&self, build: &Build) -> bool {
        self.went_back() && self.is(build)
    }

    pub fn brings(&self, build: &Build) -> bool {
        let couldnt_download = !self.was_sent
            && self.problem.is_some()
            && self.failed_ms.is_some()
            && self.again_ms.is_none();
        let is_newer = self.version.parse::<Version>().ok() > build.version();
        !self.went_back() && !couldnt_download && (is_newer || self.is(build))
    }

    fn is(&self, build: &Build) -> bool {
        match self.sum.is_empty() {
            true => self.version.parse::<Version>().ok() == build.version(),
            false => self.sum == build.sum,
        }
    }

    pub fn failed_at(&self) -> Option<u64> {
        self.went_wrong()
            .then(|| self.failed_ms.unwrap_or_default())
    }

    pub fn why_it_failed(&self) -> Option<String> {
        match &self.rolled_back {
            Some(did) => {
                let version = version_name(&self.version);
                Some(format!("{version} {did}, so meh rolled it back."))
            }
            None => self.problem.clone(),
        }
    }

    pub fn failure(&self, is_automatic: bool) -> Option<String> {
        let why = self.why_it_failed()?;
        let version = version_name(&self.version);
        let tries_again = is_automatic && !self.was_sent;
        Some(match (&self.rolled_back, self.is_given_up()) {
            (Some(_), _) if tries_again => format!("{why} It'll try again within a day."),
            (Some(_), _) => why,
            (None, true) => format!("{version} didn't work. {why}"),
            (None, false) if self.again_ms.is_some() && (tries_again || self.was_sent) => {
                format!("{version} is out. {why}. It'll try again within a day.")
            }
            (None, false) => format!("{version} is out. {why}"),
        })
    }
}

const MOST_BUILDS: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OfferBuilds {
    pub builds: Vec<Build>,
    #[serde(default)]
    pub asked_for: Option<DeviceId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
    pub wants: Vec<String>,
}

endpoint!(OfferBuilds: POST "/v2/builds" (), Admin => Offered {
    const MOST: usize = MOST_BUILDS;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GiveBuildPart {
    pub sum: String,
    pub at: u64,
    pub bytes: Bytes,
    #[serde(default)]
    pub packed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildTaken {
    pub at: u64,
}

endpoint!(GiveBuildPart: POST "/v2/builds/{sum}" (sum), Admin => BuildTaken {
    const MOST: usize = 2 * PART;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDevices {
    pub devices: Vec<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskedUpdate {
    pub version: String,
    pub now: bool,
    pub after: Option<DeviceId>,
    pub problem: Option<String>,
}

endpoint!(UpdateDevices: POST "/v2/updates" (), Admin => BTreeMap<DeviceId, AskedUpdate>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateItself {}

endpoint!(UpdateItself: POST "/v2/updates/own" (), Member => AskedUpdate);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookForRelease {}

endpoint!(LookForRelease: POST "/v2/updates/look" (), Admin => Option<String>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckAgent {
    pub agent: Harness,
}

endpoint!(CheckAgent: POST "/v2/agents/{agent}/check" (agent), Admin => NewestAgent);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAgent {
    pub agent: Harness,
}

endpoint!(UpdateAgent: POST "/v2/agents/{agent}/update" (agent), Admin => BTreeMap<DeviceId, String>);
