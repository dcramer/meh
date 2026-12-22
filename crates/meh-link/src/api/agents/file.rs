use meh_proto::profile::Harness;
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/link/agents";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskForAgent {
    pub harness: Harness,
    pub system: String,
    pub oldest: String,
}

impl AskForAgent {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("all of it is only text");
        format!("{PATH}?{asked}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentFile {
    pub version: String,
    pub url: String,
    pub sum: String,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}
