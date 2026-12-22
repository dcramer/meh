#[cfg(test)]
mod tests;

use super::State;
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::work::{Asking, Did, Every, Job, Next},
        shared::trouble::Trouble,
    },
    log_error, now_ms,
};
use meh_link::{
    api::work::{Key, Kind},
    release::Version,
    shared::{self, NewerCommand, is_newer_than},
};
use meh_proto::{
    extension::{Command, Download, ExtensionId, is_own, ours_in},
    words::read_time,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);
const OLD_ENOUGH: Duration = Duration::from_secs(3 * 24 * 60 * 60);
const GITHUB: &str = "https://github.com/";
const DOWNLOADS: &str = "/releases/download/";
const PACKED: &str = ".gz";

type Releases<'a> = &'a [Value];

struct Published<'a> {
    repository: &'a str,
    before: &'a str,
    after: &'a str,
}

fn tag_in<'a>(url: &'a str, repository: &str) -> Option<&'a str> {
    let its = url.strip_prefix(GITHUB)?.strip_prefix(repository)?;
    let (tag, _) = its.strip_prefix(DOWNLOADS)?.split_once('/')?;
    Some(tag)
}

impl<'a> Published<'a> {
    fn of(command: &'a Command) -> Option<Self> {
        let mut all = command.downloads().values().map(|its| {
            let at = its.url.strip_prefix(GITHUB)?;
            let (repository, _) = at.split_once(DOWNLOADS)?;
            let tag = tag_in(&its.url, repository)?;
            Some((repository, tag))
        });
        let (repository, tag) = all.next()??;
        let is_there_too = all.all(|its| its == Some((repository, tag)));
        let (before, after) = tag.split_once(command.version())?;
        is_there_too.then_some(Self {
            repository,
            before,
            after,
        })
    }

    fn version_of(&self, release: &'a Value) -> Option<&'a str> {
        let mut assets = release["assets"].as_array()?.iter();
        let url = assets.next()?["browser_download_url"].as_str()?;
        let tag = tag_in(url, self.repository)?;
        tag.strip_prefix(self.before)?.strip_suffix(self.after)
    }
}

fn sums(release: &Value) -> BTreeMap<&str, &str> {
    let assets = release["assets"].as_array().into_iter().flatten();
    let sums = assets.filter_map(|asset| {
        let sum = asset["digest"].as_str()?.strip_prefix("sha256:")?;
        Some((asset["browser_download_url"].as_str()?, sum))
    });
    sums.collect()
}

fn downloads(
    command: &Command,
    version: &str,
    release: &Value,
) -> Option<BTreeMap<String, Download>> {
    let sums = sums(release);
    let all = command.downloads().iter().map(|(system, shipped)| {
        let now = |text: &str| text.replace(command.version(), version);
        let whole = now(&shipped.url);
        let packed = format!("{whole}{PACKED}");
        let is_smaller = shipped.packed().is_none() && sums.contains_key(&*packed);
        let url = if is_smaller { packed } else { whole };
        let sha256 = (*sums.get(&*url)?).to_owned();
        let file = shipped.file.as_deref().map(now);
        Some((system.clone(), Download { url, sha256, file }))
    });
    all.collect()
}

fn newest(
    command: &Command,
    releases: Releases,
    most: Option<Version>,
    now_ms: u64,
) -> Result<Option<NewerCommand>, Trouble> {
    let published = Published::of(command);
    let its = published.iter().flat_map(|published| {
        let all = releases.iter();
        all.filter_map(|release| Some((published.version_of(release)?, release)))
    });
    let its: Vec<_> = its.collect();
    if its.is_empty() {
        let why = "none of its releases are where this meh looks for them";
        return Err(Trouble::Refused(why.to_owned()));
    }
    let oldest_ms = now_ms.saturating_sub(OLD_ENOUGH.as_millis() as u64);
    let is_ready = |release: &Value| {
        let published = release["published_at"].as_str().and_then(read_time);
        let is_finished = release["draft"] == false && release["prerelease"] == false;
        is_finished && published.is_some_and(|at| at <= oldest_ms)
    };
    let newer = its.into_iter().filter_map(|(version, release)| {
        let its: Version = version.parse().ok()?;
        let is_held_back = most.is_some_and(|most| its > most);
        let may = is_newer_than(version, command.version()) && !is_held_back && is_ready(release);
        let get = downloads(command, version, release).filter(|_| may)?;
        let version = version.to_owned();
        Some((its, NewerCommand { version, get }))
    });
    let newest = newer.max_by_key(|(version, _)| *version);
    Ok(newest.map(|(_, newest)| newest))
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
            state.whose_command(name) == Some(extension) && Published::of(command).is_some()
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
                every: Every {
                    open: Some(EVERY),
                    closed: Some(EVERY),
                },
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
    let Some(published) = Published::of(&command) else {
        return Ok(Next::Usual);
    };
    let releases = github.releases(published.repository).await?;
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let most = step.mine::<State>().newest_commands.get(&name).copied();
            let newest = newest(&command, &releases, most, step.now_ms())?;
            step.edit(|state| {
                match newest {
                    Some(newest) => drop(state.newer_commands.insert(name, newest)),
                    None => drop(state.newer_commands.remove(&name)),
                }
                Ok(())
            })
        })
    })?;
    Ok(Next::Usual)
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
