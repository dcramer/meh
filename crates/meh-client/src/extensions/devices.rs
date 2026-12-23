use crate::connectors;
use meh_link::{
    api::{
        Index,
        extensions::{Check, ExtensionOn, ExtensionState, OnDevice, RunsOn, SetupIs},
    },
    place::{self, could_be_picked_by_tag},
};
use meh_proto::{
    extension::{ExtensionId, Needs, ours_in},
    id::{DeviceId, ThreadId},
};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Nothing,
    NeedsYou,
    Working,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Says {
    pub mark: Mark,
    pub words: String,
}

impl Says {
    fn new(mark: Mark, words: impl Into<String>) -> Self {
        Self {
            mark,
            words: words.into(),
        }
    }

    fn quietly(words: impl Into<String>) -> Self {
        Self::new(Mark::Nothing, words)
    }
}

pub fn in_the_list(index: &Index, id: ExtensionId) -> Option<Says> {
    if let Some(says) = its_account(index, id) {
        return Some(says);
    }
    let state = index.extension(id.as_str());
    let is_worked_on = |(_, its): (DeviceId, &OnDevice)| {
        its.setting_up.is_some_and(|it| it.is == SetupIs::Working)
    };
    if state.needs_setup && state.chosen().any(is_worked_on) {
        return Some(Says::new(Mark::Working, "Setting up"));
    }
    if state.needs_setup {
        return Some(Says::new(Mark::NeedsYou, "Needs setup"));
    }
    Some(Says::quietly(why_it_runs_nowhere(index, id, &state)?))
}

fn its_account(index: &Index, id: ExtensionId) -> Option<Says> {
    let its = connectors::row_of(index, id.into())?;
    let has_expired = !its.was_never_signed_in && its.waits_for_a_sign_in();
    let words = its.wants_sign_in?;
    Some(match has_expired {
        true => Says::new(Mark::NeedsYou, words),
        false => Says::quietly(words),
    })
}

fn why_it_runs_nowhere(index: &Index, id: ExtensionId, state: &ExtensionState) -> Option<String> {
    state.runs_on.as_ref()?;
    if state.chosen().next().is_some() {
        return None;
    }
    let needs = needs(index, id).filter(|_| could_run(state).next().is_none());
    Some(needs.map_or("Runs on no device", Needs::words).to_owned())
}

pub(crate) fn needs(index: &Index, id: ExtensionId) -> Option<Needs> {
    let kept = index.state.extensions.get(id.as_str())?;
    ours_in(&kept.manifest).ok()?.server.platform
}

