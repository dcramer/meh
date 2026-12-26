use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};
use strum::VariantArray;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, VariantArray)]
pub enum Kind {
    Skills,
    SkillPacks,
    AgentSkills,
    SignIns,
    FinishedSignIns,
    EndingSignIns,
    AgentSignIns,
    TriedConnectors,
    Icons,
    ExtensionUpdates,
    ExtensionRepositories,
    PullRequests,
    Repositories,
    ConnectorTools,
    Programs,
    Models,
    ProviderModels,
    ProviderCredit,
    ProviderLimits,
    Builds,
    Exports,
    HeldMessages,
    Deletions,
    Archiving,
    Changes,
    Tidying,
    InstallCount,
    ExpiringThreads,
    TurnedOff,
    Push,
    Trails,
    Unknown,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Skills => "skills",
            Self::SkillPacks => "skill_packs",
            Self::AgentSkills => "agent_skills",
            Self::SignIns => "sign_ins",
            Self::FinishedSignIns => "finished_sign_ins",
            Self::EndingSignIns => "ending_sign_ins",
            Self::AgentSignIns => "agent_sign_ins",
            Self::TriedConnectors => "tried_connectors",
            Self::Icons => "icons",
            Self::ExtensionUpdates => "extension_updates",
            Self::ExtensionRepositories => "extension_repositories",
            Self::PullRequests => "pull_requests",
            Self::Repositories => "repositories",
            Self::ConnectorTools => "connector_tools",
            Self::Programs => "programs",
            Self::Models => "models",
            Self::ProviderModels => "provider_models",
            Self::ProviderCredit => "provider_credit",
            Self::ProviderLimits => "provider_limits",
            Self::Builds => "builds",
            Self::Exports => "exports",
            Self::HeldMessages => "held_messages",
            Self::Deletions => "deletions",
            Self::Archiving => "archiving",
            Self::Changes => "changes",
            Self::Tidying => "tidying",
            Self::InstallCount => "install_count",
            Self::ExpiringThreads => "expiring_threads",
            Self::TurnedOff => "turned_off",
            Self::Push => "push",
            Self::Trails => "trails",
            Self::Unknown => "",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Key {
    pub of: Kind,
    pub which: String,
}

impl Key {
    pub fn new(of: Kind, which: impl Into<String>) -> Self {
        let which = which.into();
        Self { of, which }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.of {
            Kind::Unknown => f.write_str(&self.which),
            of => write!(f, "{}/{}", of.name(), self.which),
        }
    }
}

impl From<Key> for String {
    fn from(key: Key) -> Self {
        key.to_string()
    }
}

impl From<String> for Key {
    fn from(text: String) -> Self {
        let known = text.split_once('/').and_then(|(name, which)| {
            let mut all = Kind::VARIANTS.iter();
            let of = all.find(|of| of.name() == name && **of != Kind::Unknown)?;
            Some(Self::new(*of, which))
        });
        known.unwrap_or_else(|| Self::new(Kind::Unknown, text))
    }
}

pub type Work = BTreeMap<Key, Doing>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doing {
    pub since_ms: Option<u64>,
    pub is_asked: bool,
    pub last_ms: Option<u64>,
    pub trouble: Option<String>,
    pub again_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_one_text_also_of_a_kind_thats_not_known_here() {
        for (text, of, which) in [
            ("skills/acme/skills", Kind::Skills, "acme/skills"),
            ("skill_packs/", Kind::SkillPacks, ""),
            ("dreams/of/sheep", Kind::Unknown, "dreams/of/sheep"),
            ("/a", Kind::Unknown, "/a"),
            ("skills", Kind::Unknown, "skills"),
        ] {
            let key = Key::from(text.to_owned());
            assert_eq!((key.of, key.which.as_str()), (of, which), "{text}");
            assert_eq!(key.to_string(), text);
        }
    }
}
