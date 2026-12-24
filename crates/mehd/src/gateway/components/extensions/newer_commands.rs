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
use meh_proto::extension::{AtNpm, Command, ExtensionId, is_own, ours_in};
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

fn key(command: &str) -> Key {
    Key::new(Kind::NewerCommands, command)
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
            let is_published = !is_own(id) && command.tag().is_some();
            let is_followed = is_published || command.npm().is_some();
            state.whose_command(name) == Some(extension) && is_followed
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

enum Said {
    ByNpm(Lists),
    ByGitHub(Vec<Value>),
}

impl Said {
    fn newest(&self, command: &Command, rule: Rule) -> Result<Option<NewerCommand>, String> {
        let at_npm = command.npm().map(AtNpm::packages);
        match (self, at_npm, command.tag()) {
            (Self::ByNpm(lists), Some(packages), _) => {
                let newest = lists.newest(&packages, command.version(), rule);
                Ok(newest.map(|version| NewerCommand {
                    version: version.to_string(),
                    get: BTreeMap::new(),
                }))
            }
            (Self::ByGitHub(releases), _, Some(tag)) => newest(command, &tag, releases, rule),
            _ => Ok(None),
        }
    }
}

async fn look(gateway: Gateway, name: String) -> Did {
    let (command, github, npm) = gateway.with(|core| {
        let view = core.view();
        let command = followed(&view.index().state).remove(&name);
        let npm = view.mine::<State>().npm.clone();
        (command, view.github().clone(), npm)
    });
    let Some(command) = command else {
        return Ok(Next::Usual);
    };
    let said = match (command.npm(), command.tag()) {
        (Some(at_npm), _) => {
            let lists = npm.lists(&at_npm.packages()).await;
            Said::ByNpm(lists.map_err(|error| Trouble::Refused(error.to_string()))?)
        }
        (None, Some(tag)) => Said::ByGitHub(github.releases(tag.repository).await?),
        (None, None) => return Ok(Next::Usual),
    };
    gateway.with(|core| {
        let mut view = core.view();
        let is_asked_for = view.work(|work| work.is_asked_for(&key(&name)));
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            if followed(step.settings()).get(&name) != Some(&command) {
                return Ok(());
            }
            let kept_as = kept_for(&name, &command);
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
        let newer = view.index().state.newer_commands.iter();
        let past = newer.filter_map(|(kept, its)| {
            let version = its.version.parse::<Version>().ok();
            let (name, _) = most
                .iter()
                .find(|(name, most)| is_kept_for(kept, name) && version > Some(**most))?;
            Some(name.clone())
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
        view.work(|work| past.iter().for_each(|name| work.again(&key(name))));
    });
}
