#[cfg(test)]
mod tests;

use crate::{
    connectors::{
        Serving,
        given::{labelled, without_a_number},
    },
    gateway::{Gateway, GatewayError, Keep, Result, While, components::connectors},
};
use meh_link::{
    api::{
        Index,
        ask::WantSkill,
        connector_skills::{ConnectorSkill, Standing},
        skills::SkillIs,
    },
    shared::{AskedFor, SkillsFrom, Whose, shares},
};
use meh_proto::{
    id::{DeviceId, ProjectId},
    skills::{Sought, Which, pack_name},
};
use std::collections::BTreeSet;

const LONGEST_ADDRESS: usize = 2000;
const ENDS_IN: &str = "/SKILL.md";
const MOST_NAMED: usize = 20;

#[derive(Clone, Debug, PartialEq)]
struct Skill {
    source: String,
    name: String,
    from: SkillsFrom,
    which: String,
    is: Standing,
}

struct Connector {
    source: String,
    serving: Serving,
    whose: Whose,
    is_signed_out: bool,
}

struct There {
    skills: Vec<Skill>,
    connectors: Vec<Connector>,
}

#[derive(Debug, PartialEq)]
enum Found {
    Is(SkillIs),
    Wanted(Skill),
    LookUp { whose: Whose, uri: String },
}

fn skills_of(index: &Index, whose: Whose) -> &[ConnectorSkill] {
    let state = match whose {
        Whose::Connector(id) => index.connectors.get(&id),
        Whose::Extension(id) => index.services.get(id.as_str()),
    };
    state.map_or(&[], |state| &state.skills)
}

fn those_with<'a, T>(
    source: &str,
    all: &'a [T],
    its: impl Fn(&T) -> &str,
) -> impl Iterator<Item = &'a T> {
    let wanted = pack_name(source);
    let has_exactly = all.iter().any(|one| its(one) == wanted);
    all.iter().filter(move |one| match has_exactly {
        true => its(one) == wanted,
        false => without_a_number(its(one)) == without_a_number(&wanted),
    })
}

fn is_an_address(text: &str) -> bool {
    text.len() <= LONGEST_ADDRESS
        && text.ends_with(ENDS_IN)
        && !text.contains(|letter: char| letter.is_whitespace() || letter.is_control())
}

fn last_part(uri: &str) -> &str {
    let root = uri.trim_end_matches(ENDS_IN);
    root.rsplit(['/', ':']).next().unwrap_or(root)
}

fn only<T>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let one = all.next()?;
    all.next().is_none().then_some(one)
}

impl There {
    fn of(index: &Index, project: ProjectId) -> Self {
        let mut skills = Self::from_repositories(index, project);
        let connectors = labelled(&index.state, project, &BTreeSet::new());
        let connectors = connectors.into_iter().filter_map(|its| {
            Some(Connector {
                whose: its.serving.whose()?,
                is_signed_out: index.lacks_its_sign_in(its.serving.whose()?),
                source: its.label,
                serving: its.serving,
            })
        });
        let connectors: Vec<_> = connectors.collect();
        for Connector { source, whose, .. } in connectors.iter().filter(|its| !its.is_signed_out) {
            let its = skills_of(index, *whose).iter().map(|its| Skill {
                name: format!("{source}:{}", its.name),
                source: source.clone(),
                from: SkillsFrom::Connector(*whose),
                which: its.uri.clone(),
                is: its.standing,
            });
            skills.extend(its);
        }
        Self { skills, connectors }
    }

    fn from_repositories(index: &Index, project: ProjectId) -> Vec<Skill> {
        let Some(project) = index.state.projects.get(&project) else {
            return vec![];
        };
        let its = index.state.skills.iter();
        let its = its.filter(|(_, its)| shares(&project.group, &its.group));
        let sources = index.state.skill_sources();
        let skills = its.flat_map(|(repository, its)| {
            let source = sources[repository.as_str()].clone();
            let known = index.skills.get(repository).into_iter();
            known
                .flat_map(|known| &known.skills)
                .map(move |skill| Skill {
                    name: format!("{source}:{}", skill.name),
                    source: source.clone(),
                    from: SkillsFrom::Repository(repository.clone()),
                    which: skill.name.clone(),
                    is: match its.picked.has(&skill.name) {
                        true => Standing::On,
                        false => Standing::Off,
                    },
                })
        });
        skills.collect()
    }

    fn finds(&self, asked: &WantSkill) -> Found {
        let Sought { source, which } = Sought::from(asked.skill.as_str());
        match (which, source) {
            (Which::Address(uri), _) if !is_an_address(uri) => Found::Is(SkillIs::NotThere),
            (Which::Address(uri), source) => match self.connector_of(source, uri) {
                Ok(connector) if connector.is_signed_out => Found::Is(connector.wants_a_sign_in()),
                Ok(connector) => self.at(connector, uri, asked.was_found),
                Err(is) => Found::Is(is),
            },
            (Which::Name(name), Some(source)) => self.called(source, name),
            (Which::Name(name), None) => {
                let its = self.skills.iter();
                let its = its.filter(|its| its.name.rsplit(':').next() == Some(name));
                Found::Is(one_of(its.filter(|its| its.is == Standing::Off)))
            }
        }
    }

    fn has_exactly(&self, source: &str) -> bool {
        let source = pack_name(source);
        self.connectors.iter().any(|its| its.source == source)
    }

