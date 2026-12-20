use super::Percent;
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Of {
    Device {
        device: DeviceId,
    },
    Agent {
        agent: String,
    },
    Extension {
        extension: String,
    },
    Skills {
        repository: String,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Stage {
    Waits,
    Going {
        #[serde(default)]
        percent: Option<Percent>,
    },
    Checking,
    Done,
    Failed {
        #[serde(default)]
        why: String,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Underway {
    pub of: Of,
    pub is: Stage,
}

impl Stage {
    pub fn goes_on(&self) -> bool {
        matches!(self, Self::Waits | Self::Going { .. } | Self::Checking)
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
            {"of": {"kind": "agent", "agent": "Codex"}, "is": {"stage": "resting", "until": 4}},
            {"of": {"kind": "agent", "agent": "Codex"}, "is": {"stage": "going"}},
        ]);
        let said: Vec<Underway> = serde_json::from_value(said).unwrap();
        let codex = || Of::Agent {
            agent: "Codex".into(),
        };
        assert_eq!(said[0].of, Of::Unknown);
        assert_eq!((&said[1].of, &said[1].is), (&codex(), &Stage::Unknown));
        let going = Stage::Going { percent: None };
        assert_eq!((&said[2].of, &said[2].is), (&codex(), &going));
    }
}
