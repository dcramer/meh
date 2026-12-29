pub mod bridge;
pub mod config_options;
pub mod declarative;
pub mod protocol;
pub mod translator;

pub use bridge::{AccountContext, AcpAdapter, BridgeError, SpawnedAgent, SteeringMode};
pub use declarative::{DeclarativeAdapter, DeclarativeConfig, ensure_seed_files};
pub use protocol::{
    AgentCapabilities, AuthMethod, ClientCapabilities, PromptCapabilities, SIGN_IN_NEEDED,
    UnsupportedBlock,
};
pub use translator::{
    McpToolParser, Translator, TranslatorConfig, default_mcp_tool_parser, static_mcp_tool_parser,
};
