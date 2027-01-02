use super::{
    agent::{install_button, retry_install_button},
    button, setup_button, status_text,
};
use meh_link::{
    api::{
        Index,
        connectors::ConnectorState,
        extensions::{
            Check, CheckExtension, EVERY_DEVICE, ExtensionOn, ExtensionState, OnDevice, SetupIs,
            view_model::{self, Button, OnceAdded, OneDevice, StatusBadge, Tone},
        },
    },
    placement,
};
use meh_proto::{
    extension::{ExtensionId, Needs, is_from_an_extension},
    id::{ConnectorId, DeviceId, ThreadId},
    profile::Harness,
};
use std::collections::BTreeSet;

pub struct ServiceStatus<'a> {
    state: Option<&'a ConnectorState>,
    cant_sign_in: bool,
    pub sign_in_prompt: Option<&'static str>,
}

impl<'a> ServiceStatus<'a> {
    pub fn for_extension(index: &'a Index, id: ExtensionId) -> Option<Self> {
        let kept = index.state.extensions.get(id.as_str())?;
        index.state.signs_in_to(id)?;
        let state = index.services.get(id.as_str());
        let cant_sign_in = kept.account().is_some_and(|account| !account.can_sign_in());
        Some(Self {
            sign_in_prompt: state.and_then(|state| state.wants_sign_in(cant_sign_in)),
            cant_sign_in,
            state,
        })
    }

    pub fn has_errors(&self) -> bool {
        self.state.is_some_and(|state| !state.trouble.is_empty())
    }

    pub fn extra_connectors(&self) -> &'a [ConnectorId] {
        self.state.map_or(&[], |state| &state.also)
    }

    fn needs_attention(&self) -> bool {
        self.state
            .is_some_and(|state| state.sign_in_needs_attention(self.cant_sign_in))
    }
}

fn note_status(text: impl Into<String>) -> StatusBadge {
    status_text(Tone::Note, text)
}

pub fn list_status(index: &Index, id: ExtensionId) -> Option<StatusBadge> {
    if let Some(status) = account_status(index, id) {
        return Some(status);
    }
    let state = index.extension(id.as_str());
    let is_setting_up = |(_, device): (DeviceId, &OnDevice)| {
        device
            .setting_up
            .is_some_and(|setup| setup.is == SetupIs::Working)
    };
    if state.needs_setup && state.chosen().any(is_setting_up) {
        return Some(status_text(Tone::Working, "Setting up"));
    }
    if state.needs_setup {
        return Some(status_text(Tone::NeedsYou, "Needs setup"));
    }
    Some(note_status(no_devices_reason(index, id, &state)?))
}

fn account_status(index: &Index, id: ExtensionId) -> Option<StatusBadge> {
    let service = ServiceStatus::for_extension(index, id)?;
    let words = service.sign_in_prompt?;
    Some(match service.needs_attention() {
        true => status_text(Tone::NeedsYou, words),
        false => note_status(words),
    })
}

fn no_devices_reason(index: &Index, id: ExtensionId, state: &ExtensionState) -> Option<String> {
    state.runs_on.as_ref()?;
    if state.chosen().next().is_some() {
        return None;
    }
    let platform =
        platform_requirement(index, id).filter(|_| eligible_devices(state).next().is_none());
    Some(
        platform
            .map_or("Doesn't run on any device", Needs::words)
            .to_owned(),
    )
}

fn platform_requirement(index: &Index, id: ExtensionId) -> Option<Needs> {
    index.state.about(id.as_str())?.needs
}

