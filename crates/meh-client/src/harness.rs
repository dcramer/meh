use meh_proto::profile::{Account, Harness};
pub use meh_proto::profile::{Ends, Site};

pub struct About {
    pub ways: &'static [Way],
    pub key: Key,
    pub site: &'static Site,
    pub accounts: Accounts,
    pub limits_elsewhere: &'static str,
    pub plan: &'static str,
    pub signs_in: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Subscription,
    Plan,
    Key,
    AgentPlatform,
}

impl By {
    pub fn of(account: &Account) -> Option<Self> {
        match account {
            Account::ApiKey { .. } => Some(Self::Key),
            Account::ChatGpt { .. } => Some(Self::Plan),
            Account::Subscription { .. } => Some(Self::Subscription),
            Account::AgentPlatform { .. } => Some(Self::AgentPlatform),
            Account::Provider { .. } | Account::OnDevice { .. } => None,
        }
    }
}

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

pub struct Way {
    pub by: By,
    pub name: &'static str,
    pub detail: &'static str,
}

pub struct Key {
    pub title: &'static str,
    pub starts: &'static str,
}

pub struct Accounts {
    pub plan_starts: &'static str,
    pub plan_of: &'static str,
    pub nameless: &'static str,
    pub signed_in_nameless: Option<&'static str>,
}

const BILLED: &str = "Billed per use";

const CLAUDE_CODE: About = About {
    ways: &[
        Way {
            by: By::Subscription,
            name: "Claude subscription",
            detail: "Pro, Max, Team or Enterprise",
        },
        Way {
            by: By::Key,
            name: "API key",
            detail: BILLED,
        },
    ],
    key: Key {
        title: "Add a Claude API key",
        starts: "sk-ant-…",
    },
    site: Harness::ClaudeCode.site(),
    accounts: Accounts {
        plan_starts: "Claude ",
        plan_of: "",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits_elsewhere: "Claude on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    plan: "Claude plan",
    signs_in: "Sign in to claude.ai on each device",
};

const CODEX: About = About {
    ways: &[
        Way {
            by: By::Plan,
            name: "ChatGPT plan",
            detail: "",
        },
        Way {
            by: By::Key,
            name: "API key",
            detail: BILLED,
        },
    ],
    key: Key {
        title: "Add an OpenAI API key",
        starts: "sk-…",
    },
    site: Harness::Codex.site(),
    accounts: Accounts {
        plan_starts: "",
        plan_of: "ChatGPT ",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits_elsewhere: "Codex on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    plan: "ChatGPT plan",
    signs_in: "Sign in to chatgpt.com",
};

const ANTIGRAVITY: About = About {
    ways: &[
        Way {
            by: By::Key,
            name: "Gemini API key",
            detail: BILLED,
        },
        Way {
            by: By::AgentPlatform,
            name: "Google Cloud project",
            detail: "Billed to the project",
        },
        Way {
            by: By::Subscription,
            name: "Google account",
            detail: "Free, Plus, Pro or Ultra",
        },
    ],
    key: Key {
        title: "Add a Gemini API key",
        starts: "AIza…",
    },
    site: Harness::Antigravity.site(),
    accounts: Accounts {
        plan_starts: "",
        plan_of: "",
        nameless: "Google account",
        signed_in_nameless: Some("Signed in with Google"),
    },
    limits_elsewhere: "Antigravity on other devices uses the same limits, and shows up here after this profile's next reply.",
    plan: "Google plan or Google Cloud",
    signs_in: "Sign in to google.com on each device",
};

pub fn agent_icon(harness: Harness) -> String {
    format!("agent-{}", harness.slug())
}

pub fn about(of: Harness) -> &'static About {
    match of {
        Harness::ClaudeCode => &CLAUDE_CODE,
        Harness::Codex => &CODEX,
        Harness::Antigravity => &ANTIGRAVITY,
    }
}
