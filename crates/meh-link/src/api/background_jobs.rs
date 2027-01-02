use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};
use strum::{IntoStaticStr, VariantArray};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, IntoStaticStr, VariantArray)]
#[strum(serialize_all = "snake_case")]
pub enum JobKind {
    Skills,
    SkillPacks,
    AgentSkills,
    SignIns,
    FinishedSignIns,
    EndingSignIns,
    AgentSignIns,
    TriedConnectors,
    Icons,
    ProjectIcons,
    ExtensionUpdates,
    ExtensionRepositories,
    PageGlances,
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
    Permissions,
    PermissionOutcomes,
    Push,
    Trails,
    SpaceDeletions,
    ArtifactDeletions,
    Automations,
    EventPolls,
    EventDeliveries,
    EventAutomations,
    WebhookRelay,
    #[strum(serialize = "")]
    Unknown,
}

impl JobKind {
    fn name(self) -> &'static str {
        self.into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct JobKey {
    pub of: JobKind,
    pub which: String,
}

impl JobKey {
    pub fn new(of: JobKind, which: impl Into<String>) -> Self {
        let which = which.into();
        Self { of, which }
    }
}

impl fmt::Display for JobKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.of {
            JobKind::Unknown => f.write_str(&self.which),
            of => write!(f, "{}/{}", of.name(), self.which),
        }
    }
}

impl From<JobKey> for String {
    fn from(key: JobKey) -> Self {
        key.to_string()
    }
}

impl From<String> for JobKey {
    fn from(text: String) -> Self {
        let known = text.split_once('/').and_then(|(name, which)| {
            let mut all = JobKind::VARIANTS.iter();
            let of = all.find(|of| of.name() == name && **of != JobKind::Unknown)?;
            Some(Self::new(*of, which))
        });
        known.unwrap_or_else(|| Self::new(JobKind::Unknown, text))
    }
}

pub type JobStates = BTreeMap<JobKey, JobStatus>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JobStatus {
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
            ("skills/acme/skills", JobKind::Skills, "acme/skills"),
            ("skill_packs/", JobKind::SkillPacks, ""),
            ("dreams/of/sheep", JobKind::Unknown, "dreams/of/sheep"),
            ("/a", JobKind::Unknown, "/a"),
            ("skills", JobKind::Unknown, "skills"),
        ] {
            let key = JobKey::from(text.to_owned());
            assert_eq!((key.of, key.which.as_str()), (of, which), "{text}");
            assert_eq!(key.to_string(), text);
        }
    }
}
