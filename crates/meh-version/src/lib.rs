mod build_number;
mod channel;
mod oldest;

pub use build_number::BuildNumber;
pub use channel::Channel;
pub use oldest::cant_run_here;

use std::{fmt, str::FromStr};

pub const VERSION: &str = env!("MEH_VERSION");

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
        let own = VERSION.parse();
        own.unwrap_or_else(|()| panic!("{VERSION} isn't a version"))
    }

    pub fn is_release(self) -> bool {
        self.stage == Stage::Release
    }

    pub fn four_numbers(self) -> [u32; 4] {
        let [major, minor, patch] = self.numbers;
        let build = match self.stage {
            Stage::Build(build) => build,
            Stage::Release => 0,
        };
        [major, minor, patch, build]
    }

    pub fn without_its_build(self) -> String {
        let [major, minor, patch] = self.numbers;
        let stage = if self.is_release() { "" } else { "-dev" };
        format!("{major}.{minor}.{patch}{stage}")
    }

    pub fn name(self) -> String {
        match self.stage {
            Stage::Release => self.to_string(),
            Stage::Build(build) => format!("build {build}"),
        }
    }

    pub fn title(self) -> String {
        match self.stage {
            Stage::Release => format!("Version {self}"),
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

pub fn title_and_build(version: &str, build: Option<BuildNumber>) -> String {
    let is_release = version.parse().is_ok_and(Version::is_release);
    match build.filter(|_| is_release) {
        Some(build) => format!("{} ({build})", title(version)),
        None => title(version),
    }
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

    #[test]
    fn every_build_between_two_releases_is_the_same_without_its_number() {
        let of = |version: &str| version.parse::<Version>().unwrap().without_its_build();
        assert_eq!(of("0.2.0"), "0.2.0");
        for build in ["0.2.1-dev.2011+2999217", "0.2.1-dev.2012+49f09ca.changed"] {
            assert_eq!(of(build), "0.2.1-dev");
        }
    }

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
        assert!(!one.is_release() && version("0.1.0").is_release());
    }

    #[test]
    fn people_read_a_build_by_its_number_and_a_release_by_its_version() {
        assert_eq!(name("0.1.0-dev.114+e3a62bd"), "build 114");
        assert_eq!(
            name_and_commit("0.1.0-dev.114+e3a62bd"),
            "build 114 (e3a62bd)"
        );
        assert_eq!(name_and_commit("0.4.2"), "0.4.2");
        assert_eq!(name("something else"), "something else");
        assert_eq!(version("0.4.2").title(), "Version 0.4.2");
        assert_eq!(title("0.1.0-dev.114+e3a62bd"), "Build 114");
        assert_eq!(title("something else"), "something else");
        let of_a_store = |version| title_and_build(version, Some(BuildNumber::new(1520)));
        assert_eq!(of_a_store("0.4.2"), "Version 0.4.2 (1520)");
        assert_eq!(of_a_store("0.4.2-dev.1520+e3a62bd"), "Build 1520");
        assert_eq!(title_and_build("0.4.2", None), "Version 0.4.2");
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
