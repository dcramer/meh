mod device_scope;
mod repositories;
mod setup_threads;
mod state;
mod view_inputs;
pub mod view_model;

pub use device_scope::{DeviceScope, EVERY_DEVICE, TagMatch};
pub use repositories::{AddFromRepository, AddRepository, RemoveRepository};
pub(super) use setup_threads::could_change;
pub use setup_threads::{SetupNote, has_stopped, set_up_by};
pub use state::{ExtensionOn, ExtensionState, OnDevice, SettingUp, SetupIs};

use super::{
    devices::before_clients_said,
    endpoint::{File, endpoint},
};
use crate::shared::{
    State,
    setting::{CantSet, Setting, has_room},
};
use meh_proto::{
    extension::{
        self, API, ExtensionCapabilities, ExtensionId, GitSource, InstalledExtension, Package,
        PageId, Works, is_own, ours_in, own_id,
    },
    id::{ClickId, DeviceId, ProfileId, ThreadId},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const AS_JSON_AT_MOST: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetOfferedExtensions {
    #[serde(default = "before_clients_said")]
    pub knows_extensions: u32,
}

impl GetOfferedExtensions {
    pub const OURS: Self = Self {
        knows_extensions: API,
    };
}

endpoint!(
    GetOfferedExtensions: GET "/v2/extensions/offers" (), Admin => OfferedExtensions
);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfferedExtensions {
    pub offers: Vec<OfferedExtension>,
    pub recommended: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfferedExtension {
    pub extension: String,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub site: Option<String>,
    pub brings: ExtensionCapabilities,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub ours: Value,
    #[serde(flatten, skip_serializing_if = "InPieces::is_nothing")]
    pub to_older: InPieces,
    pub runs: Option<String>,
    pub experimental: bool,
    pub mark: String,
    pub yours: Yours,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InPieces {
    pub api: u32,
    #[serde(alias = "may")]
    pub scopes: Value,
    pub account: Value,
    pub commands: Value,
    pub agent: Value,
    pub provider: Value,
    pub sends_threads: bool,
    pub settings_writes: bool,
    pub on_device: bool,
    pub needs: Option<String>,
}

impl InPieces {
    fn is_nothing(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Yours {
    Nothing,
    Current,
    Older {
        wants_more: bool,
    },
    Own,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetExtensions {}

endpoint!(GetExtensions: GET "/v2/extensions" (), Read => view_model::ExtensionsView);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GetExtension {
    pub extension: ExtensionId,
}

endpoint!(GetExtension: GET "/v2/extensions/{extension}" (extension), Read => view_model::ExtensionPageView);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinPage {
    pub extension: ExtensionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageId>,
    pub pinned: bool,
}

endpoint!(PinPage: PUT "/v2/extensions/{extension}/page/pinned" (extension), Operate => ());

impl Setting for PinPage {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        let id = self.extension.as_str();
        let is_there = state.has_on(id);
        match (self.page, is_there, self.pinned) {
            (None, true, pinned) => drop(state.pages_pinned.insert(self.extension, pinned)),
            (None, false, true) => return Err(CantSet::Gone("extension")),
            (None, false, false) => {}
            (Some(page), true, pinned) => {
                let has_page = state.has_named_page(id, page);
                match (has_page, pinned) {
                    (true, pinned) => {
                        state
                            .named_pages_pinned
                            .entry(self.extension)
                            .or_default()
                            .insert(page, pinned);
                    }
                    (false, true) => return Err(CantSet::Gone("page")),
                    (false, false) => {
                        if let Some(its) = state.named_pages_pinned.get_mut(&self.extension) {
                            its.remove(&page);
                        }
                        state.named_pages_pinned.retain(|_, its| !its.is_empty());
                    }
                }
            }
            (Some(_), false, true) => return Err(CantSet::Gone("extension")),
            (Some(_), false, false) => {}
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let did = if self.pinned { "pinned" } else { "unpinned" };
        let name = state.extension_name(self.extension.as_str());
        match self.page {
            None => format!("{did} the page of {name}"),
            Some(page) => format!("{did} the {page} page of {name}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnOption {
    pub extension: ExtensionId,
    pub option: String,
    pub on: bool,
}

endpoint!(TurnOption: PUT "/v2/extensions/{extension}/option" (extension), Admin => ());

impl TurnOption {
    fn named(&self, state: &State) -> Option<String> {
        let kept = state.extensions.get(self.extension.as_str())?;
        Some(kept.options().remove(&self.option)?.name)
    }
}

impl Setting for TurnOption {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if !self.on {
            if let Some(its) = state.options_on.get_mut(&self.extension) {
                its.remove(&self.option);
            }
            state.options_on.retain(|_, its| !its.is_empty());
            return Ok(());
        }
        let id = self.extension.as_str();
        let is_gone = state.extensions.contains_key(id) && self.named(state).is_none();
        if is_gone || !state.has_on(id) {
            return Err(CantSet::Gone("option"));
        }
        let its = state.options_on.entry(self.extension).or_default();
        its.insert(self.option.clone());
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let did = if self.on { "turned on" } else { "turned off" };
        let option = self.named(state).unwrap_or_else(|| self.option.clone());
        let name = state.extension_name(self.extension.as_str());
        format!("{did} \"{option}\" of {name}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChooseServer {
    pub extension: ExtensionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

endpoint!(ChooseServer: PUT "/v2/extensions/{extension}/server" (extension), Admin => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddExtension {
    pub from: ExtensionFrom,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agrees_to: Option<String>,
}

endpoint!(AddExtension: POST "/v2/extensions" (), Admin => Option<view_model::Another> {
    const MOST: usize = AS_JSON_AT_MOST * Package::LARGEST_SENT_WHOLE + 16 * 1024;
});

impl AddExtension {
    pub fn extension(&self) -> String {
        match &self.from {
            ExtensionFrom::Offer { extension, .. } | ExtensionFrom::Update { extension, .. } => {
                extension.clone()
            }
            ExtensionFrom::Tried { package } => own_id(&package.name().unwrap_or_default()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExtensionFrom {
    Offer { extension: String, mark: String },
    Update { extension: String, mark: String },
    Tried { package: Package },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetExtensionPackage {
    pub mark: String,
}

endpoint!(
    GetExtensionPackage: GET "/v2/extensions/packages/{mark}" (mark), Admin => File
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetDrawing {
    pub sum: String,
}

endpoint!(GetDrawing: GET "/v2/extensions/drawings/{sum}" (sum), Read => File);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadAccount {
    pub extension: ExtensionId,
    pub drawn_for: String,
    pub url: String,
    pub most_requests: u32,
    pub within_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccountAnswer {
    pub status: u16,
    #[serde(default)]
    pub json: Value,
    pub requests: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

endpoint!(
    ReadAccount: GET "/v2/extensions/{extension}/account" (extension), Admin => AccountAnswer
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetAccountUser {
    pub extension: ExtensionId,
    pub drawn_for: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUser {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

endpoint!(
    GetAccountUser: GET "/v2/extensions/{extension}/account/user" (extension), Admin => AccountUser
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WriteToAccount {
    pub extension: ExtensionId,
    pub drawn_for: String,
    pub mark: String,
    pub click: ClickId,
    pub url: String,
    pub body: Value,
}

impl WriteToAccount {
    pub const LARGEST_BODY: usize = 64 * 1024;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Written {
    Answered {
        status: u16,
        #[serde(default)]
        json: Value,
    },
    MayHaveWorked {
        why: String,
    },
}

endpoint!(
    WriteToAccount: POST "/v2/extensions/{extension}/account" (extension), Admin => Written
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckExtension {
    pub device: DeviceId,
    pub extension: String,
}

endpoint!(CheckExtension:
    POST "/v2/devices/{device}/extensions/{extension}/check" (device, extension), Admin => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetUpExtension {
    pub extension: ExtensionId,
    pub thread: ThreadId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum SetupBegun {
    Started {
        thread: ThreadId,
    },
    Ready,
    SignsIn {
        device: DeviceId,
        profile: ProfileId,
    },
    NoProfile {
        device: DeviceId,
    },
}

endpoint!(SetUpExtension:
    POST "/v2/extensions/{extension}/setup" (extension), Admin => SetupBegun
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionsThere {
    #[serde(rename = "extensions", skip_serializing_if = "Option::is_none")]
    pub checked: Option<BTreeMap<String, ExtensionThere>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub own_commands: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub needs_newer_meh: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionThere {
    pub installation: Option<String>,
    pub works: Works,
    pub check: Check,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Check {
    Running,
    Failed {
        why: String,
    },
    #[default]
    #[serde(other)]
    Over,
}

impl Check {
    pub fn is_over(&self) -> bool {
        *self == Self::Over
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepExtension {
    pub extension: String,
    pub package: Package,
    pub source: Option<GitSource>,
}

impl Setting for KeepExtension {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        if !self.package.fits() {
            let most = Package::LARGEST / 1024 / 1024;
            let why = format!("An extension can have {most} MB at most.");
            return Err(CantSet::because(why));
        }
        let is_there = state.has_extension(&self.extension);
        if is_own(&self.extension) && !is_there {
            let own = state.extension_ids().filter(|id| is_own(id));
            has_room(own.count(), "extensions of your own")?;
        }
        let installation = state.installation(&self.extension);
        let had = state.installed_since(&self.extension);
        let on_since_ms = had.map_or(now_ms, |(_, on_since_ms)| on_since_ms);
        if !is_there {
            state.runs_on.remove(&self.extension);
        }
        let mut kept = InstalledExtension::without_files(&self.package);
        (kept.installation, kept.on_since_ms) = (installation, on_since_ms);
        kept.source.clone_from(&self.source);
        kept.chosen_host = state
            .extensions
            .get(&self.extension)
            .and_then(|had| had.chosen_host.clone())
            .filter(|chosen| self.package.self_hosted_at().as_ref() == Some(chosen));
        let is_on = state.has_on(&self.extension);
        let was_off_in_groups = is_on && state.starts_off_in_groups(&self.extension);
        let has = kept.options();
        for (_, on) in state
            .options_on
            .iter_mut()
            .filter(|(id, _)| id.as_str() == self.extension)
        {
            on.retain(|option| has.contains_key(option));
        }
        state.options_on.retain(|_, on| !on.is_empty());
        if let Ok(ours) = ours_in(&kept.manifest) {
            if ours.opt_in && !is_there {
                state.starts_nowhere(&self.extension);
            }
            for (_, pinned) in state
                .named_pages_pinned
                .iter_mut()
                .filter(|(id, _)| id.as_str() == self.extension)
            {
                pinned.retain(|page, _| ours.pages.contains_key(page));
            }
            state
                .named_pages_pinned
                .retain(|_, pinned| !pinned.is_empty());
        }
        state.keep_extension(&self.extension, kept);
        if was_off_in_groups {
            state.stays_off_in_groups(&self.extension);
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let is_known = state.has_extension(&self.extension);
        let did = if is_known { "changed" } else { "added" };
        format!(
            "{did} the extension {}",
            extension::name_of(&self.extension)
        )
    }
}