fn tags_to_pick(index: &Index, state: &ExtensionState) -> BTreeSet<String> {
    let could_run: BTreeSet<_> = could_run(state).collect();
    index.tags_where(|its| !its.on.is_disjoint(&could_run))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    Nothing,
    SetUp,
    Open(ThreadId),
    CheckAgain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub ticked: Option<bool>,
    pub says: Says,
    pub does: Does,
    pub is_checking: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Where {
    pub runs_on: RunsOn,
    pub tags: BTreeSet<String>,
    pub devices: Vec<Device>,
    pub why_nowhere: Option<String>,
}

impl Where {
    pub fn of(index: &Index, id: ExtensionId) -> Option<Self> {
        let state = index.extension(id.as_str());
        let runs_on = state.runs_on.clone()?;
        let mut tags = tags_to_pick(index, &state);
        tags.retain(|tag| could_be_picked_by_tag(tag));
        let is_on = index.state.has_on(id.as_str());
        let all = state.on.iter().map(|(device, its)| {
            let is_away = !index.device(*device).is_there();
            let is_asked_for =
                state.works_nowhere.is_some() || place::is_picked(index, id.as_str(), *device);
            let is_stuck = is_asked_for && !is_away;
            let (says, does) = on_a_device(its, is_stuck, is_away && is_on);
            Device {
                id: *device,
                name: index.state.device_name(*device),
                ticked: its.is.could_run().then(|| its.is.is_chosen()),
                says,
                does,
                is_checking: its.check == Check::Running,
            }
        });
        let mut devices: Vec<_> = all.collect();
        devices.sort_by_key(|its| (its.ticked.is_none(), its.name.to_lowercase()));
        let why_nowhere = why_it_runs_nowhere(index, id, &state);
        Some(Self {
            why_nowhere: why_nowhere.filter(|_| !runs_on.is_nowhere()),
            runs_on,
            tags,
            devices,
        })
    }

    pub fn wait_for_you(&self) -> impl Iterator<Item = &Device> {
        let ticked = self.devices.iter().filter(|its| its.ticked == Some(true));
        ticked.filter(|its| its.does != Does::Nothing)
    }

    pub fn could_set_up(&self) -> bool {
        self.wait_for_you().any(|its| its.does == Does::SetUp)
    }
}

fn on_a_device(its: &OnDevice, is_stuck: bool, is_away: bool) -> (Says, Does) {
    let stuck = match is_stuck {
        true => Mark::NeedsYou,
        false => Mark::Nothing,
    };
    let is_checking = its.check == Check::Running;
    let couldnt = |why: &str| {
        let does = match is_away {
            true => Does::Nothing,
            false => Does::CheckAgain,
        };
        (Says::quietly(format!("Couldn't check: {why}")), does)
    };
    match its.setting_up.map(|it| (it.is, Does::Open(it.thread))) {
        Some((SetupIs::Working, opens)) => {
            return (Says::new(Mark::Working, "An agent is on it"), opens);
        }
        Some((SetupIs::NeedsYou, opens)) => {
            return (Says::new(Mark::NeedsYou, "The agent needs you"), opens);
        }
        Some((SetupIs::Stopped, _)) | None => {}
    }
    match &its.is {
        ExtensionOn::Lacks { what, .. } => {
            let says = Says::new(stuck, format!("Needs {what}"));
            let does = match its.is.could_be_set_up() {
                _ if is_away => Does::Nothing,
                Some(_) => Does::SetUp,
                None => Does::CheckAgain,
            };
            (says, does)
        }
        ExtensionOn::NotChecked { .. } if is_checking => {
            (Says::new(Mark::Working, "Checking"), Does::Nothing)
        }
        ExtensionOn::NotChecked { why } => couldnt(why),
        ExtensionOn::Checking => (Says::new(Mark::Working, "Checking"), Does::Nothing),
        ExtensionOn::CantRun { why } => (Says::quietly(why), Does::Nothing),
        ExtensionOn::Ready { but } => match (&its.check, but) {
            (Check::Failed { why }, _) => couldnt(why),
            (_, Some(but)) => {
                let could_be = its.is.could_be_set_up().filter(|_| !is_away);
                let does = could_be.map_or(Does::Nothing, |_| Does::SetUp);
                (Says::quietly(&but.what), does)
            }
            (_, None) => (Says::quietly("Ready"), Does::Nothing),
        },
        ExtensionOn::Unknown if is_away => (Says::quietly("Offline"), Does::Nothing),
        ExtensionOn::Unknown | ExtensionOn::NotChosen => (Says::quietly(""), Does::Nothing),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnceAdded {
    SetsUp,
    Waits,
    IsDone,
}

fn could_run(state: &ExtensionState) -> impl Iterator<Item = DeviceId> {
    let all = state.on.iter().filter(|(_, its)| its.is.could_run());
    all.map(|(id, _)| *id)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinceAdded {
    Checking,
    Works,
    NeedsYou(String),
}

pub fn since_added(index: &Index, id: ExtensionId) -> SinceAdded {
    if works_somewhere(index, id) {
        return SinceAdded::Works;
    }
    let state = index.extension(id.as_str());
    let is_checking = |device: &DeviceId| {
        let is = state.is_on(*device);
        index.device(*device).is_online()
            && matches!(is, ExtensionOn::Checking | ExtensionOn::Unknown)
    };
    if could_run(&state).any(|id| is_checking(&id)) {
        return SinceAdded::Checking;
    }
    let devices = Where::of(index, id).map(|its| its.devices);
    let devices = devices.unwrap_or_default().into_iter();
    let stuck = devices.filter(|its| its.ticked == Some(true) && its.does != Does::Nothing);
    let mut stuck: Vec<_> = stuck.collect();
    match (stuck.pop(), stuck.is_empty()) {
        (None, _) => SinceAdded::Works,
        (Some(its), true) => SinceAdded::NeedsYou(its.says.words),
        (Some(_), false) => SinceAdded::NeedsYou("Needs setup".to_owned()),
    }
}

pub fn once_added(index: &Index, id: ExtensionId) -> OnceAdded {
    let Some(kept) = index.state.extensions.get(id.as_str()) else {
        return OnceAdded::IsDone;
    };
    let state = index.extension(id.as_str());
    let could_run: Vec<_> = could_run(&state).collect();
    if kept.account().is_some() {
        return OnceAdded::SetsUp;
    }
    match could_run[..] {
        _ if !kept.runs_a_program() => OnceAdded::IsDone,
        _ if state.runs_on.is_none() => OnceAdded::Waits,
        [] => OnceAdded::IsDone,
        [device] if !index.device(device).is_online() => OnceAdded::IsDone,
        [device] => match state.is_on(device) {
            ExtensionOn::Ready { but: None } => OnceAdded::IsDone,
            ExtensionOn::Checking | ExtensionOn::Unknown => OnceAdded::Waits,
            _ => OnceAdded::SetsUp,
        },
        _ => OnceAdded::SetsUp,
    }
}

pub fn works_somewhere(index: &Index, id: ExtensionId) -> bool {
    let its = connectors::row_of(index, id.into());
    let state = index.extension(id.as_str());
    let mut chosen = state.chosen();
    let is_signed_in = its.is_none_or(|its| its.wants_sign_in.is_none());
    let runs_nothing = state.runs_on.is_none();
    is_signed_in && (runs_nothing || chosen.any(|(_, its)| its.is.is_ready()))
}

#[cfg(test)]
mod tests;
