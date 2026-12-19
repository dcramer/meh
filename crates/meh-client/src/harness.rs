use meh_proto::profile::{Account, Harness};

pub struct About {
    pub ways: &'static [Way],
    pub key: Key,
    pub site: Site,
    pub accounts: Accounts,
    pub limits: Limits,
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
            Account::OnDevice { .. } => None,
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

pub struct Site {
    pub name: &'static str,
    pub hosts: &'static [&'static str],
    pub ends: Ends,
    pub refuses_with: &'static [&'static str],
}

#[derive(Clone, Copy)]
pub enum Ends {
    WithACodeToPaste { asked_for_with: &'static str },
    WithACodeToEnterThere,
}

pub struct Accounts {
    pub plan_starts: &'static str,
    pub plan_of: &'static str,
    pub nameless: &'static str,
    pub signed_in_nameless: Option<&'static str>,
}

pub enum Limits {
    Reported { elsewhere: &'static str },
    OnlyOnceHit { about: &'static str },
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
    site: Site {
        name: "Claude",
        hosts: &["claude.ai", "claude.com", "platform.claude.com"],
        ends: Ends::WithACodeToPaste {
            asked_for_with: "Paste code",
        },
        refuses_with: &["Couldn't log in: "],
    },
    accounts: Accounts {
        plan_starts: "Claude ",
        plan_of: "",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits: Limits::Reported {
        elsewhere: "Claude on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    },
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
    site: Site {
        name: "ChatGPT",
        hosts: &["auth.openai.com"],
        ends: Ends::WithACodeToEnterThere,
        refuses_with: &["Error logging in"],
    },
    accounts: Accounts {
        plan_starts: "",
        plan_of: "ChatGPT ",
        nameless: "Subscription",
        signed_in_nameless: None,
    },
    limits: Limits::Reported {
        elsewhere: "Codex on the web and on other devices uses the same limits, and shows up here after this profile's next reply.",
    },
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
            detail: "Billed to the project, through gcloud",
        },
        Way {
            by: By::Subscription,
            name: "Google account",
            detail: "Google may suspend accounts used outside its own apps",
        },
    ],
    key: Key {
        title: "Add a Gemini API key",
        starts: "AIza…",
    },
    site: Site {
        name: "Google",
        hosts: &["accounts.google.com"],
        ends: Ends::WithACodeToPaste {
            asked_for_with: "paste the authorization code",
        },
        refuses_with: &[],
    },
    accounts: Accounts {
        plan_starts: "",
        plan_of: "",
        nameless: "Google account",
        signed_in_nameless: Some("Signed in with Google"),
    },
    limits: Limits::OnlyOnceHit {
        about: "Antigravity only tells you once you've hit a limit, and when it resets. Google has said that \
                using an account outside its own apps risks a suspension. An API key or Agent \
                Platform doesn't.",
    },
};

pub fn about(of: Harness) -> &'static About {
    match of {
        Harness::ClaudeCode => &CLAUDE_CODE,
        Harness::Codex => &CODEX,
        Harness::Antigravity => &ANTIGRAVITY,
    }
}
