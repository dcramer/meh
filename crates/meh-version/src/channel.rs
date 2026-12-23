use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[serde(rename = "production", alias = "stable")]
    Stable,
    Nightly,
    Dev,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Stable, Self::Nightly, Self::Dev];

    pub fn built_for() -> Self {
        let own = env!("MEH_BUILT_FOR");
        own.parse()
            .unwrap_or_else(|()| panic!("{own} isn't a channel"))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Nightly => "Nightly",
            Self::Dev => "Dev",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
            Self::Dev => "dev",
        }
    }
}

impl FromStr for Channel {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        match text {
            "stable" | "production" => Ok(Self::Stable),
            "nightly" => Ok(Self::Nightly),
            "dev" => Ok(Self::Dev),
            _ => Err(()),
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_is_still_written_as_0_2_0_reads_it() {
        assert_eq!(serde_json::to_value(Channel::Stable).unwrap(), "production");
        for name in ["stable", "production"] {
            assert_eq!(name.parse(), Ok(Channel::Stable));
            let read: Channel = serde_json::from_value(name.into()).unwrap();
            assert_eq!(read, Channel::Stable);
        }
        for channel in Channel::ALL {
            assert_eq!(channel.id().parse(), Ok(channel));
        }
    }
}
