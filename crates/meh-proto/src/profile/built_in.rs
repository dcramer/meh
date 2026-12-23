use super::Harness;
use crate::extension::{Agent, ours_in};
use std::sync::LazyLock;

static CLAUDE: LazyLock<Agent> =
    LazyLock::new(|| agent_in(include_str!("../../../../extensions/claude/plugin.json")));
static CODEX: LazyLock<Agent> =
    LazyLock::new(|| agent_in(include_str!("../../../../extensions/codex/plugin.json")));
static ANTIGRAVITY: LazyLock<Agent> = LazyLock::new(|| {
    agent_in(include_str!(
        "../../../../extensions/antigravity/plugin.json"
    ))
});

fn agent_in(manifest: &str) -> Agent {
    let ours = ours_in(manifest).expect("its manifest is packed in");
    ours.agent.expect("it brings an agent")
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
