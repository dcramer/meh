use super::State;
use crate::{
    Result, Step,
    base::{
        Tx,
        db::Stored,
        stored_values::{ValueKind, load_all, set},
    },
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    skills::Skill,
    thread::ThreadTarget,
};
use std::{collections::BTreeMap, fmt, str::FromStr};

const CHAT: &str = "chat:";
const SPACE: &str = "space:";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct By {
    pub target: ThreadTarget,
    pub profile: ProfileId,
}

impl fmt::Display for By {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.target {
            ThreadTarget::Project(id) => write!(f, "{id}"),
            ThreadTarget::Chat(id) => write!(f, "{CHAT}{id}"),
            ThreadTarget::Space(id) => write!(f, "{SPACE}{id}"),
        }?;
        write!(f, "/{}", self.profile)
    }
}

fn read_target(text: &str) -> std::result::Result<ThreadTarget, ()> {
    let target = if let Some(chat) = text.strip_prefix(CHAT) {
        chat.parse().map(ThreadTarget::Chat)
    } else if let Some(space) = text.strip_prefix(SPACE) {
        space.parse().map(ThreadTarget::Space)
    } else {
        text.parse().map(ThreadTarget::Project)
    };
    target.map_err(drop)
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
        let (target, rest) = text.split_once('/').ok_or(())?;
        let (profile, device) = match rest.split_once('/') {
            Some((profile, device)) => (profile, Some(device)),
            None => (rest, None),
        };
        let by = By {
            target: read_target(target)?,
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
        Ok(Self(load_all(tx, ValueKind::SkillsBrought)?))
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

pub(super) fn learn(step: &mut Step, by: By, device: DeviceId, found: &[Skill]) -> Result<()> {
    let settings = step.settings();
    let is_there = settings.has_target(by.target)
        && settings.profiles.contains_key(&by.profile)
        && settings.devices.contains_key(&device);
    if !is_there {
        return Ok(());
    }
    let brought = found.iter().cloned();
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
    set(step.tx(), ValueKind::SkillsBrought, &of, its.as_ref())?;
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
    let (projects, chats) = (step.unread_projects(), step.unread_chats());
    let profiles = step.unread_profiles();
    let is_unread = |target: ThreadTarget| match target {
        ThreadTarget::Project(id) => projects.contains(&id),
        ThreadTarget::Chat(id) => chats.contains(&id),
        ThreadTarget::Space(_) => false,
    };
    let is_there = |Of { by, .. }: &Of| {
        (settings.has_target(by.target) || is_unread(by.target))
            && (settings.profiles.contains_key(&by.profile) || profiles.contains(&by.profile))
    };
    let gone = those(step, |of| !is_there(of));
    forget(step, gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::{ChatId, ProjectId};

    #[test]
    fn a_chats_skills_arent_mixed_up_with_a_projects() {
        let project = ProjectId::made_at(1);
        let chat = ChatId::from_project(project);
        let profile = ProfileId::made_at(1);
        for only_on in [None, Some(DeviceId::made_at(1))] {
            let of = |target| Of {
                by: By { target, profile },
                only_on,
            };
            let (of_project, of_chat) = (of(project.into()), of(chat.into()));
            assert_ne!(of_project.to_string(), of_chat.to_string());
            for its in [of_project, of_chat] {
                assert_eq!(its.to_string().parse(), Ok(its));
            }
        }
    }
}
