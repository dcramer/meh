mod needed;

pub use needed::{FoundPrograms, Needed, PROGRAMS, are_fine, lacking};

use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    Mac,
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
    use crate::extension::{
        Kept, Package, SERVERS, SINCE_PROGRAMS, ours_in, ready_tag, tags_which,
    };
    use serde_json::json;

    #[test]
    fn it_says_which_computer_it_needs() {
        let needs = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            ours_in(&manifest).map(|ours| ours.needs)
        };
        assert_eq!(needs(json!({"api": 1})), Ok(None));
        let mac = json!({"api": 1, "needs": "mac"});
        assert_eq!(needs(mac), Ok(Some(Needs::Mac)));
        assert!(Needs::Mac.fits("macos") && !Needs::Mac.fits("linux"));
        assert_eq!(
            (Needs::named("mac"), Needs::named("toaster")),
            (Some(Needs::Mac), None)
        );
        assert!(needs(json!({"api": 1, "needs": "toaster"})).is_err());
    }

    #[test]
    fn it_says_if_it_has_to_look_whether_it_works() {
        let checks = |its: Value| {
            let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
            ours_in(&manifest).unwrap().checks
        };
        assert!(checks(json!({"api": 1, "checks": true})));
        assert!(
            !checks(json!({"api": 1, "tags": ["ready"]})),
            "one from before"
        );
        assert_eq!(ready_tag("own:toy"), "toy:ready");
        assert_eq!(tags_which("toy:ready"), Some("toy"));
        assert_eq!((tags_which("toy:other"), tags_which("gpu")), (None, None));
    }

    #[test]
    fn one_that_says_which_programs_it_needs_is_checked_and_is_for_a_newer_meh() {
        let says = |api: u32, programs: Value| {
            let its = json!({"api": api, "checks": false, "programs": programs});
            let mut its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
            let server = json!({"mcpServers": {"toy": {"command": "node"}}}).to_string();
            its.files.insert(SERVERS.to_owned(), server.into());
            its
        };
        let is_checked = |its: &Package| ours_in(&its.manifest).unwrap().has_to_be_checked();
        let uv = |name: &str| json!([{"program": name, "from": "https://docs.astral.sh/uv/"}]);
        let needs_uv = says(SINCE_PROGRAMS, uv("uv"));
        assert_eq!(needs_uv.is_all_known(), Ok(()));
        assert!(is_checked(&needs_uv) && !is_checked(&says(SINCE_PROGRAMS, json!([]))));
        let why = says(SINCE_PROGRAMS - 1, uv("uv")).is_all_known();
        assert!(why.unwrap_err().contains(r#""api": 6"#));
        let why = says(SINCE_PROGRAMS, uv("/bin/uv")).is_all_known();
        assert!(why.unwrap_err().contains("names, not paths"));
        let kept = Kept::without_files(&needs_uv).with_files_of(&needs_uv);
        assert!(kept.as_known_to(SINCE_PROGRAMS).is_some());
        assert!(kept.as_known_to(SINCE_PROGRAMS - 1).is_none());
    }

    #[test]
    fn only_one_from_meh_runs_on_the_device_and_an_older_meh_doesnt_get_it() {
        let on_device = |api: u32| {
            let its = json!({"api": api, "on_device": true});
            Package::new(
                json!({"extensions": {"tools.meh": its}}).to_string(),
                "code",
            )
        };
        let its = on_device(4);
        assert!(its.is_all_known().is_ok() && its.runs_on_the_device());
        let why = its.can_be_yours().unwrap_err();
        assert!(why.contains("come with meh"), "{why}");
        let why = on_device(3).is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 4"#), "{why}");
        let kept = Kept::without_files(&its).with_files_of(&its);
        assert_eq!(kept.as_known_to(3), None);
        assert_eq!(kept.as_known_to(4).unwrap().package(), Some(its));
    }
}
