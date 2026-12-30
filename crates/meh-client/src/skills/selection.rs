#[cfg(test)]
mod tests;

use crate::picker::{Line, Lines, Pick};
use meh_link::{
    api::{
        Index,
        skill_sources::{Review, SetSource, SkillIsNow, SkillSource, SourceSkill},
    },
    shared::{SkillOrigin, some_of},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    from: SkillOrigin,
    all: bool,
    on: BTreeMap<String, Option<String>>,
}

fn is_chosen(skill: &SourceSkill) -> bool {
    matches!(skill.is, SkillIsNow::On | SkillIsNow::Coming)
}

fn failed(skill: &SourceSkill) -> bool {
    matches!(skill.review, Some(Review::Again { .. }))
}

fn can_be_turned_on(skill: &SourceSkill) -> bool {
    skill.sum.is_some() && skill.is != SkillIsNow::CantBeUsed && !failed(skill)
}

fn as_shown(skill: &SourceSkill) -> (String, Option<String>) {
    (skill.id.clone(), skill.sum.clone())
}

impl Chosen {
    pub fn of(source: &SkillSource) -> Self {
        let on = source.skills.iter().filter(|skill| is_chosen(skill));
        Self {
            from: source.from.clone(),
            all: source.takes_all,
            on: on.map(as_shown).collect(),
        }
    }

    pub fn words(&self, index: &Index) -> String {
        if self.all {
            return "All".to_owned();
        }
        let source = index.skill_source(&self.from);
        let skills = source.into_iter().flat_map(|its| &its.skills);
        let on = skills.filter(|skill| self.on.contains_key(&skill.id));
        let mut on: Vec<_> = on.map(|skill| skill.name.clone()).collect();
        on.sort();
        match on.is_empty() {
            true => "None".to_owned(),
            false => some_of(on),
        }
    }

    pub fn turn_all(&mut self, index: &Index, on: bool) {
        self.all = on;
        let source = index.skill_source(&self.from).filter(|_| on);
        let skills = source.into_iter().flat_map(|its| &its.skills);
        for skill in skills.filter(|skill| can_be_turned_on(skill)) {
            let (id, sum) = as_shown(skill);
            self.on.entry(id).or_insert(sum);
        }
    }

    pub fn turn(&mut self, index: &Index, id: &str, on: bool) {
        let source = index.skill_source(&self.from);
        match on {
            true => {
                let shown = source.and_then(|source| source.skill(id));
                self.on.extend(shown.map(as_shown));
            }
            false => {
                self.on.remove(id);
                self.all = false;
            }
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.on.contains_key(id)
    }

    pub fn lines(&self, index: &Index) -> Lines {
        let source = index.skill_source(&self.from);
        let mut skills: Vec<_> = source.into_iter().flat_map(|its| &its.skills).collect();
        skills.sort_by_key(|skill| skill.name.to_lowercase());
        let each = skills.into_iter().map(|skill| {
            let is_on = self.on.contains_key(&skill.id);
            Line {
                pick: Pick::Skill(skill.id.clone()),
                icon: crate::icons::SKILL,
                name: skill.name.clone(),
                says: match failed(skill) {
                    true => "Needs review".to_owned(),
                    false => String::new(),
                },
                is_on,
                could_be_on: is_on || can_be_turned_on(skill),
            }
        });
        Lines {
            all: Some(Line {
                pick: Pick::All,
                icon: crate::icons::SKILL,
                name: "All".to_owned(),
                says: "Also new ones".to_owned(),
                is_on: self.all,
                could_be_on: true,
            }),
            each: each.collect(),
            heading: "",
            together: vec![],
        }
    }

    pub fn sets(&self, was: &Self) -> Option<SetSource> {
        let more = self.on.iter().filter(|(id, _)| !was.on.contains_key(*id));
        let yes = more.filter_map(|(id, sum)| Some((id.clone(), sum.clone()?)));
        let yes: BTreeMap<_, _> = yes.collect();
        let off = was.on.keys().filter(|id| !self.on.contains_key(*id));
        let off: BTreeSet<_> = off.cloned().collect();
        let is_said = self.all != was.all || self.all && !off.is_empty();
        let takes_all = is_said.then_some(self.all);
        let changes = is_said || !yes.is_empty() || !off.is_empty();
        changes.then(|| SetSource {
            from: self.from.clone(),
            is_trusted: None,
            takes_all,
            yes,
            off,
        })
    }
}
