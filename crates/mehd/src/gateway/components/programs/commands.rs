#[cfg(test)]
mod tests;

use super::{
    Followed, Program, State,
    finding::{From, Newest},
};
use crate::{
    gateway::{Result, Step, View, base::work::Asking},
    now_ms,
};
use meh_link::{
    release::Version,
    shared::{self, NewerCommand, is_kept_for, kept_for},
};
use meh_proto::extension::{Command, ExtensionId, ours_in};
use std::collections::BTreeMap;

impl Followed {
    fn of(name: &str, command: &Command) -> Option<Self> {
        let since = command.version().to_owned();
        let from = match (command.npm().cloned(), command.github().cloned()) {
            (Some(npm), _) => From::Npm { npm, since },
            (None, Some(github)) => From::GitHub { github, since },
            (None, None) => return None,
        };
        let kept_as = kept_for(name, command)?;
        Some(Self {
            from,
            mark: format!("command {kept_as} {}", command.version()),
            program: Program::Command {
                name: name.to_owned(),
                kept_as,
            },
        })
    }
}

fn brought(state: &shared::State) -> BTreeMap<String, Command> {
    let mut all = BTreeMap::new();
    for (id, kept) in &state.extensions {
        let extension = id.parse::<ExtensionId>().ok();
        let used = extension.filter(|its| state.drawn_for(*its).is_some());
        let Some((extension, ours)) = used.zip(ours_in(&kept.manifest).ok()) else {
            continue;
        };
        let its = ours.commands.into_iter();
        all.extend(its.filter(|(name, _)| state.whose_command(name) == Some(extension)));
    }
    all
}

pub(super) fn followed(state: &shared::State) -> BTreeMap<String, Followed> {
    let all = brought(state).into_iter();
    all.filter_map(|(name, its)| {
        let its = Followed::of(&name, &its)?;
        Some((name, its))
    })
    .collect()
}

fn is_found(state: &shared::State, name: &str, command: &Command) -> bool {
    let its = state.newest_of(name, command.clone());
    its.github().is_none()
}

pub(super) fn to_look_for(view: &View) -> Vec<Followed> {
    let (known, state) = (view.mine::<State>(), &view.index().state);
    let all = brought(state).into_iter();
    let all = all.filter_map(|(name, command)| {
        let its = Followed::of(&name, &command)?;
        let is_fine = is_found(state, &name, &command) && !its.is_past(known, state);
        (!state.no_updates || !is_fine).then_some(its)
    });
    all.collect()
}

pub fn look_now(view: &mut View) -> Vec<Asking> {
    let all = to_look_for(view);
    view.work(|work| {
        let asked = all.iter().map(|its| work.now(&its.key(), now_ms()));
        asked.collect()
    })
}

pub(super) fn found(state: &shared::State, kept_as: &str) -> Option<Version> {
    state.newer_commands.get(kept_as)?.version.parse().ok()
}

pub(super) fn keeps(
    step: &mut Step,
    name: &str,
    kept_as: &str,
    newest: Option<Newest>,
) -> Result<()> {
    let newest = newest.map(|Newest { version, get, .. }| NewerCommand { version, get });
    step.edit(|state| {
        let all = &mut state.newer_commands;
        all.retain(|kept, _| !is_kept_for(kept, name));
        all.extend(newest.map(|newest| (kept_as.to_owned(), newest)));
        Ok(())
    })
}

pub(super) fn past(state: &shared::State, most: &BTreeMap<String, Version>) -> Vec<String> {
    let followed = followed(state);
    let is_past = |(name, most): &(&String, &Version)| {
        let since = followed.get(*name).and_then(|its| its.from.since());
        let mut all = state.newer_commands.iter();
        all.any(|(kept, its)| {
            let is_past = || its.version.parse::<Version>().is_ok_and(|its| its > **most);
            is_kept_for(kept, name) && Some(&*its.version) != since && is_past()
        })
    };
    let past = most.iter().filter(is_past);
    past.map(|(name, _)| name.clone()).collect()
}

pub(super) fn takes_back(step: &mut Step, past: &[String]) -> Result<()> {
    step.edit(|state| {
        let is_past = |kept: &str| past.iter().any(|name| is_kept_for(kept, name));
        state.newer_commands.retain(|kept, _| !is_past(kept));
        Ok(())
    })
}
