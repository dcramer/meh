#[cfg(test)]
mod tests;

use super::State;
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::work::{Asking, Did, Every, Job, Next},
        shared::trouble::Trouble,
    },
    install::published::{Rule, newest},
    log_error, now_ms,
};
use meh_link::{
    api::work::{Key, Kind},
    release::Version,
    shared::{self, NewerCommand},
};
use meh_proto::extension::{Command, ExtensionId, Published, Tag, is_own, ours_in};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const EVERY: Every = Every {
    open: Some(Duration::from_secs(60 * 60)),
    closed: Some(Duration::from_secs(6 * 60 * 60)),
};
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);

fn tag_of(command: &Command) -> Option<Tag<'_>> {
    match command.published()? {
        Published::AtGitHub(tag) => Some(tag),
        Published::AtNpm(_) => None,
    }
}

fn key(command: &str) -> Key {
    Key::new(Kind::NewerCommands, command)
}

fn followed(state: &shared::State) -> BTreeMap<String, Command> {
    let mut all = BTreeMap::new();
    for (id, kept) in &state.extensions {
        let extension = id.parse::<ExtensionId>().ok().filter(|_| !is_own(id));
        let used = extension.filter(|its| state.drawn_for(*its).is_some());
        let Some((extension, ours)) = used.zip(ours_in(&kept.manifest).ok()) else {
            continue;
        };
        let its = ours.commands.into_iter().filter(|(name, command)| {
            state.whose_command(name) == Some(extension) && tag_of(command).is_some()
        });
        all.extend(its);
    }
    all
}

pub(super) fn look_now(view: &mut View) -> Vec<Asking> {
    let state = &view.index().state;
    let names = match state.no_updates {
        true => vec![],
        false => followed(state).into_keys().collect(),
    };
    view.work(|work| {
        let asked = names.iter().map(|name| work.now(&key(name), now_ms()));
        asked.collect()
    })
}

pub(super) fn follow(view: &mut View) {
    let state = &view.index().state;
    let followed: BTreeSet<_> = match state.no_updates {
        true => BTreeSet::new(),
        false => followed(state).into_keys().collect(),
    };
    view.work(|work| {
        let keys = followed.iter().map(|name| key(name)).collect();
        work.keep_only(Kind::NewerCommands, &keys);
        for name in followed {
            let job = Job {
                key: key(&name),
                every: EVERY,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, look);
        }
    });
}

async fn look(gateway: Gateway, name: String) -> Did {
    let (command, github) = gateway.with(|core| {
        let view = core.view();
        let command = followed(&view.index().state).remove(&name);
        (command, view.github().clone())
    });
    let Some(command) = command else {
        return Ok(Next::Usual);
    };
    let Some(tag) = tag_of(&command) else {
        return Ok(Next::Usual);
    };
    let releases = github.releases(tag.repository).await?;
    gateway.with(|core| {
        let mut view = core.view();
        let is_asked_for = view.work(|work| work.is_asked_for(&key(&name)));
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let known = step.settings().newer_commands.get(&name);
            let rule = Rule {
                most: step.mine::<State>().newest_commands.get(&name).copied(),
                known: known.and_then(|its| its.version.parse().ok()),
                is_asked_for,
                now_ms: step.now_ms(),
            };
            let newest = newest(&command, &tag, &releases, rule);
            let newest = newest.map_err(Trouble::Refused)?;
            step.edit(|state| {
                match newest {
                    Some(newest) => drop(state.newer_commands.insert(name, newest)),
                    None => drop(state.newer_commands.remove(&name)),
                }
                Ok(())
            })
        })?;
        Ok(Next::Usual)
    })
}

pub fn hold_back(gateway: &Gateway, most: BTreeMap<String, Version>) {
    gateway.with(|core| {
        let mut view = core.view();
        let newer = view.index().state.newer_commands.iter();
        let is_past = |(name, its): &(&String, &NewerCommand)| {
            let version = its.version.parse::<Version>().ok();
            version > most.get(*name).copied().or(version)
        };
        let past: Vec<_> = newer
            .filter(is_past)
            .map(|(name, _)| name.clone())
            .collect();
        view.mine_mut::<State>().newest_commands = most;
        if past.is_empty() {
            return;
        }
        let taken_back = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                state.newer_commands.retain(|name, _| !past.contains(name));
                Ok(())
            })
        });
        log_error("couldn't hold back a command", taken_back);
        let mut view = core.view();
        view.work(|work| past.iter().for_each(|name| work.again(&key(name))));
    });
}
