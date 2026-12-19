use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
}

struct Named {
    name: &'static str,
    short: &'static str,
    slug: &'static str,
    provider: &'static str,
}

const CLAUDE_CODE: Named = Named {
    name: "Claude Code",
    short: "Claude",
    slug: "claude",
    provider: "anthropic",
};

const CODEX: Named = Named {
    name: "Codex",
    short: "Codex",
    slug: "codex",
    provider: "openai",
};

const ANTIGRAVITY: Named = Named {
    name: "Antigravity",
    short: "Antigravity",
    slug: "antigravity",
    provider: "gcp.gen_ai",
};

impl Harness {
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

    fn named(self) -> &'static Named {
        match self {
            Self::ClaudeCode => &CLAUDE_CODE,
            Self::Codex => &CODEX,
            Self::Antigravity => &ANTIGRAVITY,
        }
    }

    pub fn name(self) -> &'static str {
        self.named().name
    }

    pub fn short_name(self) -> &'static str {
        self.named().short
    }

    pub fn slug(self) -> &'static str {
        self.named().slug
    }

    pub fn provider(self) -> &'static str {
        self.named().provider
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Account {
    Subscription {
        email: Option<String>,
        plan: Option<String>,
    },
    ApiKey {
        #[serde(default)]
        organization: Option<String>,
        #[serde(default)]
        ends: String,
    },
    ChatGpt {
        id: String,
        email: Option<String>,
    },
    AgentPlatform {
        project: String,
        location: String,
    },
    OnDevice {
        way: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub description: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
    #[serde(default)]
    pub is_older: bool,
}

impl Account {
    pub const PLAN_TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

    pub fn on_device(way: &str) -> Self {
        Self::OnDevice {
            way: way.to_owned(),
        }
    }

    pub fn way_name(way: &str) -> String {
        let name = match way {
            "bedrock" => "Amazon Bedrock",
            "vertex" => "Google Cloud",
            "foundry" => "Microsoft Foundry",
            "anthropicAws" => "Claude Platform on AWS",
            "gateway" => "your organization's gateway",
            "/login managed key" => "Anthropic Console",
            "apiKey" => "Codex's own API key",
            variable => return format!("{variable} on the device"),
        };
        name.to_owned()
    }

    pub fn pays_per_use(&self) -> bool {
        match self {
            Self::ApiKey { .. } | Self::AgentPlatform { .. } => true,
            Self::OnDevice { way } => way != Self::PLAN_TOKEN,
            Self::Subscription { .. } | Self::ChatGpt { .. } => false,
        }
    }

    pub fn unknown_key() -> Self {
        Self::ApiKey {
            organization: None,
            ends: String::new(),
        }
    }

    pub fn key(key: &str) -> Self {
        let ends = key
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Self::ApiKey {
            organization: None,
            ends,
        }
    }

    pub fn is_shared(&self) -> bool {
        matches!(self, Self::ApiKey { .. } | Self::ChatGpt { .. })
    }

    pub fn is_signed_in_on_each_device(&self) -> bool {
        matches!(self, Self::Subscription { .. })
    }

    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Subscription { email: Some(a), .. },
                Self::Subscription { email: Some(b), .. },
            ) => a.eq_ignore_ascii_case(b),
            (Self::Subscription { email: None, .. }, Self::Subscription { email: None, .. }) => {
                true
            }
            (Self::ApiKey { ends: a, .. }, Self::ApiKey { ends: b, .. }) => a == b && !a.is_empty(),
            (Self::ChatGpt { id: a, .. }, Self::ChatGpt { id: b, .. }) => a == b,
            (Self::ApiKey { .. }, _) | (_, Self::ApiKey { .. }) => false,
            _ => self == other,
        }
    }
}

impl Model {
    pub fn effort(&self, wanted: Option<&str>) -> Option<String> {
        wanted
            .filter(|w| self.efforts.iter().any(|e| e == w))
            .map(str::to_owned)
            .or_else(|| self.default_effort.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_match_by_address_or_by_the_end_of_the_key() {
        let person = |email: &str, plan: &str| Account::Subscription {
            email: Some(email.into()),
            plan: Some(plan.into()),
        };
        assert!(person("Dana@acme.dev", "pro").is(&person("dana@acme.dev", "max")));
        assert!(!person("dana@acme.dev", "pro").is(&person("sam@acme.dev", "pro")));
        assert!(Account::key("sk-ant-1234").is(&Account::key("sk-ant-1234")));
        assert!(!Account::key("sk-ant-1234").is(&Account::key("sk-ant-5678")));
        assert!(!Account::unknown_key().is(&Account::unknown_key()));
        let plan = |id: &str| Account::ChatGpt {
            id: id.into(),
            email: Some("dana@acme.dev".into()),
        };
        assert!(plan("oaiapp_1").is(&plan("oaiapp_1")));
        assert!(!plan("oaiapp_1").is(&plan("oaiapp_2")), "another workspace");
        assert!(!plan("oaiapp_1").is(&person("dana@acme.dev", "pro")));
        let nameless = |plan: &str| Account::Subscription {
            email: None,
            plan: Some(plan.into()),
        };
        assert!(nameless("pro").is(&nameless("ultra")), "a plan can change");
        assert!(!nameless("pro").is(&person("dana@acme.dev", "pro")));
        let cloud = |location: &str| Account::AgentPlatform {
            project: "acme-1".into(),
            location: location.into(),
        };
        assert!(cloud("global").is(&cloud("global")));
        assert!(!cloud("global").is(&cloud("us-central1")));
        assert!(!cloud("global").is_shared());
        let bedrock = Account::on_device("bedrock");
        assert!(bedrock.is(&Account::on_device("bedrock")));
        assert!(!bedrock.is(&Account::on_device("vertex")));
        assert!(!bedrock.is(&Account::unknown_key()));
        assert!(!bedrock.is_shared());
    }

    #[test]
    fn a_plans_token_is_the_only_way_on_a_device_that_isnt_billed() {
        assert!(Account::on_device("ANTHROPIC_API_KEY").pays_per_use());
        assert!(Account::on_device("bedrock").pays_per_use());
        assert!(!Account::on_device(Account::PLAN_TOKEN).pays_per_use());
    }

    #[test]
    fn effort_follows_the_model() {
        let mut model = Model {
            id: "m".into(),
            name: "M".into(),
            description: String::new(),
            efforts: vec!["low".into(), "high".into()],
            default_effort: Some("low".into()),
            is_default: false,
            is_older: false,
        };
        assert_eq!(model.effort(Some("high")).as_deref(), Some("high"));
        assert_eq!(model.effort(Some("max")).as_deref(), Some("low"));
        (model.efforts, model.default_effort) = (vec![], None);
        assert_eq!(model.effort(Some("high")), None);
    }
}
