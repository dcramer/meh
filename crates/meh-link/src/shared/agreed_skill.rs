use super::{McpServer, State, Whose};
use meh_proto::id::ConnectorId;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer: Option<NewerSkill>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewerSkill {
    pub sum: String,
    pub about: String,
    pub files: BTreeMap<String, String>,
    pub since_ms: u64,
}

pub type AgreedSkills = BTreeMap<Whose, BTreeMap<String, AgreedSkill>>;

impl AgreedSkill {
    pub fn is_on(&self) -> bool {
        self.changed_ms.is_none()
    }

    pub fn covers(&self, sum: Option<&str>) -> bool {
        sum.is_some_and(|sum| self.sums.contains(sum))
    }

    pub fn waits_for(&self, sum: Option<&str>) -> bool {
        let newer = self.newer.as_ref().map(|newer| &*newer.sum);
        newer.is_some() && newer == sum
    }
}

impl State {
    pub fn agreed_skills_of(&self, whose: Whose) -> impl Iterator<Item = (&str, &AgreedSkill)> {
        let its = self.agreed_skills.get(&whose).into_iter().flatten();
        its.map(|(uri, skill)| (uri.as_str(), skill))
    }

    pub fn leave_out_skills_unless(&mut self, is_let_in: impl Fn(Whose) -> bool) {
        self.agreed_skills.retain(|whose, _| is_let_in(*whose));
        self.skills_set_aside.clear();
    }

    pub fn goes_on_without_a_sign_in(&mut self, id: ConnectorId, gives: &BTreeSet<String>) {
        let Some(its) = self.connectors.get_mut(&id) else {
            return;
        };
        if let McpServer::Http { sign_in, .. } = &mut its.server {
            *sign_in = false;
        }
        let mut agreed = self.agreed_skills.remove(&id.into()).unwrap_or_default();
        agreed.values_mut().for_each(|its| its.newer = None);
        let (given, aside): (BTreeMap<_, _>, _) =
            agreed.into_iter().partition(|(uri, _)| gives.contains(uri));
        for (all, its) in [
            (&mut self.agreed_skills, given),
            (&mut self.skills_set_aside, aside),
        ] {
            if !its.is_empty() {
                all.insert(id.into(), its);
            }
        }
    }

    pub(super) fn settle_skills_set_aside(&mut self) {
        let aside = self.skills_set_aside.keys().copied();
        let come_back: Vec<_> = aside.filter(|whose| self.signs_in(*whose)).collect();
        for whose in come_back {
            self.brings_back_skills(whose);
        }
    }

    pub fn brings_back_skills(&mut self, whose: Whose) {
        let Some(aside) = self.skills_set_aside.remove(&whose) else {
            return;
        };
        let agreed = self.agreed_skills.entry(whose).or_default();
        for (uri, skill) in aside {
            let is_on = |its: &AgreedSkill| its.is_on();
            if !skill.is_on() && agreed.get(&uri).is_some_and(is_on) {
                continue;
            }
            agreed.retain(|_, other| other.name != skill.name);
            agreed.insert(uri, skill);
        }
    }

    pub fn signs_in(&self, whose: Whose) -> bool {
        let its = whose.connector().and_then(|id| self.connectors.get(&id));
        its.is_some_and(|its| matches!(its.server, McpServer::Http { sign_in: true, .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{Connector, UsedIn};

    fn agreed(name: &str, sum: &str) -> AgreedSkill {
        AgreedSkill {
            name: name.into(),
            sums: [sum.to_owned()].into(),
            ..AgreedSkill::default()
        }
    }

    #[test]
    fn what_needs_the_sign_in_is_set_aside_and_comes_back_with_it() {
        let id = ConnectorId::made_at(1);
        let whose = Whose::from(id);
        let mut state = State::default();
        let connector = Connector {
            name: "Shop".into(),
            server: McpServer::Http {
                url: "https://shop.example.com/mcp".into(),
                secrets: BTreeMap::new(),
                sign_in: true,
            },
            used_in: UsedIn::default(),
        };
        state.connectors.insert(id, connector);
        let its = ["billing", "refunds", "tax"].map(|it| (it.to_owned(), agreed(it, "yours")));
        state.agreed_skills.insert(whose, its.into());
        let its = state.agreed_skills.get_mut(&whose).unwrap();
        for skill in its.values_mut() {
            skill.newer = Some(NewerSkill {
                sum: "only yours".into(),
                since_ms: 1,
                ..NewerSkill::default()
            });
        }
        state.goes_on_without_a_sign_in(id, &["refunds".to_owned()].into());
        state.settle(1);
        let on = |state: &State| {
            let its = state.agreed_skills_of(whose);
            its.map(|(uri, _)| uri.to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(on(&state), ["refunds"]);
        let refunds = &state.agreed_skills[&whose]["refunds"];
        assert_eq!(refunds.newer, None, "it was seen with the account");

        let its = state.agreed_skills.get_mut(&whose).unwrap();
        its.insert("billing".into(), agreed("billing", "anybodys"));
        its.insert("other".into(), agreed("tax", "anybodys"));
        let set_sign_in = |state: &mut State, wants_one| {
            let its = state.connectors.get_mut(&id).unwrap();
            if let McpServer::Http { sign_in, .. } = &mut its.server {
                *sign_in = wants_one;
            }
            state.settle(1);
        };
        set_sign_in(&mut state, true);
        assert_eq!(on(&state), ["billing", "refunds", "tax"]);
        assert!(state.skills_set_aside.is_empty());
        let billing = &state.agreed_skills[&whose]["billing"];
        assert!(billing.covers(Some("yours")) && !billing.covers(Some("anybodys")));

        let its = state.agreed_skills.get_mut(&whose).unwrap();
        its.get_mut("billing").unwrap().changed_ms = Some(1);
        state.goes_on_without_a_sign_in(id, &["refunds".to_owned()].into());
        let its = state.agreed_skills.get_mut(&whose).unwrap();
        its.insert("billing".into(), agreed("billing", "newer"));
        state.brings_back_skills(whose);
        let billing = &state.agreed_skills[&whose]["billing"];
        assert!(billing.is_on() && billing.covers(Some("newer")));

        state.goes_on_without_a_sign_in(id, &BTreeSet::new());
        state.remove_connector(id);
        state.settle(1);
        assert!(state.skills_set_aside.is_empty());
    }
}
