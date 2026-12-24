#[cfg(test)]
mod tests;

use super::State;
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::work::{Asking, Did, Every, Job, Next},
        shared::trouble::Trouble,
    },
    install::{
        npm::Lists,
        published::{Rule, newest},
    },
    log_error, now_ms,
};
use meh_link::{
    api::work::{Key, Kind},
    release::Version,
    shared::{self, NewerCommand, is_kept_for, kept_for},
};
use meh_proto::extension::{AtNpm, Command, ExtensionId, ours_in};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const EVERY: Every = Every {
    open: Some(Duration::from_secs(60 * 60)),
    closed: Some(Duration::from_secs(6 * 60 * 60)),
};
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);

fn looked_for_as(name: &str, command: &Command) -> Option<String> {
    let kept_as = kept_for(name, command)?;
    Some(format!("{kept_as} {}", command.version()))
}

fn key(which: &str) -> Key {
    Key::new(Kind::NewerCommands, which)
}

fn is_found(state: &shared::State, name: &str, command: &Command) -> bool {
    let its = state.newest_of(name, command.clone());
    its.github().is_none()
}

fn followed(state: &shared::State) -> BTreeMap<String, Command> {
    let mut all = BTreeMap::new();
    for (id, kept) in &state.extensions {
        let extension = id.parse::<ExtensionId>().ok();
        let used = extension.filter(|its| state.drawn_for(*its).is_some());
        let Some((extension, ours)) = used.zip(ours_in(&kept.manifest).ok()) else {
            continue;
        };
        let its = ours.commands.into_iter().filter(|(name, command)| {
            state.whose_command(name) == Some(extension) && command.is_followed_at().is_some()
        });
        all.extend(its);
    }
    all
}

fn looks_for(state: &shared::State) -> BTreeSet<String> {
    let all = followed(state).into_iter();
    let all = all.filter(|(name, its)| !state.no_updates || !is_found(state, name, its));
    all.filter_map(|(name, its)| looked_for_as(&name, &its))
        .collect()
}

pub(super) fn look_now(view: &mut View) -> Vec<Asking> {
    let all = looks_for(&view.index().state);
    view.work(|work| {
        let asked = all.iter().map(|which| work.now(&key(which), now_ms()));
        asked.collect()
    })
}

pub(super) fn follow(view: &mut View) {
    let all = looks_for(&view.index().state);
    view.work(|work| {
        let keys = all.iter().map(|which| key(which)).collect();
        work.keep_only(Kind::NewerCommands, &keys);
        for key in keys {
            let job = Job {
                key,
                every: EVERY,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, look);
        }
    });
}

enum Said {
    ByNpm(Lists),
    ByGitHub(Vec<Value>),
}

impl Said {
    fn newest(&self, command: &Command, rule: Rule) -> Result<Option<NewerCommand>, String> {
        let at_npm = command.npm().map(AtNpm::packages);
        match (self, at_npm, command.github()) {
            (Self::ByNpm(lists), Some(packages), _) => {
                let newest = lists.newest(&packages, command.version(), rule);
                Ok(newest.map(|version| NewerCommand {
                    version: version.to_string(),
                    get: BTreeMap::new(),
                }))
            }
            (Self::ByGitHub(releases), _, Some(github)) => {
                newest(command, github, releases, rule).map(Some)
            }
            _ => Ok(None),
        }
    }
}

async fn look(gateway: Gateway, which: String) -> Did {
    let (its, github, npm) = gateway.with(|core| {
        let view = core.view();
        let mut all = followed(&view.index().state).into_iter();
        let its = all.find(|(name, its)| looked_for_as(name, its).as_ref() == Some(&which));
        let npm = view.mine::<State>().npm.clone();
        (its, view.github().clone(), npm)
    });
    let Some((name, command)) = its else {
        return Ok(Next::Usual);
    };
    let said = match (command.npm(), command.github()) {
        (Some(at_npm), _) => {
            let lists = npm.lists(&at_npm.packages()).await;
            Said::ByNpm(lists.map_err(|error| Trouble::Refused(error.to_string()))?)
        }
        (None, Some(its)) => Said::ByGitHub(github.releases(its.repository()).await?),
        (None, None) => return Ok(Next::Usual),
    };
    gateway.with(|core| {
        let mut view = core.view();
        let is_asked_for = view.work(|work| work.is_asked_for(&key(&which)));
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            if followed(step.settings()).get(&name) != Some(&command) {
                return Ok(());
            }
            let Some(kept_as) = kept_for(&name, &command) else {
                return Ok(());
            };
            let known = step.settings().newer_commands.get(&kept_as);
            let rule = Rule {
                most: step.mine::<State>().newest_commands.get(&name).copied(),
                known: known.and_then(|its| its.version.parse().ok()),
                is_asked_for,
                now_ms: step.now_ms(),
            };
            let newest = said.newest(&command, rule).map_err(Trouble::Refused)?;
            step.edit(|state| {
                let all = &mut state.newer_commands;
                all.retain(|kept, _| !is_kept_for(kept, &name));
                all.extend(newest.map(|newest| (kept_as, newest)));
                Ok(())
            })
        })?;
        Ok(Next::Usual)
    })
}

pub fn hold_back(gateway: &Gateway, most: BTreeMap<String, Version>) {
    gateway.with(|core| {
        let mut view = core.view();
        let state = &view.index().state;
        let followed = followed(state);
        let past = state.newer_commands.iter().filter_map(|(kept, its)| {
            let version = its.version.parse::<Version>().ok();
            let (name, _) = most
                .iter()
                .find(|(name, most)| is_kept_for(kept, name) && version > Some(**most))?;
            let shipped = followed.get(name).map(Command::version);
            (shipped != Some(&*its.version)).then(|| name.clone())
        });
        let past: BTreeSet<_> = past.collect();
        view.mine_mut::<State>().newest_commands = most;
        if past.is_empty() {
            return;
        }
        let taken_back = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                let is_past = |kept: &str| past.iter().any(|name| is_kept_for(kept, name));
                state.newer_commands.retain(|kept, _| !is_past(kept));
                Ok(())
            })
        });
        log_error("couldn't hold back a command", taken_back);
        let mut view = core.view();
        let again = past.iter().filter_map(|name| {
            let command = followed.get(name)?;
            looked_for_as(name, command)
        });
        let again: Vec<_> = again.collect();
        view.work(|work| again.iter().for_each(|which| work.again(&key(which))));
    });
}
