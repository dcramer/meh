use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ReceivedEvent {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub timestamp: String,
    pub data: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct EventOutcome {
    pub events: Vec<ReceivedEvent>,
    #[serde(skip_serializing_if = "is_zero")]
    pub omitted: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missed_since_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TakenOutcome {
    pub events: Vec<String>,
    #[serde(skip_serializing_if = "is_zero")]
    pub omitted: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missed_since_ms: Option<u64>,
}

impl EventOutcome {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn says_only_that_it_ended(&self) -> bool {
        self.ended.is_some() && self.taken() == TakenOutcome::default()
    }

    pub fn taken(&self) -> TakenOutcome {
        TakenOutcome {
            events: self.events.iter().map(|its| its.id.clone()).collect(),
            omitted: self.omitted,
            missed_since_ms: self.missed_since_ms,
        }
    }

    pub fn remove(&mut self, taken: &TakenOutcome) {
        self.events.retain(|its| !taken.events.contains(&its.id));
        self.omitted = self.omitted.saturating_sub(taken.omitted);
        if self.missed_since_ms == taken.missed_since_ms {
            self.missed_since_ms = None;
        }
    }
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}
