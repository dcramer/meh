use super::{State, Whose};
use crate::icons::sum_of;
use meh_proto::extension::NotAnExtension;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};

const MOST_ASKED: usize = 100;
const MARK: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum SkillsFrom {
    Connector(Whose),
    Repository(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct SourceMark(u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskedSkill {
    pub at_ms: u64,
    pub is_over: bool,
}

pub type AskedSkills = BTreeMap<SkillsFrom, BTreeMap<String, AskedSkill>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedFor {
    TheFirstTime,
    Before,
    TooMany,
}

impl SkillsFrom {
    pub fn as_mark(&self) -> SourceMark {
        let sum = sum_of(self.to_string().as_bytes());
        SourceMark(u64::from_str_radix(&sum[..MARK], 16).unwrap_or_default())
    }
}

impl fmt::Display for SkillsFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connector(whose) => whose.fmt(f),
            Self::Repository(repository) => repository.fmt(f),
        }
    }
}

impl FromStr for SkillsFrom {
    type Err = NotAnExtension;

    fn from_str(text: &str) -> Result<Self, NotAnExtension> {
        match text.contains('/') {
            true => Ok(Self::Repository(text.to_owned())),
            false => text.parse().map(Self::Connector),
        }
    }
}

impl TryFrom<String> for SkillsFrom {
    type Error = NotAnExtension;

    fn try_from(text: String) -> Result<Self, NotAnExtension> {
        text.parse()
    }
}

impl From<SkillsFrom> for String {
    fn from(from: SkillsFrom) -> Self {
        from.to_string()
    }
}

impl TryFrom<String> for SourceMark {
    type Error = std::num::ParseIntError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        u64::from_str_radix(&text, 16).map(Self)
    }
}

impl From<SourceMark> for String {
    fn from(SourceMark(mark): SourceMark) -> Self {
        format!("{mark:016x}")
    }
}

impl State {
    pub fn asks_for_skill(&mut self, from: SkillsFrom, which: &str, now_ms: u64) -> AskedFor {
        let its = self.asked_skills.entry(from).or_default();
        if its.contains_key(which) {
            return AskedFor::Before;
        }
        if its.len() >= MOST_ASKED {
            return AskedFor::TooMany;
        }
        let asked = AskedSkill {
            at_ms: now_ms,
            is_over: false,
        };
        its.insert(which.to_owned(), asked);
        AskedFor::TheFirstTime
    }

    pub fn wanted_skills(&self) -> impl Iterator<Item = (&SkillsFrom, &str, &AskedSkill)> {
        let all = self.asked_skills.iter();
        let all = all.flat_map(|(from, its)| {
            its.iter()
                .map(move |(which, asked)| (from, which.as_str(), asked))
        });
        all.filter(|(_, _, asked)| !asked.is_over)
    }

    pub fn stops_wanting_skills(&mut self, of: SourceMark) {
        for (from, its) in &mut self.asked_skills {
            if from.as_mark() == of {
                its.values_mut().for_each(|asked| asked.is_over = true);
            }
        }
    }

    pub fn leaves_skill_off(&mut self, from: &SkillsFrom, which: &str) {
        let asked = self.asked_skills.get_mut(from);
        if let Some(asked) = asked.and_then(|its| its.get_mut(which)) {
            asked.is_over = true;
        }
    }

    pub fn addresses_of(&self, whose: Whose) -> BTreeSet<String> {
        let asked = self.asked_skills.get(&SkillsFrom::Connector(whose));
        let asked = asked.into_iter().flat_map(BTreeMap::keys).cloned();
        let agreed = self.agreed_skills_of(whose).map(|(uri, _)| uri.to_owned());
        asked.chain(agreed).collect()
    }

    pub(super) fn settle_asked_skills(&mut self) {
        let mut all = std::mem::take(&mut self.asked_skills);
        all.retain(|from, its| {
            let is_there = self.has_source(from);
            for (which, asked) in its.iter_mut() {
                asked.is_over |= self.has_answered(from, which);
            }
            is_there
        });
        self.asked_skills = all;
    }

    pub fn has_source(&self, from: &SkillsFrom) -> bool {
        match from {
            SkillsFrom::Connector(Whose::Connector(id)) => self.connectors.contains_key(id),
            SkillsFrom::Connector(Whose::Extension(id)) => {
                self.extensions.contains_key(id.as_str())
            }
            SkillsFrom::Repository(repository) => self.skills.contains_key(repository),
        }
    }