fn selectable_tags(index: &Index, state: &ExtensionState) -> BTreeSet<String> {
    let eligible: BTreeSet<_> = eligible_devices(state).collect();
    index.tags_where(|tag| !tag.on.is_disjoint(&eligible))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceAction {
    None,
    SetUp,
    Open(ThreadId),
    CheckAgain,
    Install(Harness),
    InstallNew(Harness),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRow {
    pub id: DeviceId,
    pub name: String,
    pub selected: Option<bool>,
    pub status: StatusBadge,
    pub action: DeviceAction,
    pub is_checking: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DevicePlacement {
    pub tags: BTreeSet<String>,
    pub devices: Vec<DeviceRow>,
    pub unavailable_reason: Option<String>,
    platform: Option<Needs>,
}

impl DevicePlacement {
    pub fn for_extension(index: &Index, id: ExtensionId) -> Option<Self> {
        let state = index.extension(id.as_str());
        let runs_on = state.runs_on.as_ref()?;
        let mut tags = selectable_tags(index, &state);
        tags.retain(|tag| !is_from_an_extension(tag));
        let all = state.on.iter().map(|(device, on_device)| {
            let is_offline = !index.device(*device).is_there();
            let is_expected =
                state.works_nowhere.is_some() || placement::is_picked(index, id.as_str(), *device);
            let highlight_missing = is_expected && !is_offline;
            let (status, action) = device_status(on_device, highlight_missing, is_offline);
            DeviceRow {
                id: *device,
                name: index.state.device_name(*device),
                selected: on_device.is.could_run().then(|| on_device.is.is_chosen()),
                status,
                action,
                is_checking: on_device.check == Check::Running,
            }
        });
        let mut devices: Vec<_> = all.collect();
        devices.sort_by_key(|device| (device.selected.is_none(), device.name.to_lowercase()));
        let unavailable_reason = no_devices_reason(index, id, &state);
        Some(Self {
            unavailable_reason: unavailable_reason.filter(|_| !runs_on.is_nowhere()),
            tags,
            devices,
            platform: platform_requirement(index, id),
        })
    }

    pub fn into_wire(self, id: ExtensionId, can_manage: bool) -> view_model::DeviceSelectionView {
        let devices = self.devices.into_iter();
        view_model::DeviceSelectionView {
            all: self.platform.map_or(EVERY_DEVICE, Needs::every).to_owned(),
            own_tag: self.platform.map(|needs| needs.tag().to_owned()),
            why_nowhere: self.unavailable_reason,
            tags: self.tags,
            devices: devices
                .map(|device| device.into_wire(id, can_manage))
                .collect(),
        }
    }
}

impl DeviceRow {
    fn needs_attention(&self) -> bool {
        self.selected == Some(true) && self.action != DeviceAction::None
    }

    fn into_wire(self, extension: ExtensionId, can_manage: bool) -> OneDevice {
        let waits = self.needs_attention();
        OneDevice {
            button: self
                .action_button(extension)
                .filter(|_| waits && can_manage),
            waits_for_you: waits,
            id: self.id,
            could_run: self.selected.is_some(),
            name: self.name,
            says: self.status,
            is_checking: self.is_checking,
            runs_there: self.selected == Some(true),
        }
    }

    fn action_button(&self, id: ExtensionId) -> Option<Button> {
        let name = &self.name;
        Some(match self.action {
            DeviceAction::None => return None,
            DeviceAction::SetUp => setup_button(id, name),
            DeviceAction::Open(thread) => {
                let does = view_model::ExtensionAction::Opens { thread };
                button("Open", format!("Open the thread on {name}"), does)
            }
            DeviceAction::Install(agent) => retry_install_button(agent, self.id, name),
            DeviceAction::InstallNew(agent) => install_button(agent, self.id, name),
            DeviceAction::CheckAgain => {
                let (device, extension) = (self.id, id.to_string());
                let does =
                    view_model::ExtensionAction::Checks(CheckExtension { device, extension });
                button("Check again", format!("Check {name} again"), does)
            }
        })
    }
}

fn device_status(
    on_device: &OnDevice,
    highlight_missing: bool,
    is_offline: bool,
) -> (StatusBadge, DeviceAction) {
    let missing_tone = match highlight_missing {
        true => Tone::NeedsYou,
        false => Tone::Note,
    };
    let check_failed = |why: &str| {
        let action = match is_offline {
            true => DeviceAction::None,
            false => DeviceAction::CheckAgain,
        };
        (note_status(format!("Couldn't check: {why}")), action)
    };
    match on_device
        .setting_up
        .map(|setup| (setup.is, DeviceAction::Open(setup.thread)))
    {
        Some((SetupIs::Working, open)) => {
            return (
                status_text(Tone::Working, "An agent is setting this up"),
                open,
            );
        }
        Some((SetupIs::NeedsYou, open)) => {
            return (
                status_text(Tone::NeedsYou, "The agent needs your input"),
                open,
            );
        }
        Some((SetupIs::Stopped, _)) | None => {}
    }
    match &on_device.is {
        ExtensionOn::Lacks { what, .. } => {
            let status = status_text(missing_tone, format!("Needs {what}"));
            let action = match on_device.is.could_be_set_up() {
                _ if is_offline => DeviceAction::None,
                Some(_) => DeviceAction::SetUp,
                None => DeviceAction::CheckAgain,
            };
            (status, action)
        }
        ExtensionOn::NotChecked { why } => check_failed(why),
        ExtensionOn::Checking => (status_text(Tone::Working, "Checking"), DeviceAction::None),
        ExtensionOn::CantRun { why } => (note_status(why), DeviceAction::None),
        ExtensionOn::Ready { but } => match (&on_device.check, but) {
            (Check::Failed { why }, _) => check_failed(why),
            (_, Some(but)) => {
                let can_fix = on_device.is.could_be_set_up().filter(|_| !is_offline);
                let action = can_fix.map_or(DeviceAction::None, |_| DeviceAction::SetUp);
                (note_status(&but.what), action)
            }
            (_, None) => (status_text(Tone::Done, "Ready"), DeviceAction::None),
        },
        ExtensionOn::Unknown if is_offline => (note_status("Offline"), DeviceAction::None),
        ExtensionOn::Unknown | ExtensionOn::NotChosen => (note_status(""), DeviceAction::None),
    }
}

fn eligible_devices(state: &ExtensionState) -> impl Iterator<Item = DeviceId> {
    let all = state.on.iter().filter(|(_, device)| device.is.could_run());
    all.map(|(id, _)| *id)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostInstallStatus {
    Checking,
    Done,
    NeedsYou(String),
}

pub fn post_install_status(index: &Index, id: ExtensionId) -> PostInstallStatus {
    if is_usable(index, id) {
        return PostInstallStatus::Done;
    }
    let state = index.extension(id.as_str());
    let is_checking = |device: &DeviceId| {
        let status = state.is_on(*device);
        index.device(*device).is_online()
            && matches!(status, ExtensionOn::Checking | ExtensionOn::Unknown)
    };
    if eligible_devices(&state).any(|id| is_checking(&id)) {
        return PostInstallStatus::Checking;
    }
    let devices = DevicePlacement::for_extension(index, id).map(|placement| placement.devices);
    let devices = devices.unwrap_or_default().into_iter();
    let blocked = devices.filter(DeviceRow::needs_attention);
    let mut blocked: Vec<_> = blocked.collect();
    match (blocked.pop(), blocked.is_empty()) {
        (None, _) => PostInstallStatus::Done,
        (Some(device), true) => PostInstallStatus::NeedsYou(device.status.words),
        (Some(_), false) => PostInstallStatus::NeedsYou("Needs setup".to_owned()),
    }
}

pub fn post_add_step(index: &Index, id: ExtensionId) -> OnceAdded {
    let Some(kept) = index.state.extensions.get(id.as_str()) else {
        return OnceAdded::Done;
    };
    let state = index.extension(id.as_str());
    let eligible: Vec<_> = eligible_devices(&state).collect();
    if kept.account().is_some() {
        return OnceAdded::SetsUp;
    }
    match eligible[..] {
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

pub fn is_usable(index: &Index, id: ExtensionId) -> bool {
    let service = ServiceStatus::for_extension(index, id);
    let state = index.extension(id.as_str());
    let mut chosen = state.chosen();
    let is_signed_in = service.is_none_or(|service| service.sign_in_prompt.is_none());
    let runs_nothing = state.runs_on.is_none();
    is_signed_in && (runs_nothing || chosen.any(|(_, device)| device.is.is_ready()))
}

#[cfg(test)]
mod tests;
