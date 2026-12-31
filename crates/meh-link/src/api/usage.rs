use super::endpoint::endpoint;
use meh_proto::{
    event::{ModelChoice, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ThreadId},
    quota::Reading,
    thread::{ThreadTarget, TurnPause},
    usage_totals::UsageTotals,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct TurnUsed {
    #[serde(default)]
    pub number: u64,
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub seq: u64,
    #[serde(flatten)]
    pub target: ThreadTarget,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub began_ms: u64,
    pub ended_ms: u64,
    pub end: Ended,
    pub usage: UsageTotals,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_itself: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rests: Vec<TurnPause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did: Option<Did>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Made>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Did {
    pub messages: u64,
    pub steps: u64,
    pub failed: u64,
    pub compacted: u64,
    pub asked: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was_blocked: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Made {
    pub commits: u64,
    pub added: u64,
    pub removed: u64,
}

impl TurnUsed {
    pub fn by_model(&self) -> Vec<(Option<&str>, Usage)> {
        if self.usage.by_model.is_empty() || !self.usage.knows_the_models() {
            return vec![(None, self.usage.all)];
        }
        let models = self.usage.by_model.iter();
        models
            .map(|(model, usage)| (Some(model.as_str()), *usage))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, strum::Display)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Ended {
    Finished,
    Interrupted,
    Failed,
}

impl From<&TurnEnd> for Ended {
    fn from(end: &TurnEnd) -> Self {
        match end {
            TurnEnd::Finished => Self::Finished,
            TurnEnd::Interrupted => Self::Interrupted,
            TurnEnd::Failed { .. } => Self::Failed,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageKept {
    pub used: Vec<Used>,
    pub devices: BTreeSet<DeviceId>,
    pub readings: BTreeMap<ProfileId, Vec<Reading>>,
    pub titles: BTreeMap<ThreadId, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Used {
    pub since_ms: u64,
    pub thread: ThreadId,
    #[serde(flatten)]
    pub target: ThreadTarget,
    pub profile: ProfileId,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priced_tokens: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadUsed {
    pub turns: Vec<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns_priced_tokens: Option<Vec<u64>>,
    pub below: Vec<Below>,
    pub by_profile: BTreeMap<ProfileId, Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_profile_priced_tokens: Option<BTreeMap<ProfileId, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priced_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub time: Vec<Stretch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpentOn {
    Work,
    You,
    #[serde(other)]
    Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stretch {
    pub spent: SpentOn,
    pub from_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Below {
    pub thread: ThreadId,
    #[serde(default)]
    pub title: Option<String>,
    pub usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priced_tokens: Option<u64>,
}

pub const MOST_PERIODS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Periods(Vec<u64>);

impl Periods {
    pub fn starting(starts: Vec<u64>) -> Result<Self, &'static str> {
        let is_in_order = starts.is_sorted_by(|one, next| one < next);
        match starts.len() {
            1..=MOST_PERIODS if is_in_order => Ok(Self(starts)),
            1..=MOST_PERIODS | 0 => Err("since needs the start of each period, in order"),
            _ => Err("since has too many periods"),
        }
    }

    pub fn starts(&self) -> &[u64] {
        &self.0
    }

    pub fn first(&self) -> u64 {
        self.0[0]
    }
}

impl TryFrom<String> for Periods {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let starts = text.split(',').map(str::parse).collect::<Result<_, _>>();
        Self::starting(starts.map_err(|_| "since is a list of times, with commas")?)
    }
}

impl From<Periods> for String {
    fn from(periods: Periods) -> Self {
        let starts: Vec<_> = periods.0.iter().map(u64::to_string).collect();
        starts.join(",")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetUsage {
    pub since: Periods,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
}

endpoint!(GetUsage: GET "/v2/usage" (), Read => UsageKept);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetThreadUsage {
    pub thread: ThreadId,
}

endpoint!(GetThreadUsage: GET "/v2/threads/{thread}/usage" (thread), Read => ThreadUsed);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_are_in_order_and_not_too_many() {
        let read = |text: &str| Periods::try_from(text.to_owned());
        let three = read("1,20,300").unwrap();
        assert_eq!((three.first(), three.starts()), (1, &[1, 20, 300][..]));
        assert_eq!(String::from(three), "1,20,300");
        for text in ["", ",", "1,", "x", "-1", "2,1", "1,1"] {
            assert!(read(text).is_err(), "{text}");
        }
        assert!(Periods::starting(vec![]).is_err());
        let most = MOST_PERIODS as u64;
        assert!(Periods::starting((0..most).collect()).is_ok());
        assert!(Periods::starting((0..=most).collect()).is_err());
    }
}
