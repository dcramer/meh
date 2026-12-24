mod state;
mod underway;

pub use state::{Act, Again, Blocked, Failing, Percent, UpdateState, Updates, Updating};
pub use underway::{Of, Stage, Underway};

use super::{NewestAgent, endpoint::endpoint};
use crate::{
    build::{Build, PART, Running},
    pairing::Bytes,
    release::{BuildNumber, Channel, Version},
    set::{LARGEST_LIST, Set},
    shared::{
        State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{id::DeviceId, profile::Harness};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateThere {
    pub release: String,
    pub number: Option<BuildNumber>,
    pub build: Option<Running>,
    #[serde(rename = "update")]
    pub next: Option<NewVersion>,
    pub is_restarting: bool,
    pub is_proving: bool,
}

impl UpdateThere {
    pub fn number(&self) -> Option<BuildNumber> {
        self.number.or_else(|| BuildNumber::of(&self.release))
    }

    pub fn runs(&self, set: &Set) -> bool {
        let running = self.build.as_ref();
        running.is_some_and(|it| set.sum_of(&it.file) == Some(it.sum.as_str()))
    }

    pub fn has_settled_on(&self, set: &Set) -> bool {
        self.runs(set) && !self.is_proving
    }

    pub fn is_installing(&self) -> bool {
        self.next.as_ref().is_some_and(|new| !new.went_wrong())
    }

    pub fn only_takes_releases(&self) -> bool {
        let follows = |build: &Running| build.follows_channels;
        let is_release = self
            .release
            .parse::<Version>()
            .is_ok_and(Version::is_release);
        is_release && !self.build.as_ref().is_some_and(follows)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    pub rolled_back: Option<String>,
    #[serde(default)]
    pub failed_ms: Option<u64>,
    #[serde(default)]
    pub again_ms: Option<u64>,
    #[serde(default)]
    pub never_ran: bool,
}

impl NewVersion {
    pub fn went_wrong(&self) -> bool {
        self.rolled_back.is_some() || self.problem.is_some()
    }

    pub fn has_stopped(&self) -> bool {
        self.rolled_back.is_some() || (self.problem.is_some() && self.again_ms.is_none())
    }

    pub fn went_back(&self) -> bool {
        self.has_stopped() && !self.never_ran
    }

    pub fn is_given_up(&self) -> bool {
        let version = self.version.parse::<Version>();
        self.went_back() && !version.is_ok_and(Version::is_release)
    }

    pub fn went_back_from(&self, build: &Build) -> bool {
        self.went_back() && self.is(build)
    }

    pub fn brings(&self, build: &Build) -> bool {
        !self.has_stopped() && self.is(build)
    }

    fn is(&self, build: &Build) -> bool {
        match self.sum.is_empty() {
            true => without_commit(&self.version) == without_commit(&build.version),
            false => self.sum == build.sum,
        }
    }
}

fn without_commit(version: &str) -> &str {
    version
        .split_once('+')
        .map_or(version, |(version, _)| version)
}

const MOST_BUILDS: usize = 256 * 1024 + 2 * LARGEST_LIST;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OfferBuilds {
    pub builds: Vec<Build>,
    #[serde(default)]
    pub set: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
    pub wants: Vec<String>,
}

endpoint!(OfferBuilds: POST "/v2/builds" (), Install => Offered {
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

endpoint!(GiveBuildPart: POST "/v2/builds/{sum}" (sum), Install => BuildTaken {
    const MOST: usize = 2 * PART;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetBuildsToJoin {}

endpoint!(GetBuildsToJoin: GET "/v2/builds" (), Install => Option<Vec<Build>>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetBuildPart {
    pub sum: String,
    pub at: u64,
}

endpoint!(GetBuildPart: GET "/v2/builds/{sum}" (sum), Install => Option<Bytes>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseChannel {
    pub channel: Channel,
}

endpoint!(UseChannel: POST "/v2/updates/channel" (), App => ());

impl Setting for UseChannel {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if self.channel == Channel::Dev {
            let why = "installing a build of your own is what picks Dev. Run: mise install-meh";
            return Err(CantSet::because(why));
        }
        state.channel = Some(self.channel);
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        format!("switched updates to {}", self.channel.name())
    }
}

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

endpoint!(CheckAgent: POST "/v2/agents/{agent}/check" (agent), Manage => NewestAgent);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckForUpdates {}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoundUpdates {
    pub release: Option<String>,
    pub release_trouble: Option<String>,
    pub agents: BTreeMap<String, NewestAgent>,
    pub skills: BTreeMap<String, FoundSkills>,
    pub commands: BTreeMap<String, String>,
    pub extensions_trouble: Option<String>,
    pub is_still_looking: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoundSkills {
    pub is_newer: bool,
    pub trouble: Option<String>,
}

endpoint!(CheckForUpdates: POST "/v2/updates/check" (), Admin => FoundUpdates);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAgents {
    pub on: BTreeMap<Harness, Vec<DeviceId>>,
}

endpoint!(UpdateAgents: POST "/v2/agents/update" (), Manage => Vec<AgentNotAsked>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNotAsked {
    pub agent: Harness,
    pub device: DeviceId,
    pub why: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAgent {
    pub agent: Harness,
}

endpoint!(UpdateAgent: POST "/v2/agents/{agent}/update" (agent), Manage => BTreeMap<DeviceId, String>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCommand {
    pub command: String,
}

endpoint!(UpdateCommand: POST "/v2/commands/{command}/update" (command), Admin => ());
