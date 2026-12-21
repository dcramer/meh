use super::{State, Whose};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgreedSkill {
    pub name: String,
    pub about: String,
    pub sums: BTreeSet<String>,
    pub files: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_ms: Option<u64>,
}

pub type AgreedSkills = BTreeMap<Whose, BTreeMap<String, AgreedSkill>>;

impl AgreedSkill {
    pub fn is_on(&self) -> bool {
        self.changed_ms.is_none()
    }

    pub fn covers(&self, sum: Option<&str>) -> bool {
        sum.is_some_and(|sum| self.sums.contains(sum))
    }
}

impl State {
    pub fn agreed_skills_of(&self, whose: Whose) -> impl Iterator<Item = (&str, &AgreedSkill)> {
        let its = self.agreed_skills.get(&whose).into_iter().flatten();
        its.map(|(uri, skill)| (uri.as_str(), skill))
    }
}
