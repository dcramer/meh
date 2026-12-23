mod adding;
mod chatgpt;
mod leftover;
mod profiles;
mod providers;
mod quotas;
mod requests;
mod shared_models;
mod signing_in;
mod store;
#[cfg(test)]
mod tests;

pub use chatgpt::{Error as ChatGptError, OpenAi, keep_unsaved, renew_now, token_to_lend};
#[cfg(test)]
pub use leftover::{have_some_leftover, is_leftover};
pub use profiles::{brings_profiles, learns_organizations};
pub use providers::{details, threads_changed};
pub use quotas::quota_read;
pub use requests::routes;

use crate::gateway::{Result, Step, View, base::Tx};
use meh_link::{
    api::{
        FoundAccount, Index, News, TerminalChunk, WorkerInfo,
        agents::{ModelsOf, ModelsSaid, Offered},
    },
    place,
    release::Version,
    shared::State as Settings,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness, Model},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

use chatgpt::ChatGpt;
use leftover::Leftover;
use signing_in::SignIns;
pub use signing_in::start as sign_in;
pub use store::{MODELS, a_key_of_its_own_for_each_profile};

const MOST_MODELS: usize = 100;
const MOST_EFFORTS: usize = 20;
const MOST_FOUND: usize = 16;
const LONGEST_ID: usize = 200;
const LONGEST_NAME: usize = 80;
const LONGEST_DESCRIPTION: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    leftover: Leftover,
    said: BTreeMap<ProfileId, SaidBy>,
    lists: providers::Lists,
    credits: providers::Credits,
    limits_asked: providers::LastAsked,
    couldnt_say: BTreeSet<(ProfileId, DeviceId)>,
    found: Vec<FoundModels>,
    chatgpt: ChatGpt,
    sign_ins: SignIns,
}

#[derive(Clone, Debug, PartialEq)]
struct FoundModels {
    device: DeviceId,
    harness: Harness,
    account: Account,
    models: Vec<Model>,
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
        lists: providers::load(tx)?,
        credits: BTreeMap::new(),
        limits_asked: BTreeMap::new(),
        couldnt_say: BTreeSet::new(),
        found: vec![],
        chatgpt: ChatGpt::at(openai),
        sign_ins: SignIns::default(),
    })
}

pub fn show(view: &mut View) {
    models_follow(view);
    chatgpt::follow(view);
}

pub fn models_follow(view: &mut View) -> bool {
    let index = view.index();
    let mine = view.mine::<State>();
    let said = mine.said.iter();
    let now = said.map(|(id, by)| (*id, offered(index, &index.state, *id, by)));
    let changed: Vec<_> = now
        .chain(providers::offered(index, &mine.lists))
        .filter(|(id, models)| index.models.get(id) != models.as_ref())
        .collect();
    let have_changed = !changed.is_empty();
    for (profile, models) in changed {
        view.show(News::Models { profile, models });
    }
    shared_models::follow(view);
    providers::follow(view);
    have_changed
}

pub fn follow(view: &mut View) {
    leftover::follow(view);
    chatgpt::follow(view);
}

pub fn connected(view: &mut View, worker: DeviceId) {
    leftover::is_linked_anew(view, worker);
    signing_in::is_back(view, worker);
}

pub fn has_output(view: &View, device: DeviceId, terminal: &str, chunk: &TerminalChunk) {
    signing_in::has_output(view, device, terminal, chunk);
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
    forget_found(step, &[old]);
    chatgpt::forget(step, &[old]);
    signing_in::forget(step, &[old], &[]);
    models_forgotten(step, &[old], &[])
}

pub fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) -> Result<()> {
    leftover::forget(step, devices, profiles)?;
    quotas::forget(step, profiles)?;
    forget_found(step, devices);
    providers::forget(step)?;
    chatgpt::forget(step, devices);
    signing_in::forget(step, devices, profiles);
    models_forgotten(step, devices, profiles)
}

fn forget_found(step: &mut Step, devices: &[DeviceId]) {
    let found = &step.mine::<State>().found;
    if found.iter().any(|its| devices.contains(&its.device)) {
        let devices = devices.to_vec();
        step.change(move |state: &mut State| {
            state.found.retain(|its| !devices.contains(&its.device));
        });
    }
}

pub(super) fn remember_models(view: &mut View, device: DeviceId, found: &[FoundAccount]) {
    let remembered = &mut view.mine_mut::<State>().found;
    for its in found.iter().filter(|its| !its.models.is_empty()) {
        remembered.retain(|old| {
            !(old.device == device && old.harness == its.harness && old.account.is(&its.account))
        });
        remembered.push(FoundModels {
            device,
            harness: its.harness,
            account: its.account.clone(),
            models: its.models.clone(),
        });
    }
    let over = remembered.len().saturating_sub(MOST_FOUND);
    remembered.drain(..over);
}

pub(super) fn remembered_models(
    step: &Step,
    harness: Harness,
    account: &Account,
) -> Option<(DeviceId, Vec<Model>)> {
    let mut found = step.mine::<State>().found.iter().rev();
    let its = found.find(|its| its.harness == harness && its.account.is(account))?;
    Some((its.device, its.models.clone()))
}

pub(super) fn models_found(
    step: &mut Step,
    device: DeviceId,
    profile: ProfileId,
    harness: Harness,
    models: Vec<Model>,
) -> Result<()> {
    if !place::could_use(step.settings(), device, profile) {
        return Ok(());
    }
    let agent = step
        .index()
        .workers
        .get(&device)
        .and_then(|info| shared_models::version(info, harness))
        .map(str::to_owned)
        .unwrap_or_default();
    let Some(is) = cleaned(ModelsSaid { agent, models }) else {
        return Ok(());
    };
    let already = step
        .mine::<State>()
        .said
        .get(&profile)
        .and_then(|by| by.get(&device));
    if already.is_some_and(|before| before.is == is) {
        return Ok(());
    }
    let as_of_ms = step.now_ms();
    let all = shared_models::for_all_alike(step, device, profile, &Said { is, as_of_ms });
    make(step, all)
}

pub fn models_said(
    step: &mut Step,
    device: DeviceId,
    said: BTreeMap<ProfileId, ModelsSaid>,
    now_ms: u64,
) -> Result<()> {
    let settings = step.settings();
    let is_its = |id: &ProfileId| {
        let its = settings.profiles.get(id);
        its.is_some_and(|its| its.account.provider().is_none())
            && place::could_use(settings, device, *id)
    };
    let is_shared = |id: &ProfileId| {
        let its = settings.profiles.get(id);
        its.is_some_and(|its| its.account.is_shared())
    };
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
            None if is_shared(profile) => {}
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
    store::forget_models(step.tx(), devices, profiles)?;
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
        let (profile, models) = (
            *profile,
            offered(step.index(), step.settings(), *profile, by),
        );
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

fn offered(
    index: &Index,
    settings: &Settings,
    profile: ProfileId,
    by: &SaidBy,
) -> Option<ModelsOf> {
    merged(&shared_models::on_each_device(index, settings, profile, by))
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

fn is_usable(id: &str) -> bool {
    let fits = id.len() <= LONGEST_ID && !id.contains(char::is_control);
    fits && !id.trim().is_empty()
}

fn words(said: &str, longest: usize) -> String {
    let said = said.replace(char::is_control, " ");
    said.trim().chars().take(longest).collect()
}
