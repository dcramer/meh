use super::Harness;
use crate::extension::{Agent, ours_in};
use std::sync::LazyLock;

const IN_CLAUDE: &str = include_str!("../../../../extensions/claude/plugin.json");
const IN_CODEX: &str = include_str!("../../../../extensions/codex/plugin.json");
const IN_ANTIGRAVITY: &str = include_str!("../../../../extensions/antigravity/plugin.json");

static CLAUDE: LazyLock<Agent> = LazyLock::new(|| agent_in(IN_CLAUDE));
static CODEX: LazyLock<Agent> = LazyLock::new(|| agent_in(IN_CODEX));
static ANTIGRAVITY: LazyLock<Agent> = LazyLock::new(|| agent_in(IN_ANTIGRAVITY));

fn agent_in(manifest: &str) -> Agent {
    let ours = ours_in(manifest).expect("its manifest is packed in");
    ours.agent.expect("it brings an agent")
}

impl Harness {
    pub fn built_in_manifest(self) -> Option<&'static str> {
        match self {
            Self::ClaudeCode => Some(IN_CLAUDE),
            Self::Codex => Some(IN_CODEX),
            Self::Antigravity => Some(IN_ANTIGRAVITY),
            Self::Added(_) => None,
        }
    }
}

impl Agent {
    pub fn built_in(of: Harness) -> Option<&'static Self> {
        match of {
            Harness::ClaudeCode => Some(&CLAUDE),
            Harness::Codex => Some(&CODEX),
            Harness::Antigravity => Some(&ANTIGRAVITY),
            Harness::Added(_) => None,
        }
    }
}