    fn called(&self, source: &str, name: &str) -> Found {
        let signed_out = those_with(source, &self.connectors, |its| &its.source);
        let signed_out = only(signed_out).filter(|its| its.is_signed_out);
        let is_exact = |its: &&Connector| its.source == pack_name(source);
        if let Some(its) = signed_out.filter(is_exact) {
            return Found::Is(its.wants_a_sign_in());
        }
        let repository = SkillsFrom::Repository(source.to_ascii_lowercase());
        let its: Vec<_> = match source.contains('/') {
            true => {
                let its = self.skills.iter();
                its.filter(|its| its.from == repository).collect()
            }
            false if self.has_exactly(source) => {
                let its = self.skills.iter();
                its.filter(|its| its.source == pack_name(source)).collect()
            }
            false => those_with(source, &self.skills, |its| &its.source).collect(),
        };
        let its = its.into_iter();
        let its: Vec<_> = its
            .filter(|its| its.name.rsplit(':').next() == Some(name))
            .collect();
        match its[..] {
            [only] => only.found(),
            [] => Found::Is(signed_out.map_or(SkillIs::NotThere, Connector::wants_a_sign_in)),
            _ => Found::Is(one_of(its.into_iter())),
        }
    }

    fn connector_of(
        &self,
        source: Option<&str>,
        uri: &str,
    ) -> std::result::Result<&Connector, SkillIs> {
        if let Some(source) = source {
            let its = those_with(source, &self.connectors, |its| &its.source);
            return only(its).ok_or(SkillIs::NotThere);
        }
        let has = |its: &&Connector, wanted: &dyn Fn(&Skill) -> bool| {
            let mut skills = self.skills.iter();
            skills.any(|skill| skill.from == SkillsFrom::Connector(its.whose) && wanted(skill))
        };
        let all = || self.connectors.iter();
        let has_it = only(all().filter(|its| has(its, &|skill| skill.which == uri)));
        let has_any = || only(all().filter(|its| has(its, &|_| true)));
        has_it.or_else(has_any).ok_or_else(|| {
            let sources = all().filter(|its| has(its, &|_| true));
            let sources: Vec<_> = sources.map(|its| its.source.clone()).collect();
            match sources.is_empty() {
                true => SkillIs::NotThere,
                false => SkillIs::WithoutItsSource { sources },
            }
        })
    }

    fn at(&self, connector: &Connector, uri: &str, was_found: bool) -> Found {
        let from = SkillsFrom::Connector(connector.whose);
        let mut skills = self.skills.iter();
        if let Some(its) = skills.find(|its| its.from == from && its.which == uri) {
            return its.found();
        }
        match connector.serving.is_a_service() {
            true => Found::LookUp {
                whose: connector.whose,
                uri: uri.to_owned(),
            },
            false if was_found => Found::Wanted(Skill {
                source: connector.source.clone(),
                name: format!("{}:{}", connector.source, last_part(uri)),
                from,
                which: uri.to_owned(),
                is: Standing::Off,
            }),
            false => Found::Is(SkillIs::LookThere {
                connector: connector.serving.name.clone(),
                leads: connector.serving.leads(),
                uri: uri.to_owned(),
            }),
        }
    }
}

impl Connector {
    fn wants_a_sign_in(&self) -> SkillIs {
        let connector = self.serving.name.clone();
        SkillIs::SignedOut { connector }
    }
}

fn one_of<'a>(all: impl Iterator<Item = &'a Skill>) -> SkillIs {
    let names: Vec<_> = all.take(MOST_NAMED).map(|its| its.name.clone()).collect();
    match names.is_empty() {
        true => SkillIs::NotThere,
        false => SkillIs::OneOf { names },
    }
}

impl Skill {
    fn found(&self) -> Found {
        let name = self.name.clone();
        match self.is {
            Standing::On => Found::Is(SkillIs::On),
            Standing::Changed { .. } => Found::Is(SkillIs::Changed { name }),
            Standing::CantBeUsed => Found::Is(SkillIs::CantBeUsed { name }),
            Standing::Off => Found::Wanted(self.clone()),
        }
    }
}

pub async fn wants(gateway: &Gateway, device: DeviceId, asked: WantSkill) -> Result<SkillIs> {
    connectors::until_its_listed(gateway, asked.thread).await;
    let finds = || {
        gateway.with(|core| {
            let view = core.view();
            let project = connectors::runs_there(&view, device, asked.thread);
            let project = project.map_err(|why| GatewayError::Worker(why.into()))?;
            Result::Ok(There::of(view.index(), project).finds(&asked))
        })
    };
    let mut found = finds()?;
    if let Found::LookUp { whose, uri } = &found {
        found = match connectors::looks_up_a_skill(gateway, *whose, uri).await {
            Ok(true) => finds()?,
            Ok(false) => Found::Is(SkillIs::NotThere),
            Err(why) => Found::Is(SkillIs::OutOfReach { why: why.message }),
        };
    }
    match found {
        Found::Is(is) => Ok(is),
        Found::LookUp { .. } => Ok(SkillIs::NotThere),
        Found::Wanted(skill) => asks_the_person(gateway, skill),
    }
}

fn asks_the_person(gateway: &Gateway, skill: Skill) -> Result<SkillIs> {
    let Skill {
        name, from, which, ..
    } = skill;
    let asked = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let now_ms = step.now_ms();
            step.edit(|state| Ok(state.asks_for_skill(from, &which, now_ms)))
        })
    })?;
    Ok(match asked {
        AskedFor::TheFirstTime => SkillIs::Off {
            name,
            was_asked: false,
        },
        AskedFor::Before => SkillIs::Off {
            name,
            was_asked: true,
        },
        AskedFor::TooMany => SkillIs::AskedTooOften { name },
    })
}
