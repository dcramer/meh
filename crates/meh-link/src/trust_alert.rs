use serde::{Deserialize, Serialize};
use std::{convert::Infallible, fmt, str::FromStr};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TrustAlert {
    #[default]
    Joined,
    CopiedKey,
    Outdated,
    #[serde(other)]
    Unknown,
}

impl TrustAlert {
    pub fn name(self) -> &'static str {
        match self {
            Self::Joined => "joined",
            Self::CopiedKey => "copied_key",
            Self::Outdated => "outdated",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for TrustAlert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for TrustAlert {
    type Err = Infallible;

    fn from_str(name: &str) -> Result<Self, Infallible> {
        let known = [Self::Joined, Self::CopiedKey, Self::Outdated];
        let known = known.into_iter().find(|it| it.name() == name);
        Ok(known.unwrap_or(Self::Unknown))
    }
}

pub fn how_to_settle(apps: &[String], gateway: &str) -> String {
    let (gone, names) = match apps.len() {
        0 => {
            return format!("Connect it again with a link from meh setup code on {gateway}");
        }
        1 => ("If that's gone", "its name"),
        _ => ("If none of those is left", "each name"),
    };
    format!(
        "Review this alert in meh on {}. {gone}, run meh device remove with {names} on {gateway}, then reconnect this device with a link from meh setup code",
        apps.join(" or ")
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspended {
    pub since_ms: u64,
    #[serde(default)]
    pub why: Option<TrustAlert>,
}
