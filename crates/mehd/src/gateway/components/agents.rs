mod adding;
mod chatgpt;
mod leftover;
mod profiles;
mod requests;
mod store;
#[cfg(test)]
mod tests;
mod tried;

pub use chatgpt::{
    Error as ChatGptError, OpenAi, finish_before_v2, keep_unsaved, renew_now,
    start as start_chatgpt, token_to_lend,
};
pub use leftover::sets_up;
#[cfg(test)]
pub use leftover::{have_some_leftover, is_leftover};
pub use profiles::{add_profiles, brings_profiles, fit};
pub use requests::routes;

use crate::gateway::{Result, Step, View, base::Tx};
use meh_link::{
    api::{
        News, WorkerInfo,
        agents::{ModelsOf, ModelsSaid, Offered},
    },
    place,
    release::Version,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Harness, Model},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

use chatgpt::ChatGpt;
use leftover::Leftover;
pub use store::{MODELS, a_key_of_its_own_for_each_profile};
use tried::Tried;
pub use tried::{key_works, takes_what_works};

const MOST_MODELS: usize = 100;
const MOST_EFFORTS: usize = 20;
const LONGEST_ID: usize = 200;
const LONGEST_NAME: usize = 80;
const LONGEST_DESCRIPTION: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    leftover: Leftover,
    said: BTreeMap<ProfileId, SaidBy>,
    tried: Vec<Tried>,
    chatgpt: ChatGpt,
}

type SaidBy = BTreeMap<DeviceId, Said>;

#[derive(Clone, Debug, PartialEq)]
struct Said {
    is: ModelsSaid,
    as_of_ms: u64,
}

struct Change {
    device: DeviceId,
    profile: ProfileId,
    said: Option<Said>,
}

pub fn load(tx: &Tx, openai: OpenAi) -> Result<State> {
    Ok(State {
        leftover: Leftover::load(tx)?,
        said: store::models(tx)?,
        tried: vec![],
        chatgpt: ChatGpt::at(openai),
    })
}

pub fn show(view: &mut View) {
    let all = view.mine::<State>().said.iter();
    let all: Vec<_> = all.map(|(id, by)| (*id, merged(by))).collect();
    for (profile, models) in all {
        view.show(News::Models { profile, models });
    }
    chatgpt::follow(view);
}

pub fn follow(view: &mut View) {
    leftover::follow(view);
    chatgpt::follow(view);
}

pub fn connected(view: &mut View, worker: DeviceId) {
    leftover::is_linked_anew(view, worker);
}

pub fn has_said_what_it_has(view: &mut View, worker: DeviceId) {
    leftover::has_said_what_it_has(view, worker);
}

pub fn heard(step: &mut Step, worker: DeviceId, now: &WorkerInfo) -> Result<()> {
    leftover::heard(step, worker, now)
}

pub fn is_set_up_again(step: &mut Step, worker: DeviceId, of: Harness) -> Result<()> {
    leftover::is_set_up_again(step, worker, of)
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    leftover::replace_device(step, old, new)?;
    tried::forget(step, &[old]);
    chatgpt::forget(step, &[old]);
    models_forgotten(step, &[old], &[])
}

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    leftover::forget(step, devices, profiles)?;
    tried::forget(step, devices);
    chatgpt::forget(step, devices);
    models_forgotten(step, devices, profiles)
}

pub fn models_said(
    step: &mut Step,
    device: DeviceId,
    said: BTreeMap<ProfileId, ModelsSaid>,
    now_ms: u64,
) -> Result<()> {
    let is_its = |id: &ProfileId| place::could_use(step.settings(), device, *id);
    let said = said.into_iter().filter(|(id, _)| is_its(id));
    let mut said: BTreeMap<_, _> = said
        .filter_map(|(id, its)| Some((id, cleaned(its)?)))
        .collect();
    let mut changes = vec![];
    for (profile, by) in &step.mine::<State>().said {
        let Some(before) = by.get(&device) else {
            continue;
        };
        match said.get(profile) {
            Some(now) if *now == before.is => drop(said.remove(profile)),
            Some(_) => {}
            None => changes.push(Change {
                device,
                profile: *profile,
                said: None,
            }),
        }
    }
    changes.extend(said.into_iter().map(|(profile, is)| Change {
        device,
        profile,
        said: Some(Said {
            is,
            as_of_ms: now_ms,
        }),
    }));
    make(step, changes)
}

