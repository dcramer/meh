pub use meh_link::agent_copy::{AgentCopy, AuthMethodCopy, Key, OwnPlan, shown};
use meh_proto::profile::{Account, Harness};
pub use meh_proto::profile::{BillingKind, OAuthFlow, OAuthSite};

pub struct SeenElsewhere {
    pub on: &'static str,
    pub page: &'static str,
    pub about: &'static str,
}

pub const CHATGPT: SeenElsewhere = SeenElsewhere {
    on: "ChatGPT",
    page: "https://chatgpt.com/settings/usage",
    about: "OpenAI doesn't say how much is left of a plan your gateway is signed in to.",
};

pub fn limits_seen_elsewhere(account: &Account) -> Option<&'static SeenElsewhere> {
    match account {
        Account::ChatGpt { .. } => Some(&CHATGPT),
        Account::Subscription { .. }
        | Account::ApiKey { .. }
        | Account::Provider { .. }
        | Account::AgentPlatform { .. }
        | Account::OnDevice { .. } => None,
    }
}

pub fn agent_icon(harness: Harness) -> String {
    format!("agent-{}", harness.slug())
}

pub fn models_by(maker: &str) -> &str {
    match maker {
        "anthropic" => "Claude",
        "openai" => "GPT",
        "google" => "Gemini",
        maker => maker,
    }
}
