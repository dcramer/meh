use super::{Account, Harness};
use crate::{compat_serde::lenient_de, extension::Agent};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingKind {
    Subscription,
    Plan,
    Key,
    #[serde(rename = "cloud")]
    AgentPlatform,
}

impl BillingKind {
    pub fn of(account: &Account) -> Option<Self> {
        match account {
            Account::ApiKey { .. } => Some(Self::Key),
            Account::ChatGpt { .. } => Some(Self::Plan),
            Account::Subscription { .. } => Some(Self::Subscription),
            Account::AgentPlatform { .. } => Some(Self::AgentPlatform),
            Account::Provider { .. } | Account::OnDevice { .. } => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Subscription => "subscription",
            Self::Plan => "plan",
            Self::Key => "key",
            Self::AgentPlatform => "cloud",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxAuth {
    ThroughMeh,
    SignsInApart,
    CantRun,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSite {
    pub name: String,
    pub hosts: Vec<String>,
    pub ends: OAuthFlow,
    pub refuses_with: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthFlow {
    WithACodeToPaste { asked_for_with: String },
    WithACodeToEnterThere,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Way {
    pub(crate) name: String,
    pub(crate) is_on_a_plan: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthMethods {
    #[serde(deserialize_with = "lenient_de::if_known")]
    pub site: Option<OAuthSite>,
    #[serde(deserialize_with = "lenient_de::those_known")]
    pub signs_in_with: Vec<BillingKind>,
    pub(crate) takes_its_makers_key: bool,
    pub(crate) gets_keys_through_meh: bool,
    pub(crate) signs_in_apart: bool,
    pub(crate) set_up_there: BTreeMap<String, Way>,
}

impl Default for AuthMethods {
    fn default() -> Self {
        Self {
            site: None,
            signs_in_with: vec![],
            takes_its_makers_key: false,
            gets_keys_through_meh: true,
            signs_in_apart: false,
            set_up_there: BTreeMap::new(),
        }
    }
}

impl AuthMethods {
    pub fn as_built(of: Harness) -> Option<Self> {
        Agent::built_in(of).map(Agent::ways_it_says)
    }

    pub fn has_its_own_sign_in(&self) -> bool {
        !self.signs_in_with.is_empty()
    }

    pub fn takes_only_keys(&self) -> bool {
        self.site.is_none() && !self.has_its_own_sign_in() && self.set_up_there.is_empty()
    }

    pub fn takes(&self, account: &Account) -> bool {
        match account {
            Account::Provider { .. } => true,
            Account::ApiKey { .. } => self.takes_its_makers_key,
            Account::Subscription { .. } => self.site.is_some(),
            Account::ChatGpt { .. } => self.signs_in_with.contains(&BillingKind::Plan),
            Account::AgentPlatform { .. } => {
                self.signs_in_with.contains(&BillingKind::AgentPlatform)
            }
            Account::OnDevice { .. } => !self.set_up_there.is_empty(),
        }
    }

    pub fn in_a_sandbox(&self, account: &Account) -> SandboxAuth {
        match account {
            _ if !self.takes(account) => SandboxAuth::CantRun,
            Account::ApiKey { .. } | Account::Provider { .. } | Account::ChatGpt { .. }
                if self.gets_keys_through_meh =>
            {
                SandboxAuth::ThroughMeh
            }
            Account::Subscription { .. } if self.signs_in_apart => SandboxAuth::SignsInApart,
            Account::ApiKey { .. }
            | Account::Provider { .. }
            | Account::ChatGpt { .. }
            | Account::Subscription { .. }
            | Account::AgentPlatform { .. }
            | Account::OnDevice { .. } => SandboxAuth::CantRun,
        }
    }

    pub fn name_of(&self, way: &str) -> String {
        let known = self.set_up_there.get(way);
        known.map_or_else(|| format!("{way} on the device"), |its| its.name.clone())
    }

    pub fn pays_per_use(&self, account: &Account) -> bool {
        match account {
            Account::ApiKey { .. } | Account::Provider { .. } | Account::AgentPlatform { .. } => {
                true
            }
            Account::OnDevice { way } => {
                let known = self.set_up_there.get(way);
                !known.is_some_and(|its| its.is_on_a_plan)
            }
            Account::Subscription { .. } | Account::ChatGpt { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plans_token_is_the_only_way_on_a_device_that_isnt_billed() {
        let claude = AuthMethods::as_built(Harness::ClaudeCode).unwrap();
        let is_billed = |way: &str| claude.pays_per_use(&Account::on_device(way));
        assert!(is_billed("ANTHROPIC_API_KEY"));
        assert!(is_billed("bedrock"));
        assert!(!is_billed("CLAUDE_CODE_OAUTH_TOKEN"));
    }

    #[test]
    fn a_way_to_pay_has_its_name_or_its_variables() {
        let said = |of, way: &str| AuthMethods::as_built(of).unwrap().name_of(way);
        let claude = |way: &str| said(Harness::ClaudeCode, way);
        assert_eq!(claude("bedrock"), "Amazon Bedrock");
        assert_eq!(said(Harness::Codex, "apiKey"), "Codex's own API key");
        for variable in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
            assert_eq!(claude(variable), format!("{variable} on the device"));
        }
    }

    #[test]
    fn an_agent_that_says_nothing_only_takes_keys_of_providers() {
        let none = AuthMethods::default();
        let provider = Account::Provider {
            key: crate::id::KeyId::made_at(1),
            provider: "acme".to_owned(),
            ends: "1234".to_owned(),
            account: None,
        };
        assert!(none.takes(&provider));
        assert_eq!(none.in_a_sandbox(&provider), SandboxAuth::ThroughMeh);
        for account in [Account::key("sk-1234"), Account::on_device("bedrock")] {
            assert!(!none.takes(&account), "{account:?}");
            assert_eq!(none.in_a_sandbox(&account), SandboxAuth::CantRun);
        }
    }
}
