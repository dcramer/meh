use super::{State, brought::take_in, group_of, store};
use crate::gateway::{
    GatewayError, Result, Step, View,
    shared::access::{is_for, is_in},
};
use meh_link::{
    api::{
        Index, KnownProject, News,
        projects::{ConfirmRepository, RefuseRepository, RepositoryToConfirm},
    },
    seen::on_one_line,
    shared::{State as Settings, plain_remote, same_remote, setting::CantSet},
};
use meh_proto::{
    id::{DeviceId, ProjectId},
    pr::github_repository,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const LONGEST: usize = 512;
pub(super) const MOST_REFUSED: usize = 20;

pub(super) type By = BTreeMap<DeviceId, Said>;
type NowCalled<'a> = &'a dyn Fn(&str) -> String;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Said {
    remote: Option<String>,
    refused: Vec<String>,
}

impl Said {
    fn refuses(&self, remote: &str, now_called: NowCalled) -> bool {
        let is_it = |refused: &String| same_repository(refused, remote, now_called);
        self.refused.iter().any(is_it)
    }

    fn asks(&self, now_called: NowCalled) -> Option<&str> {
        let remote = self.remote.as_deref()?;
        let is_asked = self.refused.len() < MOST_REFUSED && !self.refuses(remote, now_called);
        is_asked.then_some(remote)
    }

    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn takes_over(&mut self, old: Self) {
        self.remote = self.remote.take().or(old.remote);
        let new = old.refused.into_iter();
        let new: Vec<_> = new.filter(|it| !self.refused.contains(it)).collect();
        self.refused.extend(new);
        self.refused.truncate(MOST_REFUSED);
    }
}

pub(super) fn known_as(remote: &str, now_called: NowCalled) -> Vec<String> {
    let now = github_repository(remote).map(|name| now_called(&name));
    let now = now.map(|name| plain_remote(&format!("github.com/{name}")));
    [plain_remote(remote)].into_iter().chain(now).collect()
}

fn same_repository(a: &str, b: &str, now_called: NowCalled) -> bool {
    let its = known_as(a, now_called);
    known_as(b, now_called)
        .iter()
        .any(|name| its.contains(name))
}

fn same_on_github(a: &str, b: &str, now_called: NowCalled) -> bool {
    let are_there = [a, b]
        .iter()
        .all(|remote| github_repository(remote).is_some());
    are_there && same_repository(a, b, now_called)
}

pub(super) fn who_has(
    settings: &Settings,
    remote: &str,
    but: ProjectId,
    now_called: NowCalled,
) -> Option<ProjectId> {
    let mut others = settings.projects.iter().filter(|(id, _)| **id != but);
    let has_it = |its: &str| same_repository(its, remote, now_called);
    let its = others.find(|(_, its)| its.remote.as_deref().is_some_and(has_it));
    its.map(|(id, _)| *id)
}

fn is_only_for_others(
    settings: &Settings,
    device: DeviceId,
    remote: &str,
    now_called: NowCalled,
) -> bool {
    let mut others = settings.projects.iter();
    others.any(|(id, project)| {
        let its = project.remote.as_deref();
        let has_it = its.is_some_and(|its| same_on_github(its, remote, now_called));
        has_it && !is_for(settings, device, *id)
    })
}

pub(super) fn can_be_asked(remote: &str) -> bool {
    remote.len() <= LONGEST && !remote.is_empty() && on_one_line(remote) == remote
}

pub fn asks_from_now_on(step: &mut Step) -> Result<()> {
    match step.mine::<State>().an_app_asks {
        true => Ok(()),
        false => store::an_app_asks(step),
    }
}

pub(super) fn is_a_question(step: &Step, device: DeviceId) -> bool {
    step.mine::<State>().an_app_asks && group_of(step.settings(), device).is_some()
}

pub struct Reported<'a> {
    pub device: DeviceId,
    pub is_new: bool,
    pub known: BTreeMap<ProjectId, KnownProject>,
    pub remotes: &'a BTreeMap<ProjectId, String>,
}

pub fn heard(step: &mut Step, reported: Reported, now_called: NowCalled) -> Result<()> {
    let Reported {
        device,
        is_new,
        known,
        remotes,
    } = reported;
    let brought = known.iter().filter(|(_, its)| !its.is_for_chats);
    let brought = brought.filter_map(|(id, its)| Some((*id, its.remote.clone()?)));
    let mut says: BTreeMap<_, _> = brought.collect();
    says.extend(remotes.iter().map(|(id, remote)| (*id, remote.clone())));

    let has_no_group = group_of(step.settings(), device).is_none();
    let is_own = device == step.access().own();
    let brings_its_history = (is_new && has_no_group) || (is_own && !is_a_question(step, device));
    let brought_later = take_in(step, device, brings_its_history, known)?;

    let has_none = step.settings().projects.iter();
    let has_none = has_none.filter(|(_, its)| its.remote.is_none() && !its.is_for_chats);
    let has_none: Vec<_> = has_none.map(|(id, _)| *id).collect();
    for project in has_none {
        let remote = says.remove(&project);
        let is_known = !brought_later.contains(&project);
        if let Some(remote) = &remote
            && is_known
            && is_believed(step, device, project, remote, now_called)
        {
            has_repository(step, project, remote)?;
            continue;
        }
        if remote.is_none() {
            continue;
        }
        let state = step.mine::<State>();
        let mut by = state.said.get(&project).cloned().unwrap_or_default();
        let its = by.entry(device).or_default();
        let remote = remote.filter(|remote| can_be_asked(remote));
        if its.remote != remote {
            its.remote = remote;
            store::was_said(step, project, by)?;
        }
    }
    Ok(())
}

