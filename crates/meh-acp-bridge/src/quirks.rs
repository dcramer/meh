use crate::tool_calls::ToolNames;
use meh_acp::{McpToolParser, SteeringMode};
use meh_harness::Capabilities;
use meh_proto::content::Block;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Steering {
    #[default]
    None,
    Extension,
    ConcurrentPrompt,
}

impl From<SteeringMode> for Steering {
    fn from(mode: SteeringMode) -> Self {
        match mode {
            SteeringMode::None => Self::None,
            SteeringMode::SessionSteering => Self::Extension,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoadSession {
    #[default]
    Restores,
    TellsWhetherItsGone,
}

pub trait SteerReadPoint: Send + Sync {
    fn prompt_started(&mut self) {}
    fn prompt_ended(&mut self) {}
    fn steer_sent(&mut self, _is_first: bool) {}
    fn cleared(&mut self) {}
    fn observe(&mut self, _update: &Value) -> bool {
        false
    }
    fn is_reached(&self) -> bool {
        true
    }
    fn is_generating(&self) -> bool {
        false
    }
    fn is_mid_sentence(&self) -> bool {
        false
    }
}

struct ReadOnReply;

impl SteerReadPoint for ReadOnReply {}

pub trait SelfStartedTurns: Send + Sync {
    fn sees(&mut self, update: &Value, has_prompt: bool);
    fn starts_turn(&self, update: &Value) -> bool;
    fn works(&mut self, update: &Value);
    fn goes_on(&mut self);
    fn ended(&mut self);
    fn settles_after(&self) -> Option<Duration>;
    fn keeps_running(&self) -> bool;
}

pub type SpellPrompt = Box<dyn Fn(Vec<Block>) -> Vec<Block> + Send + Sync>;

pub struct Quirks {
    pub name: String,
    pub capabilities: Capabilities,
    pub steering: Steering,
    pub load_session: LoadSession,
    pub closes_sessions: bool,
    pub has_forms: bool,
    pub approves_tools: bool,
    pub checks_prompt_capabilities: bool,
    pub can_say_what_it_heard: bool,
    pub parse_pause_ms: Option<fn(&str) -> Option<u64>>,
    pub tools: ToolNames,
    pub spell_prompt: Option<SpellPrompt>,
    pub steer_read_point: Box<dyn SteerReadPoint>,
    pub self_started_turns: Option<Box<dyn SelfStartedTurns>>,
}

impl Quirks {
    pub fn new(name: impl Into<String>, parse_mcp_tool: McpToolParser) -> Self {
        Self {
            name: name.into(),
            capabilities: Capabilities {
                steer: false,
                steers_at_once: false,
                names_threads: true,
                says_when_blocked: true,
            },
            steering: Steering::None,
            load_session: LoadSession::Restores,
            closes_sessions: true,
            has_forms: false,
            approves_tools: true,
            checks_prompt_capabilities: true,
            can_say_what_it_heard: true,
            parse_pause_ms: None,
            tools: ToolNames {
                parse_mcp_tool,
                hidden_when_elicited: None,
                qualifies_mcp_tools: true,
                path_keys: &["Path", "path"],
            },
            spell_prompt: None,
            steer_read_point: Box::new(ReadOnReply),
            self_started_turns: None,
        }
    }
}
