mod added;

use crate::id::KeyId;
use added::Added;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(type = "string"))]
pub enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
    Added(Added),
}

impl Serialize for Harness {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(match self {
            Self::ClaudeCode => KEPT_AS_CLAUDE_CODE,
            its => its.slug(),
        })
    }
}

impl<'de> Deserialize<'de> for Harness {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let kept = String::deserialize(from)?;
        if kept == KEPT_AS_CLAUDE_CODE {
            return Ok(Self::ClaudeCode);
        }
        let its = kept.parse().ok().filter(|its| *its != Self::ClaudeCode);
        its.ok_or_else(|| D::Error::custom(UnknownHarness))
    }
}

#[derive(Clone, Copy)]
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

struct Named {
    name: &'static str,
    short: &'static str,
    slug: &'static str,
    provider: &'static str,
    main_limit: &'static str,
    signs_in_with: &'static [PaidBy],
    other_ways: &'static [(&'static str, &'static str)],
    plan_token: Option<&'static str>,
    site: Site,
}

const KEPT_AS_CLAUDE_CODE: &str = "claude_code";

const CLAUDE_CODE: Named = Named {
    name: "Claude Code",
    short: "Claude",
    slug: "claude",
    provider: "anthropic",
    main_limit: "claude",
    signs_in_with: &[PaidBy::Subscription],
    other_ways: &[
        ("bedrock", "Amazon Bedrock"),
        ("vertex", "Google Cloud"),
        ("foundry", "Microsoft Foundry"),
        ("anthropicAws", "Claude Platform on AWS"),
        ("gateway", "your organization's gateway"),
        ("/login managed key", "Anthropic Console"),
    ],
    plan_token: Some("CLAUDE_CODE_OAUTH_TOKEN"),
    site: Site {
        name: "Claude",
        hosts: &["claude.ai", "claude.com", "platform.claude.com"],
        ends: Ends::WithACodeToPaste {
            asked_for_with: "Paste code",
        },
        refuses_with: &["Couldn't log in: "],
    },
};

const CODEX: Named = Named {
    name: "Codex",
    short: "Codex",
    slug: "codex",
    provider: "openai",
    main_limit: "codex",
    signs_in_with: &[PaidBy::Plan],
    other_ways: &[("apiKey", "Codex's own API key")],
    plan_token: None,
    site: Site {
        name: "ChatGPT",
        hosts: &["auth.openai.com"],
        ends: Ends::WithACodeToEnterThere,
        refuses_with: &["Error logging in"],
    },
};

