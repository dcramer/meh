use std::{fmt, str::FromStr};

pub const VERSION: &str = match option_env!("MEH_VERSION") {
    Some(version) => version,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev.0"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Build(u32),
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    numbers: [u32; 3],
    stage: Stage,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            numbers: [major, minor, patch],
            stage: Stage::Release,
        }
    }

    pub fn own() -> Self {
        VERSION.parse().unwrap_or(Self {
            numbers: [0; 3],
            stage: Stage::Build(0),
        })
    }

    pub fn is_local(self) -> bool {
        self.stage == Stage::Build(0)
    }

    pub fn four_numbers(self) -> [u32; 4] {
        let [major, minor, patch] = self.numbers;
        let build = match self.stage {
            Stage::Build(build) => build,
            Stage::Release => 0,
        };
        [major, minor, patch, build]
    }

    pub fn name(self) -> String {
        match self.stage {
            Stage::Release => self.to_string(),
            Stage::Build(0) => "local build".to_owned(),
            Stage::Build(build) => format!("build {build}"),
        }
    }

    pub fn title(self) -> String {
        match self.stage {
            Stage::Release => format!("Version {self}"),
            Stage::Build(0) => "Local build".to_owned(),
            Stage::Build(build) => format!("Build {build}"),
        }
    }
}

pub fn name(version: &str) -> String {
    let read = version.parse::<Version>();
    read.map_or_else(|()| version.to_owned(), Version::name)
}

pub fn title(version: &str) -> String {
    let read = version.parse::<Version>();
    read.map_or_else(|()| version.to_owned(), Version::title)
}

pub fn name_and_commit(version: &str) -> String {
    match version.split_once('+') {
        Some((_, commit)) => format!("{} ({commit})", name(version)),
        None => name(version),
    }
}

fn number(text: &str) -> Result<u32, ()> {
    let is_number = text.bytes().all(|b| b.is_ascii_digit());
    text.parse().ok().filter(|_| is_number).ok_or(())
}

impl FromStr for Version {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let text = text.trim();
        let (numbers, stage) = match text.split_once("-dev.") {
            Some((numbers, build)) => {
                let build = build.split_once('+').map_or(build, |(build, _)| build);
                (numbers, Stage::Build(number(build)?))
            }
            None => (text, Stage::Release),
        };
        let mut parts = numbers.split('.').map(number);
        let mut part = || parts.next().unwrap_or(Err(()));
        let numbers = [part()?, part()?, part()?];
        match parts.next() {
            Some(_) => Err(()),
            None => Ok(Self { numbers, stage }),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        match self.stage {
            Stage::Build(build) => write!(f, "-dev.{build}"),
            Stage::Release => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn builds_come_in_order_before_the_release_they_lead_to() {
        let in_order = [
            "0.0.9",
            "0.1.0-dev.0",
            "0.1.0-dev.9+fffffff",
            "0.1.0-dev.114+e3a62bd",
            "0.1.0",
            "0.1.1-dev.115+0000000",
            "0.1.1",
            "0.10.0",
        ];
        let versions = in_order.map(version);
        assert!(versions.is_sorted_by(|one, next| one < next));
    }

    #[test]
    fn the_commit_says_which_code_it_is_but_not_whats_newer() {
        let one = version("0.1.0-dev.114+e3a62bd");
        assert_eq!(one, version("0.1.0-dev.114+698edcc.changed"));
        assert_eq!(one.to_string(), "0.1.0-dev.114");
        assert_eq!(version(&one.to_string()), one);
        assert_eq!(one.four_numbers(), [0, 1, 0, 114]);
    }

    #[test]
    fn people_read_a_build_by_its_number_and_a_release_by_its_version() {
        assert_eq!(name("0.1.0-dev.114+e3a62bd"), "build 114");
        assert_eq!(
            name_and_commit("0.1.0-dev.114+e3a62bd"),
            "build 114 (e3a62bd)"
        );
        assert_eq!(name("0.1.0-dev.0"), "local build");
        assert_eq!(name_and_commit("0.4.2"), "0.4.2");
        assert_eq!(name("something else"), "something else");
        assert_eq!(version("0.4.2").title(), "Version 0.4.2");
        assert_eq!(title("0.1.0-dev.114+e3a62bd"), "Build 114");
        assert_eq!(title("something else"), "something else");
    }

    #[test]
    fn versions_are_only_versions() {
        assert_eq!(version("1.2.3\n").to_string(), "1.2.3");
        for wrong in [
            "",
            "1.2",
            "1.2.3.4",
            "../1.2.3",
            "1.2.3-beta",
            "1.2.3-dev",
            "1.2.3-dev.",
            "1.2.3-dev.x",
            "1.2.3-dev.+1",
            "1.2.3-dev.1/../..",
            "1.2.3+e3a62bd",
            "1..3",
            "+1.2.3",
            "v1.2.3",
        ] {
            assert!(wrong.parse::<Version>().is_err(), "{wrong}");
        }
        assert!(VERSION.parse::<Version>().is_ok(), "{VERSION}");
    }
}
