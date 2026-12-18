use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Concern {
    #[default]
    Joined,
    CopiedKey,
    Outdated,
    #[serde(other)]
    Unknown,
}

impl Concern {
    pub fn name(self) -> &'static str {
        match self {
            Self::Joined => "joined",
            Self::CopiedKey => "copied_key",
            Self::Outdated => "outdated",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspended {
    pub since_ms: u64,
    #[serde(default)]
    pub why: Option<Concern>,
}
