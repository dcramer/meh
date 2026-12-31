pub use meh_harness::AdditionalAccountKind;
use meh_harness::Native;
use meh_proto::profile::Harness;

#[cfg(not(feature = "acp-v2"))]
use {
    meh_antigravity::AGENT as ANTIGRAVITY, meh_claude::AGENT as CLAUDE, meh_codex::AGENT as CODEX,
};
#[cfg(feature = "acp-v2")]
use {
    meh_antigravity_acp::AGENT as ANTIGRAVITY, meh_claude_acp::AGENT as CLAUDE,
    meh_codex_acp::AGENT as CODEX,
};

pub const NATIVE_AGENTS: [Native; 3] = [CLAUDE, CODEX, ANTIGRAVITY];

pub fn native_agent(of: Harness) -> Option<&'static Native> {
    NATIVE_AGENTS.iter().find(|agent| agent.of == of)
}

pub fn uses_adapter(of: Harness) -> bool {
    native_agent(of).is_none()
}

pub fn agent_accepting(kind: AdditionalAccountKind) -> Harness {
    let accepts = |agent: &&Native| (agent.on_device)().additional_account() == Some(kind);
    let agent = NATIVE_AGENTS.iter().find(accepts);
    agent.expect("each of these is for one harness").of
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_additional_account_kind_belongs_to_one_agent() {
        let chatgpt = agent_accepting(AdditionalAccountKind::ChatGptPlan);
        assert_eq!(chatgpt, Harness::Codex);
        let cloud = agent_accepting(AdditionalAccountKind::CloudProject);
        assert_eq!(cloud, Harness::Antigravity);
    }

    #[test]
    fn each_agent_that_comes_with_meh_runs_in_mehd() {
        assert_eq!(NATIVE_AGENTS.map(|agent| agent.of), Harness::IN_MEH);
    }
}
