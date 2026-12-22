use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

const OF_THE_FIRST_RELEASE: (&str, BuildNumber) = ("0.1.0", BuildNumber(1441));

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BuildNumber(u32);

impl BuildNumber {
    pub const fn new(number: u32) -> Self {
        Self(number)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    pub fn own() -> Self {
        let own = env!("MEH_BUILD");
        own.parse()
            .unwrap_or_else(|()| panic!("{own} isn't a build number"))
    }

    pub fn of(version: &str) -> Option<Self> {
        let version = version.trim();
        let (first, its) = OF_THE_FIRST_RELEASE;
        if version == first {
            return Some(its);
        }
        let (_, build) = version.split_once("-dev.")?;
        let build = build.split_once('+').map_or(build, |(build, _)| build);
        build.parse().ok()
    }
}

impl FromStr for BuildNumber {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        super::number(text).map(Self)
    }
}

impl fmt::Display for BuildNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_of_before_numbers_still_has_one() {
        let of = |version| BuildNumber::of(version).map(|it| it.0);
        assert_eq!(of("0.1.0"), Some(1441));
        assert_eq!(of("0.1.1-dev.1501+68e4c8b.changed"), Some(1501));
        for unknown in ["0.1.1", "", "0.1.1-dev.", "0.1.1-dev.x", "+1501"] {
            assert_eq!(of(unknown), None, "{unknown}");
        }
        assert!(BuildNumber::own() > BuildNumber(1441));
    }

    #[test]
    fn builds_are_compared_as_numbers() {
        let number = |text: &str| text.parse::<BuildNumber>().unwrap();
        assert!(number("999") < number("1000"));
        for wrong in ["", "+1", "-1", "1.0", "x"] {
            assert!(wrong.parse::<BuildNumber>().is_err(), "{wrong}");
        }
    }
}
