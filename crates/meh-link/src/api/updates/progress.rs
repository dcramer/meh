use crate::{api::Index, shared::SkillOrigin};
use meh_proto::{id::DeviceId, profile::Harness};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpdateTarget {
    Device {
        device: DeviceId,
    },
    Extension {
        extension: String,
    },
    Agent {
        agent: Harness,
        on: DeviceId,
    },
    Skills {
        #[serde(rename = "repository")]
        from: SkillOrigin,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Stage {
    Waits,
    Going,
    Checking,
    Done,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateProgress {
    pub of: UpdateTarget,
    pub is: Stage,
    pub version: Option<String>,
    pub installs: bool,
}

impl Stage {
    pub fn goes_on(&self) -> bool {
        matches!(self, Self::Waits | Self::Going | Self::Checking)
    }
}

impl Index {
    pub fn has_updated(&self, of: &UpdateTarget) -> bool {
        let mut rows = self.underway.iter();
        rows.any(|row| row.of == *of && row.is == Stage::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_newer_gateway_updates_doesnt_hide_the_rest() {
        let said = json!([
            {"of": {"kind": "theme", "theme": "x"}, "is": {"stage": "going"}},
            {"of": {"kind": "extension", "extension": "x"}, "is": {"stage": "resting", "until": 4}},
            {"of": {"kind": "extension", "extension": "x"}, "is": {"stage": "going", "percent": 4}},
        ]);
        let said: Vec<UpdateProgress> = serde_json::from_value(said).unwrap();
        let x = || UpdateTarget::Extension {
            extension: "x".into(),
        };
        assert_eq!(said[0].of, UpdateTarget::Unknown);
        assert_eq!((&said[1].of, &said[1].is), (&x(), &Stage::Unknown));
        assert_eq!((&said[2].of, &said[2].is), (&x(), &Stage::Going));
        assert_eq!(said[2].version, None, "an older gateway doesn't say");
        assert!(!said[2].installs);
    }
}