const ANTIGRAVITY: Named = Named {
    name: "Antigravity",
    short: "Antigravity",
    slug: "antigravity",
    provider: "gcp.gen_ai",
    main_limit: "",
    signs_in_with: &[PaidBy::Subscription, PaidBy::AgentPlatform],
    other_ways: &[],
    plan_token: None,
    site: Site {
        name: "Google",
        hosts: &["accounts.google.com"],
        ends: Ends::WithACodeToPaste {
            asked_for_with: "paste the authorization code",
        },
        refuses_with: &[],
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InASandbox {
    ThroughMeh,
    SignsInApart,
    CantRun,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not an agent meh knows")]
pub struct UnknownHarness;

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

impl FromStr for Harness {
    type Err = UnknownHarness;

    fn from_str(slug: &str) -> Result<Self, UnknownHarness> {
        let mut all = Self::IN_MEH.into_iter();
        all.find(|harness| harness.slug() == slug)
            .or_else(|| Self::added(slug))
            .ok_or(UnknownHarness)
    }
}

impl Harness {
    pub const IN_MEH: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

    pub fn added(id: &str) -> Option<Self> {
        let is_in_meh = Self::IN_MEH.iter().any(|of| of.slug() == id);
        let added = Added::of(id).filter(|_| !is_in_meh);
        added.map(Self::Added)
    }

    pub fn is_called(id: &str, name: &str) {
        if let Some(Self::Added(added)) = Self::added(id) {
            added.is_called(name);
        }
    }

    const fn named(self) -> Option<&'static Named> {
        match self {
            Self::ClaudeCode => Some(&CLAUDE_CODE),
            Self::Codex => Some(&CODEX),
            Self::Antigravity => Some(&ANTIGRAVITY),
            Self::Added(_) => None,
        }
    }

    pub fn in_a_sandbox(self, account: &Account) -> InASandbox {
        match (self, account) {
            (Self::ClaudeCode | Self::Codex, Account::ApiKey { .. } | Account::Provider { .. })
            | (Self::Codex, Account::ChatGpt { .. })
            | (Self::Added(_), Account::Provider { .. }) => InASandbox::ThroughMeh,
            (Self::ClaudeCode, Account::Subscription { .. }) => InASandbox::SignsInApart,
            _ => InASandbox::CantRun,
        }
    }

    pub const fn site(self) -> Option<&'static Site> {
        match self.named() {
            Some(named) => Some(&named.site),
            None => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Added(added) => added.name(),
            its => its.named().map_or("", |named| named.name),
        }
    }

    pub fn short_name(self) -> &'static str {
        self.named()
            .map_or_else(|| self.name(), |named| named.short)
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Added(added) => added.id(),
            its => its.named().map_or("", |named| named.slug),
        }
    }

    pub fn reported_as(self) -> &'static str {
        match self {
            Self::Added(added) => added.id(),
            its => its.name(),
        }
    }

    pub fn reported(name: &str) -> Option<Self> {
        let mut all = Self::IN_MEH.into_iter();
        all.find(|of| of.name() == name)
            .or_else(|| Self::added(name))
    }

    pub fn provider(self) -> &'static str {
        self.named().map_or("", |named| named.provider)
    }

    pub fn main_limit(self) -> &'static str {
        self.named().map_or("", |named| named.main_limit)
    }

    pub fn signs_in_with(self) -> &'static [PaidBy] {
        self.named().map_or(&[], |named| named.signs_in_with)
    }

    pub fn has_its_own_sign_in(self) -> bool {
        !self.signs_in_with().is_empty()
    }

    pub fn takes(self, account: &Account) -> bool {
        let Some(named) = self.named() else {
            return matches!(account, Account::Provider { .. });
        };
        match account {
            Account::Provider { .. } | Account::ApiKey { .. } | Account::Subscription { .. } => {
                true
            }
            Account::ChatGpt { .. } => named.signs_in_with.contains(&PaidBy::Plan),
            Account::AgentPlatform { .. } => named.signs_in_with.contains(&PaidBy::AgentPlatform),
            Account::OnDevice { .. } => !named.other_ways.is_empty(),
        }
    }

    pub fn plan_token(self) -> Option<&'static str> {
        self.named()?.plan_token
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Organization {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Account {
    Subscription {
        email: Option<String>,
        plan: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        organization: Option<Organization>,
    },
    ApiKey {
        #[serde(default)]
        organization: Option<String>,
        #[serde(default)]
        ends: String,
    },
    Provider {
        key: KeyId,
        provider: String,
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
    pub fn on_device(way: &str) -> Self {
        Self::OnDevice {
            way: way.to_owned(),
        }
    }

    pub fn way_name(way: &str) -> String {
        let named = Harness::IN_MEH.iter().filter_map(|of| of.named());
        let mut named = named.flat_map(|named| named.other_ways);
        match named.find(|(id, _)| *id == way) {
            Some((_, name)) => (*name).to_owned(),
            None => format!("{way} on the device"),
        }
    }

    pub fn pays_per_use(&self) -> bool {
        match self {
            Self::ApiKey { .. } | Self::Provider { .. } | Self::AgentPlatform { .. } => true,
            Self::OnDevice { way } => {
                let mut tokens = Harness::IN_MEH.iter().filter_map(|of| of.plan_token());
                tokens.all(|token| token != way)
            }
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
        Self::ApiKey {
            organization: None,
            ends: end_of(key),
        }
    }

    pub fn at_provider(provider: &str, id: KeyId, key: &str) -> Self {
        Self::Provider {
            key: id,
            provider: provider.to_owned(),
            ends: end_of(key),
        }
    }

    pub fn provider_key(&self) -> Option<KeyId> {
        match self {
            Self::Provider { key, .. } => Some(*key),
            _ => None,
        }
    }

    pub fn provider(&self) -> Option<&str> {
        match self {
            Self::Provider { provider, .. } => Some(provider),
            _ => None,
        }
    }

    pub fn is_shared(&self) -> bool {
        matches!(
            self,
            Self::ApiKey { .. } | Self::Provider { .. } | Self::ChatGpt { .. }
        )
    }

    pub fn is_signed_in_on_each_device(&self) -> bool {
        matches!(self, Self::Subscription { .. })
    }

    pub fn organization(&self) -> Option<&Organization> {
        match self {
            Self::Subscription { organization, .. } => organization.as_ref(),
            _ => None,
        }
    }

    pub fn has_the_email_of(&self, other: &Self) -> bool {
        let (Self::Subscription { email: a, .. }, Self::Subscription { email: b, .. }) =
            (self, other)
        else {
            return false;
        };
        match (a, b) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (a, b) => a == b,
        }
    }

    pub fn company(&self) -> Option<&str> {
        let Self::Subscription {
            email,
            organization: Some(Organization { name, .. }),
            ..
        } = self
        else {
            return None;
        };
        let is_named_after = |email: &String| name.contains(&**email);
        let is_the_persons = name.is_empty() || email.as_ref().is_some_and(is_named_after);
        (!is_the_persons).then_some(name)
    }

    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Subscription { .. }, Self::Subscription { .. }) => {
                let ids = self.organization().zip(other.organization());
                self.has_the_email_of(other) && ids.is_none_or(|(a, b)| a.id == b.id)
            }
            (Self::ApiKey { ends: a, .. }, Self::ApiKey { ends: b, .. }) => a == b && !a.is_empty(),
            (Self::Provider { key: a, .. }, Self::Provider { key: b, .. }) => a == b,
            (Self::ChatGpt { id: a, .. }, Self::ChatGpt { id: b, .. }) => a == b,
            (Self::ApiKey { .. }, _) | (_, Self::ApiKey { .. }) => false,
            _ => self == other,
        }
    }
}

