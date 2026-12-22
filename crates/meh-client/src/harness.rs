use meh_proto::profile::{Account, Harness};
pub use meh_proto::profile::{Ends, Site};

pub struct About {
    pub ways: &'static [Way],
    pub key: Option<Key>,
    pub site: Option<&'static Site>,
    pub accounts: Accounts,
    pub limits_elsewhere: &'static str,
    pub own_plan: Option<OwnPlan>,
}

pub struct OwnPlan {
    pub name: &'static str,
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
    pub from: &'static str,
    pub starts: &'static str,
}

pub struct Accounts {
    pub plan_starts: &'static str,
    pub plan_of: &'static str,
    pub nameless: &'static str,
    pub signed_in_nameless: Option<&'static str>,
}

const CLAUDE_CODE: About = About {
    ways: &[Way {
        by: By::Subscription,
        name: "Claude",
        detail: "Pro, Max, Team or Enterprise",
    }],
    key: Some(Key {
        from: "Anthropic",
        starts: "sk-ant-…",
    }),
    site: Harness::ClaudeCode.site(),
    accounts: Accounts {
        plan_starts: "Claude ",
        plan_of: "",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits_elsewhere: "Claude on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    own_plan: Some(OwnPlan {
        name: "Claude plan",
        signs_in: "Sign in to claude.ai on each device",
    }),
};

const CODEX: About = About {
    ways: &[Way {
        by: By::Plan,
        name: "ChatGPT",
        detail: "Plus, Pro, Business or Enterprise",
    }],
    key: Some(Key {
        from: "OpenAI",
        starts: "sk-…",
    }),
    site: Harness::Codex.site(),
    accounts: Accounts {
        plan_starts: "",
        plan_of: "ChatGPT ",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits_elsewhere: "Codex on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    own_plan: Some(OwnPlan {
        name: "ChatGPT plan",
        signs_in: "Sign in to chatgpt.com",
    }),
};

const ANTIGRAVITY: About = About {
    ways: &[
        Way {
            by: By::Subscription,
            name: "Google",
            detail: "Free, Plus, Pro or Ultra",
        },
        Way {
            by: By::AgentPlatform,
            name: "Google Cloud",
            detail: "Billed to a project",
        },
    ],
    key: Some(Key {
        from: "Gemini",
        starts: "AIza…",
    }),
    site: Harness::Antigravity.site(),
    accounts: Accounts {
        plan_starts: "",
        plan_of: "",
        nameless: "Google account",
        signed_in_nameless: Some("Signed in with Google"),
    },
    limits_elsewhere: "Antigravity on other devices uses the same limits, and shows up here after this profile's next reply.",
    own_plan: Some(OwnPlan {
        name: "Google plan or Google Cloud",
        signs_in: "Sign in to google.com on each device",
    }),
};

const ADDED: About = About {
    ways: &[],
    key: None,
    site: None,
    accounts: Accounts {
        plan_starts: "",
        plan_of: "",
        nameless: "",
        signed_in_nameless: None,
    },
    limits_elsewhere: "",
    own_plan: None,
};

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

pub fn about(of: Harness) -> &'static About {
    match of {
        Harness::ClaudeCode => &CLAUDE_CODE,
        Harness::Codex => &CODEX,
        Harness::Antigravity => &ANTIGRAVITY,
        Harness::Added(_) => &ADDED,
    }
}
