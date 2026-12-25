mod needed;

pub use needed::{FoundPrograms, Needed, PROGRAMS, lacking};

use super::Named;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Platform"))]
pub enum Needs {
    Mac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunsOn {
    Host,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Server"))]
pub struct AroundServer {
    pub platform: Option<Needs>,
    pub requires: Vec<Needed>,
    pub check: bool,
    pub screens: Option<Named>,
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub runs_on: Option<RunsOn>,
}

impl AroundServer {
    pub fn has_to_be_checked(&self) -> bool {
        self.check || !self.requires.is_empty()
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        needed::are_fine(&self.requires).map_err(|why| format!("requires: {why}"))
    }
}

impl Needs {
    pub fn named(name: &str) -> Option<Self> {
        serde_json::from_value(Value::from(name)).ok()
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Mac => "Needs a Mac",
        }
    }

    pub fn every(self) -> &'static str {
        match self {
            Self::Mac => "All Macs",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::Mac => "mac",
        }
    }

    pub fn fits(self, system: &str) -> bool {
        match self {
            Self::Mac => system == "macos",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension::{API, Kept, Package, SERVERS, ours_in, ready_tag, tags_which};
    use serde_json::json;

    fn package(server: &Value) -> Package {
        let its = json!({"api": API, "server": server});
        let mut its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
        let servers = json!({"mcpServers": {"toy": {"command": "node"}}}).to_string();
        its.files.insert(SERVERS.to_owned(), servers.into());
        its
    }

    fn said(server: &Value) -> Result<AroundServer, String> {
        ours_in(&package(server).manifest).map(|ours| ours.server)
    }

    #[test]
    fn it_says_which_computer_it_needs() {
        assert_eq!(said(&json!({})).unwrap().platform, None);
        let mac = said(&json!({"platform": "mac"})).unwrap();
        assert_eq!(mac.platform, Some(Needs::Mac));
        assert!(Needs::Mac.fits("macos") && !Needs::Mac.fits("linux"));
        assert_eq!(
            (Needs::named("mac"), Needs::named("toaster")),
            (Some(Needs::Mac), None)
        );
        assert!(said(&json!({"platform": "toaster"})).is_err());
    }

    #[test]
    fn it_says_if_it_has_to_look_whether_it_works() {
        let is_checked = |server: Value| said(&server).unwrap().has_to_be_checked();
        assert!(is_checked(json!({"check": true})) && !is_checked(json!({})));
        assert_eq!(ready_tag("own:toy"), "toy:ready");
        assert_eq!(tags_which("toy:ready"), Some("toy"));
        assert_eq!((tags_which("toy:other"), tags_which("gpu")), (None, None));
    }

    #[test]
    fn one_that_requires_a_program_is_checked() {
        let uv = |name: &str| json!({"requires": [{"program": name, "from": "https://docs.astral.sh/uv/"}]});
        assert_eq!(package(&uv("uv")).is_all_known(), Ok(()));
        assert!(said(&uv("uv")).unwrap().has_to_be_checked());
        let none = json!({"requires": []});
        assert!(!said(&none).unwrap().has_to_be_checked());
        let why = package(&uv("/bin/uv")).is_all_known().unwrap_err();
        assert!(why.contains("names, not paths"), "{why}");
    }

    #[test]
    fn only_one_from_meh_runs_on_the_host() {
        let its = package(&json!({"runs_on": "host"}));
        assert!(its.is_all_known().is_ok() && its.runs_on_the_device());
        assert!(!package(&json!({})).runs_on_the_device());
        let why = its.can_be_yours().unwrap_err();
        assert!(
            why.contains("server.runs_on") && why.contains("come with meh"),
            "{why}"
        );
        assert!(said(&json!({"runs_on": "moon"})).is_err());
        let kept = Kept::without_files(&its).with_files_of(&its);
        assert_eq!(kept.as_known_to(3), None);
    }
}