    fn has_answered(&self, from: &SkillsFrom, which: &str) -> bool {
        match from {
            SkillsFrom::Connector(whose) => {
                let agreed = self.agreed_skills.get(whose);
                agreed.is_some_and(|its| its.contains_key(which))
            }
            SkillsFrom::Repository(repository) => {
                let its = self.skills.get(repository);
                its.is_some_and(|its| its.picked.has(which))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::settings::{Change, Pick};
    use crate::shared::{AgreedSkill, Connector, McpServer, Skills};
    use meh_proto::{id::ConnectorId, skills::Picked};

    fn repository() -> SkillsFrom {
        SkillsFrom::Repository("dana/skills".into())
    }

    fn with_both() -> (State, Whose) {
        let mut state = State::default();
        let nothing = Skills {
            picked: Picked::default(),
            group: None,
        };
        state.skills.insert("dana/skills".into(), nothing);
        let connector = Connector {
            name: "Acme".into(),
            server: McpServer::Http {
                url: "https://mcp.example.com".into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in: Default::default(),
        };
        let id = ConnectorId::made_at(1);
        state.connectors.insert(id, connector);
        (state, id.into())
    }

    fn wanted(state: &State) -> Vec<&str> {
        state.wanted_skills().map(|(_, which, _)| which).collect()
    }

    #[test]
    fn where_skills_are_from_is_one_text_and_a_short_mark() {
        let of_a_connector = SkillsFrom::Connector(ConnectorId::made_at(1).into());
        assert_ne!(repository().as_mark(), of_a_connector.as_mark());
        for from in [
            repository(),
            of_a_connector,
            SkillsFrom::Connector(Whose::Extension("own:notes".parse().unwrap())),
        ] {
            assert_eq!(from.to_string().parse(), Ok(from.clone()));
            let mark = serde_json::to_string(&from.as_mark()).unwrap();
            assert_eq!(
                serde_json::from_str::<SourceMark>(&mark).unwrap(),
                from.as_mark()
            );
        }
    }

    #[test]
    fn each_skill_asks_once_whatever_the_answer_was() {
        let (mut state, whose) = with_both();
        let of_a_connector = || SkillsFrom::Connector(whose);
        let asks = |state: &mut State, from: SkillsFrom, which: &str| {
            let asked = state.asks_for_skill(from, which, 5);
            state.settle(5);
            asked
        };
        let first = AskedFor::TheFirstTime;
        assert_eq!(asks(&mut state, repository(), "changelog"), first);
        assert_eq!(
            asks(&mut state, repository(), "changelog"),
            AskedFor::Before
        );
        assert_eq!(asks(&mut state, repository(), "ship"), first);
        assert_eq!(
            asks(&mut state, of_a_connector(), "skill://a/SKILL.md"),
            first
        );
        assert_eq!(wanted(&state).len(), 3);

        let on = Picked::Only(["changelog".to_owned()].into());
        state.skills.get_mut("dana/skills").unwrap().picked = on;
        state.settle(6);
        assert_eq!(wanted(&state), ["skill://a/SKILL.md", "ship"]);
        state.skills.get_mut("dana/skills").unwrap().picked = Picked::default();
        state.settle(7);
        assert_eq!(
            wanted(&state),
            ["skill://a/SKILL.md", "ship"],
            "you said no"
        );
        assert_eq!(
            asks(&mut state, repository(), "changelog"),
            AskedFor::Before
        );

        state.stops_wanting_skills(repository().as_mark());
        assert_eq!(wanted(&state), ["skill://a/SKILL.md"]);
        let agreed = [("skill://a/SKILL.md".to_owned(), AgreedSkill::default())];
        state.agreed_skills.insert(whose, agreed.into());
        state.settle(8);
        assert!(wanted(&state).is_empty());
        assert_eq!(state.addresses_of(whose).len(), 1);

        state.skills.clear();
        state.connectors.clear();
        state.settle(9);
        assert!(state.asked_skills.is_empty());
    }

    #[test]
    fn a_no_to_one_skill_leaves_the_others_waiting() {
        let (mut state, _) = with_both();
        for which in ["changelog", "ship"] {
            state.asks_for_skill(repository(), which, 5);
        }
        let no = Change::Skills {
            repository: "dana/skills".into(),
            pick: Pick::LeaveOff("ship".into()),
        };
        state.show(&no, 6).unwrap();
        assert_eq!(wanted(&state), ["changelog"]);
        let again = state.asks_for_skill(repository(), "ship", 7);
        assert_eq!(again, AskedFor::Before);

        state.skills.get_mut("dana/skills").unwrap().picked = Picked::All;
        state.show(&no, 8).unwrap();
        let picked = &state.skills["dana/skills"].picked;
        assert_eq!(
            *picked,
            Picked::All,
            "somebody else said yes before it came"
        );
    }

    #[test]
    fn an_agent_cant_ask_for_no_end_of_them() {
        let (mut state, _) = with_both();
        for n in 0..MOST_ASKED {
            state.asks_for_skill(repository(), &n.to_string(), 5);
        }
        let more = state.asks_for_skill(repository(), "more", 5);
        assert_eq!(more, AskedFor::TooMany);
        assert_eq!(wanted(&state).len(), MOST_ASKED);
    }
}
