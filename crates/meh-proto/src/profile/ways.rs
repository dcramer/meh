use super::{Account, Harness};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaidBy {
    Subscription,
    Plan,
    Key,
    AgentPlatform,
}

impl PaidBy {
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
pub enum InASandbox {
    ThroughMeh,
    SignsInApart,
    CantRun,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub name: String,
    pub hosts: Vec<String>,
    pub ends: Ends,
    pub refuses_with: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ends {
    WithACodeToPaste { asked_for_with: String },
    WithACodeToEnterThere,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Way {
    name: String,
    is_on_a_plan: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ways {
    pub site: Option<Site>,
    pub signs_in_with: Vec<PaidBy>,
    has_accounts_on_devices: bool,
    takes_its_makers_key: bool,
    gets_keys_through_meh: bool,
    signs_in_apart: bool,
    set_up_there: BTreeMap<String, Way>,
}

impl Default for Ways {
    fn default() -> Self {
        Self {
            site: None,
            signs_in_with: vec![],
            has_accounts_on_devices: false,
            takes_its_makers_key: false,
            gets_keys_through_meh: true,
            signs_in_apart: false,
            set_up_there: BTreeMap::new(),
        }
    }
}

fn all(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

fn there(ways: &[(&str, &str, bool)]) -> BTreeMap<String, Way> {
    let one = |&(id, name, is_on_a_plan): &(&str, &str, bool)| {
        let name = name.to_owned();
        (id.to_owned(), Way { name, is_on_a_plan })
    };
    ways.iter().map(one).collect()
}

fn paste(asked_for_with: &str) -> Ends {
    let asked_for_with = asked_for_with.to_owned();
    Ends::WithACodeToPaste { asked_for_with }
}

impl Ways {
    pub(crate) fn said(
        site: Option<Site>,
        signs_in_apart: bool,
        there: impl IntoIterator<Item = (String, String, bool)>,
    ) -> Self {
        let there = there.into_iter();
        let there = there.map(|(way, name, is_on_a_plan)| (way, Way { name, is_on_a_plan }));
        Self {
            signs_in_with: site.iter().map(|_| PaidBy::Subscription).collect(),
            has_accounts_on_devices: site.is_some(),
            set_up_there: there.collect(),
            signs_in_apart,
            site,
            ..Self::default()
        }
    }

    pub fn as_built(of: Harness) -> Option<Self> {
        let in_meh = Self {
            has_accounts_on_devices: true,
            takes_its_makers_key: true,
            ..Self::default()
        };
        Some(match of {
            Harness::ClaudeCode => Self {
                site: Some(Site {
                    name: "Claude".to_owned(),
                    hosts: all(&["claude.ai", "claude.com", "platform.claude.com"]),
                    ends: paste("Paste code"),
                    refuses_with: all(&["Couldn't log in: "]),
                }),
                signs_in_with: vec![PaidBy::Subscription],
                signs_in_apart: true,
                set_up_there: there(&[
                    ("CLAUDE_CODE_OAUTH_TOKEN", "", true),
                    ("bedrock", "Amazon Bedrock", false),
                    ("vertex", "Google Cloud", false),
                    ("foundry", "Microsoft Foundry", false),
                    ("anthropicAws", "Claude Platform on AWS", false),
                    ("gateway", "your organization's gateway", false),
                    ("/login managed key", "Anthropic Console", false),
                ]),
                ..in_meh
            },
            Harness::Codex => Self {
                site: Some(Site {
                    name: "ChatGPT".to_owned(),
                    hosts: all(&["auth.openai.com", "chatgpt.com"]),
                    ends: Ends::WithACodeToEnterThere,
                    refuses_with: all(&["Error logging in"]),
                }),
                signs_in_with: vec![PaidBy::Plan],
                set_up_there: there(&[("apiKey", "Codex's own API key", false)]),
                ..in_meh
            },
            Harness::Antigravity => Self {
                site: Some(Site {
                    name: "Google".to_owned(),
                    hosts: all(&["accounts.google.com"]),
                    ends: paste("paste the authorization code"),
                    refuses_with: vec![],
                }),
                signs_in_with: vec![PaidBy::Subscription, PaidBy::AgentPlatform],
                gets_keys_through_meh: false,
                ..in_meh
            },
            Harness::Added(_) => return None,
        })
    }

    pub fn has_its_own_sign_in(&self) -> bool {
        !self.signs_in_with.is_empty()
    }

    pub fn takes(&self, account: &Account) -> bool {
        match account {
            Account::Provider { .. } => true,
            Account::ApiKey { .. } => self.takes_its_makers_key,
            Account::Subscription { .. } => self.has_accounts_on_devices,
            Account::ChatGpt { .. } => self.signs_in_with.contains(&PaidBy::Plan),
            Account::AgentPlatform { .. } => self.signs_in_with.contains(&PaidBy::AgentPlatform),
            Account::OnDevice { .. } => !self.set_up_there.is_empty(),
        }
    }

    pub fn in_a_sandbox(&self, account: &Account) -> InASandbox {
        match account {
            _ if !self.takes(account) => InASandbox::CantRun,
            Account::ApiKey { .. } | Account::Provider { .. } | Account::ChatGpt { .. }
                if self.gets_keys_through_meh =>
            {
                InASandbox::ThroughMeh
            }
            Account::Subscription { .. } if self.signs_in_apart => InASandbox::SignsInApart,
            Account::ApiKey { .. }
            | Account::Provider { .. }
            | Account::ChatGpt { .. }
            | Account::Subscription { .. }
            | Account::AgentPlatform { .. }
            | Account::OnDevice { .. } => InASandbox::CantRun,
        }
    }

    pub fn name_of(&self, way: &str) -> String {
        let known = self.set_up_there.get(way);
        match known.filter(|its| !its.name.is_empty()) {
            Some(its) => its.name.clone(),
            None => format!("{way} on the device"),
        }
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
        let claude = Ways::as_built(Harness::ClaudeCode).unwrap();
        let is_billed = |way: &str| claude.pays_per_use(&Account::on_device(way));
        assert!(is_billed("ANTHROPIC_API_KEY"));
        assert!(is_billed("bedrock"));
        assert!(!is_billed("CLAUDE_CODE_OAUTH_TOKEN"));
    }

    #[test]
    fn a_way_to_pay_has_its_name_or_its_variables() {
        let said = |of, way: &str| Ways::as_built(of).unwrap().name_of(way);
        let claude = |way: &str| said(Harness::ClaudeCode, way);
        assert_eq!(claude("bedrock"), "Amazon Bedrock");
        assert_eq!(said(Harness::Codex, "apiKey"), "Codex's own API key");
        for variable in ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
            assert_eq!(claude(variable), format!("{variable} on the device"));
        }
    }

    #[test]
    fn an_agent_that_says_nothing_only_takes_keys_of_providers() {
        let none = Ways::default();
        let provider = Account::Provider {
            key: crate::id::KeyId::made_at(1),
            provider: "acme".to_owned(),
            ends: "1234".to_owned(),
        };
        assert!(none.takes(&provider));
        assert_eq!(none.in_a_sandbox(&provider), InASandbox::ThroughMeh);
        for account in [Account::key("sk-1234"), Account::on_device("bedrock")] {
            assert!(!none.takes(&account), "{account:?}");
            assert_eq!(none.in_a_sandbox(&account), InASandbox::CantRun);
        }
    }
}
