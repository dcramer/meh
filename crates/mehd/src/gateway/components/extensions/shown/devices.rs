use super::{agent::tries_again, button, says, sets_up};
use meh_link::{
    api::{
        Index,
        connectors::{CANT_SIGN_IN, ConnectorState, WayIn},
        extensions::{
            Check, CheckExtension, EVERY_DEVICE, ExtensionOn, ExtensionState, OnDevice, RunsOn,
            SetupIs,
            shown::{self, Button, OnceAdded, OneDevice, Says, Tone},
        },
    },
    place::{self, could_be_picked_by_tag},
    servers::host_alone,
    shared::McpServer,
};
use meh_proto::{
    extension::{ExtensionId, Needs, ours_in},
    id::{ConnectorId, DeviceId, ThreadId},
    profile::Harness,
};
use std::collections::BTreeSet;

pub struct Service<'a> {
    server: McpServer,
    state: Option<&'a ConnectorState>,
    pub wants_sign_in: Option<&'static str>,
}

impl<'a> Service<'a> {
    pub fn of(index: &'a Index, id: ExtensionId) -> Option<Self> {
        let kept = index.state.extensions.get(id.as_str());
        let kept = kept.filter(|_| index.state.has_on(id.as_str()))?;
        let server = index.state.signs_in_to(id)?;
        let state = index.services.get(id.as_str());
        let cant_sign_in = kept.account().is_some_and(|its| !its.can_sign_in());
        Some(Self {
            wants_sign_in: state.and_then(|its| its.wants_sign_in(cant_sign_in)),
            server,
            state,
        })
    }

    pub fn host(&self) -> Option<String> {
        host_alone(&self.server)
    }

    pub fn has_trouble(&self) -> bool {
        self.state.is_some_and(|its| !its.trouble.is_empty())
    }

    pub fn also(&self) -> &'a [ConnectorId] {
        self.state.map_or(&[], |its| &its.also)
    }

    fn has_expired(&self) -> bool {
        self.state.is_some_and(|its| match its.way_in {
            WayIn::NotSignedIn => its.has_answered && self.wants_sign_in != Some(CANT_SIGN_IN),
            WayIn::SignedOut => false,
            _ => true,
        })
    }
}

fn quietly(words: impl Into<String>) -> Says {
    says(Tone::Note, words)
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
        return Some(says(Tone::Working, "Setting up"));
    }
    if state.needs_setup {
        return Some(says(Tone::NeedsYou, "Needs setup"));
    }
    Some(quietly(why_it_runs_nowhere(index, id, &state)?))
}

