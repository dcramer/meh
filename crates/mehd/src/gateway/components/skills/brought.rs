use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        db::Stored,
        kept::{KeptKind, keep, kept},
    },
};
use meh_proto::{
    id::{ProfileId, ProjectId},
    skills::Skill,
};
use std::{collections::BTreeMap, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct By {
    pub project: ProjectId,
    pub profile: ProfileId,
}

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.project, self.profile)
    }
}

impl FromStr for By {
    type Err = ();

    fn from_str(text: &str) -> std::result::Result<Self, ()> {
        let (project, profile) = text.split_once('/').ok_or(())?;
        Ok(Self {
            project: project.parse().map_err(drop)?,
            profile: profile.parse().map_err(drop)?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Brought(BTreeMap<By, Vec<Skill>>);

fn without(all: &[Skill], given: &[Skill]) -> Vec<Skill> {
    let is_given = |skill: &&Skill| given.iter().any(|its| its.name == skill.name);
    all.iter().filter(|its| !is_given(its)).cloned().collect()
}

impl Brought {
    pub fn load(tx: &Tx) -> Stored<Self> {
        Ok(Self(kept(tx, KeptKind::SkillsBrought)?))
    }

    pub fn with(&self, by: By, given: Vec<Skill>) -> Vec<Skill> {
        let brought = self.0.get(&by).map(|its| without(its, &given));
        brought.into_iter().flatten().chain(given).collect()
    }
}

pub(super) fn learn(step: &mut Step, by: By, found: &[Skill], given: &[Skill]) -> Result<()> {
    let its = without(found, given);
    let settings = step.settings();
    let is_there =
        settings.projects.contains_key(&by.project) && settings.profiles.contains_key(&by.profile);
    if !is_there || step.mine::<State>().brought.0.get(&by) == Some(&its) {
        return Ok(());
    }
    keep(step.tx(), KeptKind::SkillsBrought, &by, Some(&its))?;
    step.change(move |state: &mut State| drop(state.brought.0.insert(by, its)));
    Ok(())
}

pub(super) fn fit(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let (projects, profiles) = (step.unread_projects(), step.unread_profiles());
    let is_there = |by: &By| {
        (settings.projects.contains_key(&by.project) || projects.contains(&by.project))
            && (settings.profiles.contains_key(&by.profile) || profiles.contains(&by.profile))
    };
    let all = step.mine::<State>().brought.0.keys().copied();
    let gone: Vec<_> = all.filter(|by| !is_there(by)).collect();
    for by in &gone {
        keep(step.tx(), KeptKind::SkillsBrought, by, None::<&Vec<Skill>>)?;
    }
    if !gone.is_empty() {
        step.change(move |state: &mut State| state.brought.0.retain(|by, _| !gone.contains(by)));
    }
    Ok(())
}