fn end_of(key: &str) -> String {
    let skipped = key.chars().count().saturating_sub(4);
    key.chars().skip(skipped).collect()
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
            organization: None,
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
            organization: None,
        };
        assert!(nameless("pro").is(&nameless("ultra")), "a plan can change");
        assert!(!nameless("pro").is(&person("dana@acme.dev", "pro")));
        let seat = |organization: &str, name: &str| Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization: Some(Organization {
                id: organization.into(),
                name: name.into(),
            }),
        };
        let own = seat("1", "dana@acme.dev's Organization");
        let works = seat("2", "Acme");
        assert!(!own.is(&works), "a company's seat has the same address");
        assert!(works.is(&seat("2", "Acme Inc")), "it was renamed");
        let before = person("dana@acme.dev", "pro");
        assert!(before.is(&own) && before.is(&works), "it had none noted");
        assert_eq!((own.company(), works.company()), (None, Some("Acme")));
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
        let token = Harness::ClaudeCode.plan_token().unwrap();
        assert!(!Account::on_device(token).pays_per_use());
    }

    #[test]
    fn a_way_to_pay_has_its_name_or_its_variables() {
        let said = Account::way_name;
        assert_eq!(said("bedrock"), "Amazon Bedrock");
        assert_eq!(said("apiKey"), "Codex's own API key");
        assert_eq!(said("ANTHROPIC_API_KEY"), "ANTHROPIC_API_KEY on the device");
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