fn its_account(index: &Index, id: ExtensionId) -> Option<Says> {
    let its = Service::of(index, id)?;
    let words = its.wants_sign_in?;
    Some(match its.has_expired() {
        true => says(Tone::NeedsYou, words),
        false => quietly(words),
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

fn needs(index: &Index, id: ExtensionId) -> Option<Needs> {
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
    Install(Harness),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub ticked: Option<bool>,
    pub says: Says,
    pub does: Does,
    pub is_checking: bool,
    pub runs_there: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Where {
    pub runs_on: RunsOn,
    pub tags: BTreeSet<String>,
    pub devices: Vec<Device>,
    pub why_nowhere: Option<String>,
    needs: Option<Needs>,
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
            let own = index.state.devices.get(device);
            let runs_threads = own.is_some_and(|its| !its.no_threads);
            Device {
                runs_there: its.is.is_chosen() && runs_threads,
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
            needs: needs(index, id),
        })
    }

    pub fn shown(self, id: ExtensionId, may_change: bool) -> shown::Where {
        let devices = self.devices.into_iter();
        shown::Where {
            all: self.needs.map_or(EVERY_DEVICE, Needs::every).to_owned(),
            own_tag: self.needs.map(|needs| needs.tag().to_owned()),
            why_nowhere: self.why_nowhere,
            tags: self.tags,
            devices: devices.map(|its| its.shown(id, may_change)).collect(),
        }
    }
}

impl Device {
    fn waits_for_you(&self) -> bool {
        self.ticked == Some(true) && self.does != Does::Nothing
    }

    fn shown(self, extension: ExtensionId, may_change: bool) -> OneDevice {
        let waits = self.waits_for_you();
        OneDevice {
            button: self.button(extension).filter(|_| waits && may_change),
            waits_for_you: waits,
            id: self.id,
            could_run: self.ticked.is_some(),
            name: self.name,
            says: self.says,
            is_checking: self.is_checking,
            runs_there: self.runs_there,
        }
    }

    fn button(&self, id: ExtensionId) -> Option<Button> {
        let name = &self.name;
        Some(match self.does {
            Does::Nothing => return None,
            Does::SetUp => sets_up(id, name),
            Does::Open(thread) => {
                let does = shown::Does::Opens { thread };
                button("Open", format!("Open the thread on {name}"), does)
            }
            Does::Install(agent) => tries_again(agent, self.id, name),
            Does::CheckAgain => {
                let (device, extension) = (self.id, id.to_string());
                let does = shown::Does::Checks(CheckExtension { device, extension });
                button("Check again", format!("Check {name} again"), does)
            }
        })
    }
}

fn on_a_device(its: &OnDevice, is_stuck: bool, is_away: bool) -> (Says, Does) {
    let stuck = match is_stuck {
        true => Tone::NeedsYou,
        false => Tone::Note,
    };
    let is_checking = its.check == Check::Running;
    let couldnt = |why: &str| {
        let does = match is_away {
            true => Does::Nothing,
            false => Does::CheckAgain,
        };
        (quietly(format!("Couldn't check: {why}")), does)
    };
    match its.setting_up.map(|it| (it.is, Does::Open(it.thread))) {
        Some((SetupIs::Working, opens)) => {
            return (says(Tone::Working, "An agent is on it"), opens);
        }
        Some((SetupIs::NeedsYou, opens)) => {
            return (says(Tone::NeedsYou, "The agent needs you"), opens);
        }
        Some((SetupIs::Stopped, _)) | None => {}
    }
    match &its.is {
        ExtensionOn::Lacks { what, .. } => {
            let says = says(stuck, format!("Needs {what}"));
            let does = match its.is.could_be_set_up() {
                _ if is_away => Does::Nothing,
                Some(_) => Does::SetUp,
                None => Does::CheckAgain,
            };
            (says, does)
        }
        ExtensionOn::NotChecked { .. } if is_checking => {
            (says(Tone::Working, "Checking"), Does::Nothing)
        }
        ExtensionOn::NotChecked { why } => couldnt(why),
        ExtensionOn::Checking => (says(Tone::Working, "Checking"), Does::Nothing),
        ExtensionOn::CantRun { why } => (quietly(why), Does::Nothing),
        ExtensionOn::Ready { but } => match (&its.check, but) {
            (Check::Failed { why }, _) => couldnt(why),
            (_, Some(but)) => {
                let could_be = its.is.could_be_set_up().filter(|_| !is_away);
                let does = could_be.map_or(Does::Nothing, |_| Does::SetUp);
                (quietly(&but.what), does)
            }
            (_, None) => (says(Tone::Done, "Ready"), Does::Nothing),
        },
        ExtensionOn::Unknown if is_away => (quietly("Offline"), Does::Nothing),
        ExtensionOn::Unknown | ExtensionOn::NotChosen => (quietly(""), Does::Nothing),
    }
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
    let stuck = devices.filter(Device::waits_for_you);
    let mut stuck: Vec<_> = stuck.collect();
    match (stuck.pop(), stuck.is_empty()) {
        (None, _) => SinceAdded::Works,
        (Some(its), true) => SinceAdded::NeedsYou(its.says.words),
        (Some(_), false) => SinceAdded::NeedsYou("Needs setup".to_owned()),
    }
}

pub fn once_added(index: &Index, id: ExtensionId) -> OnceAdded {
    let Some(kept) = index.state.extensions.get(id.as_str()) else {
        return OnceAdded::Done;
    };
    let state = index.extension(id.as_str());
    let could_run: Vec<_> = could_run(&state).collect();
    if kept.account().is_some() {
        return OnceAdded::SetsUp;
    }
    match could_run[..] {
        _ if !kept.runs_a_program() => OnceAdded::Done,
        _ if state.runs_on.is_none() => OnceAdded::Waits,
        [] => OnceAdded::Done,
        [device] if !index.device(device).is_online() => OnceAdded::Done,
        [device] => match state.is_on(device) {
            ExtensionOn::Ready { but: None } => OnceAdded::Done,
            ExtensionOn::Checking | ExtensionOn::Unknown => OnceAdded::Waits,
            _ => OnceAdded::SetsUp,
        },
        _ => OnceAdded::SetsUp,
    }
}

pub fn works_somewhere(index: &Index, id: ExtensionId) -> bool {
    let its = Service::of(index, id);
    let state = index.extension(id.as_str());
    let mut chosen = state.chosen();
    let is_signed_in = its.is_none_or(|its| its.wants_sign_in.is_none());
    let runs_nothing = state.runs_on.is_none();
    is_signed_in && (runs_nothing || chosen.any(|(_, its)| its.is.is_ready()))
}

#[cfg(test)]
mod tests;
