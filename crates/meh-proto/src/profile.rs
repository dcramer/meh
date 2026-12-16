//! What an agent says about the account it's signed in with.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    ClaudeCode,
    Codex,
}

impl Harness {
    pub const ALL: [Self; 2] = [Self::ClaudeCode, Self::Codex];

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    /// Whose models it runs on, as OpenTelemetry writes it.
    pub fn provider(self) -> &'static str {
        match self {
            Self::ClaudeCode => "anthropic",
            Self::Codex => "openai",
        }
    }
}

/// Together with the agent, this is a profile's identity (PF1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Account {
    Subscription {
        email: Option<String>,
        plan: Option<String>,
    },
    /// Known by its last characters, because a key doesn't say whose it is (M5).
    ApiKey {
        #[serde(default)]
        organization: Option<String>,
        #[serde(default)]
        ends: String,
    },
    /// A ChatGPT plan that meh itself may use. The gateway holds the sign-in, so it works
    /// on every computer. `id` is OpenAI's name for that permission.
    ChatGpt { id: String, email: Option<String> },
}

/// A model as the agent describes it. meh keeps no list of its own (MS1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub description: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
}

impl Account {
    /// A key found in an agent's own settings, which says nothing about itself.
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

    /// Whether the gateway holds it for every computer. Otherwise each signs in by itself.
    pub fn is_shared(&self) -> bool {
        !matches!(self, Self::Subscription { .. })
    }

    /// Whether two reports are about the same account. Plans and organization names
    /// change; an address and a key don't.
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Subscription { email: Some(a), .. },
                Self::Subscription { email: Some(b), .. },
            ) => a.eq_ignore_ascii_case(b),
            (Self::ApiKey { ends: a, .. }, Self::ApiKey { ends: b, .. }) => a == b && !a.is_empty(),
            // One person can have several workspaces, so an address isn't enough.
            (Self::ChatGpt { id: a, .. }, Self::ChatGpt { id: b, .. }) => a == b,
            (Self::ApiKey { .. }, _) | (_, Self::ApiKey { .. }) => false,
            _ => self == other,
        }
    }
}

impl Model {
    /// Keep the effort if this model has it, otherwise use the model's own (MS3).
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
        };
        assert_eq!(model.effort(Some("high")).as_deref(), Some("high"));
        assert_eq!(model.effort(Some("max")).as_deref(), Some("low"));
        (model.efforts, model.default_effort) = (vec![], None);
        assert_eq!(model.effort(Some("high")), None);
    }
}
