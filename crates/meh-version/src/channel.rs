use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Production,
    Nightly,
    Dev,
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Production, Self::Nightly, Self::Dev];

    pub fn built_for() -> Self {
        let own = env!("MEH_BUILT_FOR");
        own.parse()
            .unwrap_or_else(|()| panic!("{own} isn't a channel"))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Production => "Production",
            Self::Nightly => "Nightly",
            Self::Dev => "Dev",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Nightly => "nightly",
            Self::Dev => "dev",
        }
    }
}

impl FromStr for Channel {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut all = Self::ALL.into_iter();
        all.find(|it| it.id() == text).ok_or(())
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}
