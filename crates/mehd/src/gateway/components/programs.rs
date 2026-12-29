mod agents;
mod commands;
mod finding;
mod github_release;
mod requests;

use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::{
            Tx,
            stored_values::{ValueKind, load_all},
            work::{Did, Every, Job, Next},
        },
    },
    log_error,
};
use finding::{From, Said};
use meh_daemon_common::agent_releases::{ReleaseSources, release_policy::ReleasePolicy};
use meh_link::{
    api::work::{Key, Kind},
    release::Version,
    shared::{self, NewerCommands},
};
use meh_proto::profile::Harness;
use std::{collections::BTreeMap, time::Duration};

#[cfg(test)]
pub use agents::newest_is;
pub use agents::{check_all as check_agents, file as agent_file, tell};
pub use commands::look_now as look_for_commands;
pub use requests::routes;

const EVERY: Every = Every {
    open: Some(Duration::from_secs(60 * 60)),
    closed: Some(Duration::from_secs(6 * 60 * 60)),
};
const LONGEST_LOOK: Duration = Duration::from_secs(2 * 60);

#[derive(Clone, Debug, PartialEq)]
enum Program {
    Agent(Harness),
    Command { name: String, kept_as: String },
}

#[derive(Clone, Debug, PartialEq)]
struct Followed {
    program: Program,
    from: From,
    mark: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Most {
    pub agents: BTreeMap<Harness, Version>,
    pub commands: BTreeMap<String, Version>,
}

pub struct State {
    sources: ReleaseSources,
    agents: agents::Known,
    waiting: NewerCommands,
    most: Most,
}

pub fn load(tx: &Tx, sources: ReleaseSources) -> Result<State> {
    Ok(State {
        sources,
        agents: agents::Known::load(tx)?,
        waiting: load_all(tx, ValueKind::WaitingCommand)?,
        most: Most::default(),
    })
}

impl Most {
    fn of(&self, program: &Program) -> Option<Version> {
        match program {
            Program::Agent(of) => self.agents.get(of),
            Program::Command { name, .. } => self.commands.get(name),
        }
        .copied()
    }
}

impl Followed {
    fn key(&self) -> Key {
        Key::new(Kind::Programs, &*self.mark)
    }

    fn as_it_is_in(&self, state: &shared::State) -> Option<Self> {
        match &self.program {
            Program::Agent(of) => agents::followed(state, *of),
            Program::Command { name, .. } => commands::followed(state).remove(name),
        }
    }

    fn found(&self, state: &State, settings: &shared::State) -> Option<Version> {
        match &self.program {
            Program::Agent(of) => state.agents.version(*of, &self.mark),
            Program::Command { kept_as, .. } => commands::found(settings, kept_as),
        }
    }

    fn known(&self, state: &State, settings: &shared::State) -> Vec<Version> {
        let waits = match &self.program {
            Program::Agent(_) => None,
            Program::Command { kept_as, .. } => state.waiting.get(kept_as),
        };
        let waits = waits.and_then(|its| its.version.parse().ok());
        self.found(state, settings)
            .into_iter()
            .chain(waits)
            .collect()
    }

    fn is_past(&self, state: &State, found: Option<Version>) -> bool {
        let most = state.most.of(&self.program);
        let since = self.from.since().and_then(|its| its.parse().ok());
        found != since && found.zip(most).is_some_and(|(found, most)| found > most)
    }

    fn keeps(&self, step: &mut Step, said: &Said, is_asked_for: bool) -> Result<()> {
        if self.as_it_is_in(step.settings()).as_ref() != Some(self) {
            return Ok(());
        }
        let state = step.mine::<State>();
        let policy = ReleasePolicy {
            max_version: state.most.of(&self.program),
            accepted_versions: self.known(state, step.settings()),
            is_requested: is_asked_for,
            now_ms: step.now_ms(),
        };
        let newest = said.newest(&self.from, policy)?;
        match &self.program {
            Program::Agent(of) => agents::keeps(step, *of, &self.mark, newest),
            Program::Command { name, kept_as } => commands::keeps(step, name, kept_as, newest),
        }
    }
}

fn all(view: &View) -> Vec<Followed> {
    let state = &view.index().state;
    let agents = agents::used(view).into_iter();
    let agents = agents.filter_map(|of| agents::followed(state, of));
    let commands = commands::followed(state).into_values();
    agents.chain(commands).collect()
}

pub fn follow(view: &mut View) {
    agents::show(view);
    commands::show(view);
    let all = all(view);
    let to_take: Vec<_> = commands::to_take(view).iter().map(Followed::key).collect();
    view.work(|work| {
        let keys = all.iter().map(Followed::key).collect();
        work.keep_only(Kind::Programs, &keys);
        for its in all {
            let job = Job {
                key: its.key(),
                every: EVERY,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, move |gateway, _| look(gateway, its.clone()));
        }
        to_take.iter().for_each(|key| work.there_is_more(key));
    });
}

async fn look(gateway: Gateway, its: Followed) -> Did {
    let (sources, github, systems) = gateway.with(|core| {
        let view = core.view();
        let workers = view.index().workers.values();
        let systems = workers.filter_map(|info| info.system()).collect();
        let sources = view.mine::<State>().sources.clone();
        (sources, view.github().clone(), systems)
    });
    let said = its.from.asks(&sources, &github, systems).await;
    let looked = gateway.with(|core| {
        let is_asked_for = core.view().work(|work| work.is_asked_for(&its.key()));
        let said = said?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            its.keeps(step, &said, is_asked_for)
        })
    });
    if let Program::Agent(of) = its.program {
        let why = looked.as_ref().err().map(ToString::to_string);
        gateway.with(|core| agents::looked(&mut core.view(), of, &its.mark, why));
    }
    looked?;
    Ok(Next::Usual)
}

pub fn hold_back(gateway: &Gateway, most: Most) {
    gateway.with(|core| {
        let mut view = core.view();
        let before = std::mem::replace(&mut view.mine_mut::<State>().most, most);
        let (state, settings) = (view.mine::<State>(), &view.index().state);
        let commands = commands::followed(settings).into_values();
        let agents = agents::used(&view).into_iter();
        let agents = agents.filter_map(|of| agents::followed(settings, of));
        let is_free_again = |its: &Followed| {
            let now = state.most.of(&its.program);
            now.is_none() && before.of(&its.program).is_some()
        };
        let has_to_look = |its: &Followed| {
            let known = its.known(state, settings);
            let is_past = || known.iter().any(|known| its.is_past(state, Some(*known)));
            its.from.since().is_some() && (is_free_again(its) || is_past())
        };
        let again: Vec<_> = agents.chain(commands).filter(has_to_look).collect();
        let past = commands::past(settings, &state.most.commands);
        if !past.is_empty() {
            let taken_back = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                commands::takes_back(step, &past)
            });
            log_error("couldn't hold back a command", taken_back);
        }
        let mut view = core.view();
        follow(&mut view);
        view.work(|work| again.iter().for_each(|its| work.again(&its.key())));
    });
}
