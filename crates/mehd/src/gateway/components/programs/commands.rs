#[cfg(test)]
mod tests;

use super::{
    Followed, Program, State,
    finding::{From, Newest},
};
use crate::{
    gateway::{
        Result, Step, View,
        base::{
            kept::{KeptKind, keep},
            work::Asking,
        },
    },
    now_ms,
};
use meh_link::{
    api::News,
    release::Version,
    shared::{self, NewerCommand, is_kept_for, is_newer_than, kept_for, setting::CantSet},
};
use meh_proto::extension::{Command, ExtensionId, ours_in};
use std::collections::{BTreeMap, BTreeSet};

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

fn waiting(view: &View) -> BTreeMap<String, String> {
    let (known, state) = (view.mine::<State>(), &view.index().state);
    if !state.no_updates || known.waiting.is_empty() {
        return BTreeMap::new();
    }
    let all = brought(state).into_iter();
    let all = all.filter_map(|(name, command)| {
        let its = that_waits(known, state, &name, &command)?;
        Some((name, its.version.clone()))
    });
    all.collect()
}

fn that_waits<'a>(
    known: &'a State,
    state: &shared::State,
    name: &str,
    command: &Command,
) -> Option<&'a NewerCommand> {
    let its = Followed::of(name, command)?;
    let waits = known.waiting.get(&kept_for(name, command)?)?;
    let used = state.newest_of(name, command.clone());
    let is_newer = is_newer_than(&waits.version, used.version());
    let is_held_back = its.is_past(known, waits.version.parse().ok());
    (is_newer && !is_held_back).then_some(waits)
}

pub(super) fn show(view: &mut View) {
    let newest_commands = waiting(view);
    if view.index().newest_commands != newest_commands {
        view.show(News::NewestCommands { newest_commands });
    }
}

pub(super) fn to_take(view: &View) -> Vec<Followed> {
    let (known, state) = (view.mine::<State>(), &view.index().state);
    if state.no_updates || known.waiting.is_empty() {
        return vec![];
    }
    let mut all = followed(state);
    all.retain(|_, its| match &its.program {
        Program::Command { kept_as, .. } => known.waiting.contains_key(kept_as),
        Program::Agent(_) => false,
    });
    all.into_values().collect()
}

pub fn look_now(view: &mut View) -> Vec<Asking> {
    let all = followed(&view.index().state).into_values();
    view.work(|work| {
        let asked = all.map(|its| work.now(&its.key(), now_ms()));
        asked.collect()
    })
}

pub(super) fn found(state: &shared::State, kept_as: &str) -> Option<Version> {
    state.newer_commands.get(kept_as)?.version.parse().ok()
}

fn is_taken_by_itself(step: &Step, name: &str) -> bool {
    let (known, state) = (step.mine::<State>(), step.settings());
    if !state.no_updates {
        return true;
    }
    let its = brought(state).remove(name);
    let its = its.and_then(|command| Some((Followed::of(name, &command)?, command)));
    let is_fine = its.is_some_and(|(its, command)| {
        is_found(state, name, &command) && !its.is_past(known, its.found(known, state))
    });
    !is_fine
}

pub(super) fn keeps(
    step: &mut Step,
    name: &str,
    kept_as: &str,
    newest: Option<Newest>,
) -> Result<()> {
    let newest = newest.map(|Newest { version, get, .. }| NewerCommand { version, get });
    if is_taken_by_itself(step, name) {
        uses(step, name, kept_as, newest)
    } else {
        waits(step, name, kept_as, newest)
    }
}

fn uses(step: &mut Step, name: &str, kept_as: &str, newest: Option<NewerCommand>) -> Result<()> {
    step.edit(|state| {
        let all = &mut state.newer_commands;
        all.retain(|kept, _| !is_kept_for(kept, name));
        all.extend(newest.map(|newest| (kept_as.to_owned(), newest)));
        Ok(())
    })?;
    waits(step, name, kept_as, None)
}

fn waits(step: &mut Step, name: &str, kept_as: &str, newest: Option<NewerCommand>) -> Result<()> {
    let state = step.settings();
    let brought = brought(state);
    let newest = newest.filter(|newest| {
        let its = brought.get(name).cloned();
        let used = its.map(|its| state.newest_of(name, its));
        used.is_some_and(|used| is_newer_than(&newest.version, used.version()))
    });
    let still: BTreeSet<_> = brought
        .iter()
        .filter(|(its, _)| *its != name)
        .filter_map(|(name, its)| kept_for(name, its))
        .collect();
    let before = &step.mine::<State>().waiting;
    let mut now = before.clone();
    now.retain(|kept, _| still.contains(kept));
    now.extend(newest.map(|newest| (kept_as.to_owned(), newest)));
    if *before == now {
        return Ok(());
    }
    for gone in before.keys().filter(|kept| !now.contains_key(*kept)) {
        keep(step.tx(), KeptKind::WaitingCommand, gone, None::<&()>)?;
    }
    if let Some(its) = now.get(kept_as) {
        keep(step.tx(), KeptKind::WaitingCommand, &kept_as, Some(its))?;
    }
    step.change(move |state: &mut State| state.waiting = now);
    step.is_followed_anyway();
    Ok(())
}

pub(super) fn update(step: &mut Step, name: &str) -> Result<()> {
    let (known, state) = (step.mine::<State>(), step.settings());
    let command = brought(state)
        .remove(name)
        .ok_or(CantSet::Gone("command"))?;
    let Some(newest) = that_waits(known, state, name, &command).cloned() else {
        return Ok(());
    };
    let kept_as = kept_for(name, &command).ok_or(CantSet::Gone("command"))?;
    step.log(format!("updated the {name} command to {}", newest.version));
    uses(step, name, &kept_as, Some(newest))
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