fn may_say(state: &State, settings: &Settings, device: DeviceId, project: ProjectId) -> bool {
    let made_on = state.made_on.get(&project);
    is_for(settings, device, project) && made_on.is_none_or(|on| *on == device)
}

fn is_believed(
    step: &Step,
    device: DeviceId,
    project: ProjectId,
    remote: &str,
    now_called: NowCalled,
) -> bool {
    let (state, settings) = (step.mine::<State>(), step.settings());
    let said = state.said.get(&project).and_then(|by| by.get(&device));
    may_say(state, settings, device, project)
        && !state.brought_by.contains_key(&project)
        && !is_a_question(step, device)
        && !said.is_some_and(|said| said.refuses(remote, now_called))
        && !is_only_for_others(settings, device, remote, now_called)
}

fn has_repository(step: &mut Step, project: ProjectId, remote: &str) -> Result<()> {
    step.edit(|state| {
        if let Some(its) = state.projects.get_mut(&project) {
            its.remote = Some(remote.to_owned());
        }
        Ok(())
    })
}

pub(super) fn is_asked_later(
    step: &mut Step,
    project: ProjectId,
    device: DeviceId,
    remote: String,
) -> Result<()> {
    if !can_be_asked(&remote) {
        return Ok(());
    }
    let said = Said {
        remote: Some(remote),
        ..Said::default()
    };
    store::was_said(step, project, [(device, said)].into())
}

pub(super) fn to_look_up(view: &View, asked: &ConfirmRepository) -> Vec<String> {
    let projects = &view.index().state.projects;
    let its = projects.get(&asked.project);
    let has_none = its.is_some_and(|its| its.remote.is_none());
    let Some(asked) = github_repository(&asked.remote).filter(|_| has_none) else {
        return vec![];
    };
    let all = projects.values().filter_map(|its| its.remote.as_deref());
    let mut names: Vec<_> = all.filter_map(github_repository).collect();
    names.push(asked);
    names
}

pub(super) fn confirm(
    step: &mut Step,
    asked: &ConfirmRepository,
    now_called: NowCalled,
) -> Result<()> {
    let ConfirmRepository { project, remote } = asked;
    let (state, settings) = (step.mine::<State>(), step.settings());
    let its = settings.projects.get(project);
    let its = its.ok_or(CantSet::Gone("project"))?;
    if its.is_for_chats {
        return Err(CantSet::is_for_chats().into());
    }
    let name = its.name.clone();
    match &its.remote {
        Some(its) if same_remote(its, remote) => return Ok(()),
        Some(_) => return Err(refused(format!("{name} has another repository already"))),
        None => {}
    }
    let by = state.said.get(project).into_iter().flatten();
    let says_so = |(device, said): (&DeviceId, &Said)| {
        let may = is_in(settings, *device) && may_say(state, settings, *device, *project);
        may && said.remote.as_ref() == Some(remote)
    };
    if !by.into_iter().any(says_so) {
        let why = format!("no device says that about {name} anymore");
        return Err(refused(why));
    }
    if let Some(other) = who_has(settings, remote, *project, now_called) {
        let other = &settings.projects[&other].name;
        return Err(refused(format!("{other} has that repository already")));
    }
    has_repository(step, *project, remote)?;
    step.log(format!("set where {name} is cloned from"));
    Ok(())
}

pub(super) fn refuse(
    step: &mut Step,
    asked: &RefuseRepository,
    now_called: NowCalled,
) -> Result<()> {
    let RefuseRepository {
        project,
        device,
        remote,
    } = asked;
    let settings = step.settings();
    let its = settings.projects.get(project);
    let its = its.ok_or(CantSet::Gone("project"))?;
    let on = settings.devices.get(device);
    let on = on.ok_or(CantSet::Gone("device"))?;
    if its.remote.is_some() {
        return Ok(());
    }
    let line = format!(
        "said {} isn't what {} says on {}",
        its.name, remote, on.name
    );
    let state = step.mine::<State>();
    let mut by = state.said.get(project).cloned().unwrap_or_default();
    let Some(said) = by.get_mut(device) else {
        return Err(refused(format!("{} doesn't say that anymore", on.name)));
    };
    if said.refuses(remote, now_called) {
        return Ok(());
    }
    if said.remote.as_ref() != Some(remote) {
        return Err(refused(format!("{} doesn't say that anymore", on.name)));
    }
    said.refused.push(remote.clone());
    store::was_said(step, *project, by)?;
    step.log(line);
    Ok(())
}

fn refused(why: String) -> GatewayError {
    GatewayError::Worker(why.into())
}

fn to_confirm(index: &Index, state: &State, now_called: NowCalled) -> Vec<RepositoryToConfirm> {
    let settings = &index.state;
    let is_asked = |project: &ProjectId| {
        let its = settings.projects.get(project);
        its.is_some_and(|its| its.remote.is_none() && !its.is_for_chats)
    };
    let all = state.said.iter().filter(|(project, _)| is_asked(project));
    let all = all.flat_map(|(project, by)| by.iter().map(move |(on, said)| (*project, *on, said)));
    all.filter(|(project, device, _)| {
        is_in(settings, *device) && may_say(state, settings, *device, *project)
    })
    .filter_map(|(project, device, said)| {
        let remote = said.asks(now_called)?.to_owned();
        let had_by = who_has(settings, &remote, project, now_called);
        Some(RepositoryToConfirm {
            project,
            device,
            remote,
            had_by,
        })
    })
    .collect()
}

pub fn follow(view: &mut View) {
    let now_called = |name: &str| view.github().now_called(name);
    let repositories = to_confirm(view.index(), view.mine(), &now_called);
    if view.index().repositories_to_confirm != repositories {
        view.show(News::RepositoriesToConfirm { repositories });
    }
}
