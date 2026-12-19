use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/mcp";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Links {
    pub asks_for_tools: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskConnector {
    pub thread: ThreadId,
    pub connector: String,
}

impl AskConnector {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("both are only text");
        format!("{PATH}?{asked}")
    }
}
