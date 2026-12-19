use serde::{Deserialize, Serialize};
use std::{convert::Infallible, fmt, str::FromStr};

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

impl fmt::Display for Concern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Concern {
    type Err = Infallible;

    fn from_str(name: &str) -> Result<Self, Infallible> {
        let known = [Self::Joined, Self::CopiedKey, Self::Outdated];
        let known = known.into_iter().find(|it| it.name() == name);
        Ok(known.unwrap_or(Self::Unknown))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspended {
    pub since_ms: u64,
    #[serde(default)]
    pub why: Option<Concern>,
}
