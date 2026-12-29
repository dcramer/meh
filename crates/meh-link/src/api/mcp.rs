use meh_proto::{
    extension::{API, SINCE_AGENTS},
    id::ThreadId,
};
use serde::{Deserialize, Serialize};

pub const PATH: &str = "/mcp";
const ORDERS: &str = "/link/orders";

const FIRST_API: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Links {
    pub asks_for_tools: bool,
    pub knows_extensions: u32,
    pub knows_mixed_choices: bool,
    pub asks_for_views: bool,
    pub knows_chats: bool,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            asks_for_tools: false,
            knows_extensions: FIRST_API,
            knows_mixed_choices: false,
            asks_for_views: false,
            knows_chats: false,
        }
    }
}

impl Links {
    pub const OURS: Self = Self {
        asks_for_tools: true,
        knows_extensions: API,
        knows_mixed_choices: true,
        asks_for_views: true,
        knows_chats: true,
    };

    pub fn stops_agents_itself(self) -> bool {
        self.knows_extensions >= SINCE_AGENTS
    }

    pub fn knows_providers(self) -> bool {
        self.knows_extensions >= SINCE_AGENTS
    }

    pub fn path(self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("both are only text");
        format!("{ORDERS}?{asked}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskConnector {
    pub thread: ThreadId,
    pub connector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elicitation: Option<meh_proto::id::QuestionId>,
}

impl AskConnector {
    pub fn path(&self) -> String {
        let asked = serde_urlencoded::to_string(self).expect("both are only text");
        format!("{PATH}?{asked}")
    }
}
