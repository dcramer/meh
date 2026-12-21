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
    id::{DeviceId, ProfileId, ProjectId},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Of {
    by: By,
    only_on: Option<DeviceId>,
}

impl fmt::Display for Of {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.by)?;
        self.only_on.map_or(Ok(()), |device| write!(f, "/{device}"))
    }
}

impl FromStr for Of {
    type Err = ();

    fn from_str(text: &str) -> std::result::Result<Self, ()> {
        let (project, rest) = text.split_once('/').ok_or(())?;
        let (profile, device) = match rest.split_once('/') {
            Some((profile, device)) => (profile, Some(device)),
            None => (rest, None),
        };
        let by = By {
            project: project.parse().map_err(drop)?,
            profile: profile.parse().map_err(drop)?,
        };
        let only_on = device.map(str::parse).transpose().map_err(drop)?;
        Ok(Self { by, only_on })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Brought(BTreeMap<Of, Vec<Skill>>);

impl Brought {
    pub fn load(tx: &Tx) -> Stored<Self> {
        Ok(Self(kept(tx, KeptKind::SkillsBrought)?))
    }

    pub fn with(&self, by: By, runs_on: Option<DeviceId>, given: Vec<Skill>) -> Vec<Skill> {
        let everywhere = self.0.get(&Of { by, only_on: None });
        let only_there = runs_on.and_then(|device| {
            let only_on = Some(device);
            self.0.get(&Of { by, only_on })
        });
        let brought = everywhere.into_iter().chain(only_there).flatten();
        let is_given = |skill: &&Skill| given.iter().any(|its| its.name == skill.name);
        let mut all: Vec<_> = brought.filter(|its| !is_given(its)).cloned().collect();
        all.extend(given);
        all
    }
}

pub(super) fn learn(
    step: &mut Step,
    by: By,
    device: DeviceId,
    found: &[Skill],
    given: &[Skill],
) -> Result<()> {
    let settings = step.settings();
    let is_there = settings.projects.contains_key(&by.project)
        && settings.profiles.contains_key(&by.profile)
        && settings.devices.contains_key(&device);
    if !is_there {
        return Ok(());
    }
    let is_given = |skill: &&Skill| given.iter().any(|its| its.name == skill.name);
    let brought = found.iter().filter(|its| !is_given(its)).cloned();
    let (only_there, everywhere) = brought.partition(|its: &Skill| its.is_only_here);
    put(step, Of { by, only_on: None }, Some(everywhere))?;
    let only_on = Some(device);
    let only_there = Some(only_there).filter(|its: &Vec<_>| !its.is_empty());
    put(step, Of { by, only_on }, only_there)
}

fn put(step: &mut Step, of: Of, its: Option<Vec<Skill>>) -> Result<()> {
    if step.mine::<State>().brought.0.get(&of) == its.as_ref() {
        return Ok(());
    }
    keep(step.tx(), KeptKind::SkillsBrought, &of, its.as_ref())?;
    step.change(move |state: &mut State| {
        let all = &mut state.brought.0;
        drop(match its {
            Some(its) => all.insert(of, its),
            None => all.remove(&of),
        });
    });
    Ok(())
}

fn those(step: &Step, is_one: impl Fn(&Of) -> bool) -> Vec<Of> {
    let all = step.mine::<State>().brought.0.keys().copied();
    all.filter(is_one).collect()
}

fn forget(step: &mut Step, gone: Vec<Of>) -> Result<()> {
    gone.into_iter().try_for_each(|of| put(step, of, None))
}

pub(super) fn forget_devices(step: &mut Step, gone: &[DeviceId]) -> Result<()> {
    let gone = those(step, |of| of.only_on.is_some_and(|on| gone.contains(&on)));
    forget(step, gone)
}

pub(super) fn fit(step: &mut Step) -> Result<()> {
    let settings = step.settings();
    let (projects, profiles) = (step.unread_projects(), step.unread_profiles());
    let is_there = |Of { by, .. }: &Of| {
        (settings.projects.contains_key(&by.project) || projects.contains(&by.project))
            && (settings.profiles.contains_key(&by.profile) || profiles.contains(&by.profile))
    };
    let gone = those(step, |of| !is_there(of));
    forget(step, gone)
}