fn models_forgotten(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    let mut changes = vec![];
    for (profile, by) in &step.mine::<State>().said {
        let is_gone = |id: &&DeviceId| devices.contains(id) || profiles.contains(profile);
        changes.extend(by.keys().filter(is_gone).map(|device| Change {
            device: *device,
            profile: *profile,
            said: None,
        }));
    }
    make(step, changes)
}

fn make(step: &mut Step, changes: Vec<Change>) -> Result<()> {
    let mut next: BTreeMap<ProfileId, SaidBy> = BTreeMap::new();
    for Change {
        device,
        profile,
        said,
    } in changes
    {
        store::put_models(step.tx(), device, profile, said.as_ref())?;
        let before = &step.mine::<State>().said;
        let by = next.entry(profile);
        let by = by.or_insert_with(|| before.get(&profile).cloned().unwrap_or_default());
        match said {
            Some(said) => drop(by.insert(device, said)),
            None => drop(by.remove(&device)),
        }
    }
    for (profile, by) in &next {
        let (profile, models) = (*profile, merged(by));
        if step.index().models.get(&profile) != models.as_ref() {
            step.show(News::Models { profile, models });
        }
    }
    step.change(|state: &mut State| {
        state.said.extend(next);
        state.said.retain(|_, by| !by.is_empty());
    });
    Ok(())
}

fn merged(by: &SaidBy) -> Option<ModelsOf> {
    let mut newest_first: Vec<_> = by.iter().collect();
    newest_first.sort_by_key(|(device, said)| {
        let version = said.is.agent.parse::<Version>().ok();
        Reverse((version, said.as_of_ms, **device))
    });
    let mut all: Vec<Model> = vec![];
    for (at, (_, said)) in newest_first.iter().enumerate() {
        for model in &said.is.models {
            if all.iter().any(|known| known.id == model.id) {
                continue;
            }
            all.push(match at {
                0 => model.clone(),
                _ => Model {
                    is_default: false,
                    is_older: true,
                    ..model.clone()
                },
            });
        }
    }
    let said_by: BTreeSet<_> = by.keys().copied().collect();
    let offered = |model: Model| {
        let has_it = |said: &Said| said.is.models.iter().any(|its| its.id == model.id);
        let on = by.iter().filter(|(_, said)| has_it(said));
        let on: BTreeSet<_> = on.map(|(device, _)| *device).collect();
        let only_on = (on != said_by).then_some(on);
        Offered { model, only_on }
    };
    let all: Vec<_> = all.into_iter().map(offered).collect();
    (!all.is_empty()).then_some(ModelsOf { said_by, all })
}

fn cleaned(said: ModelsSaid) -> Option<ModelsSaid> {
    let is_usable = |id: &str| {
        let fits = id.len() <= LONGEST_ID && !id.contains(char::is_control);
        fits && !id.trim().is_empty()
    };
    let mut models: Vec<Model> = vec![];
    for model in said.models {
        if models.len() == MOST_MODELS {
            break;
        }
        if !is_usable(&model.id) || models.iter().any(|known| known.id == model.id) {
            continue;
        }
        let name = words(&model.name, LONGEST_NAME);
        let efforts = model.efforts.into_iter().filter(|its| is_usable(its));
        let efforts: Vec<_> = efforts.take(MOST_EFFORTS).collect();
        models.push(Model {
            name: if name.is_empty() {
                words(&model.id, LONGEST_NAME)
            } else {
                name
            },
            description: words(&model.description, LONGEST_DESCRIPTION),
            default_effort: model.default_effort.filter(|its| efforts.contains(its)),
            efforts,
            ..model
        });
    }
    let agent = words(&said.agent, LONGEST_NAME);
    (!models.is_empty()).then_some(ModelsSaid { agent, models })
}

fn words(said: &str, longest: usize) -> String {
    let said = said.replace(char::is_control, " ");
    said.trim().chars().take(longest).collect()
}
