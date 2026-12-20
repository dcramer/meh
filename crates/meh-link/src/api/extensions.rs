mod state;

pub use state::{ExtensionOn, ExtensionState};

use super::endpoint::{File, endpoint};
use crate::shared::{
    State,
    setting::{CantSet, Setting, has_room},
};
use meh_proto::{
    extension::{self, Brings, Kept, Package, Works},
    id::DeviceId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const AS_JSON_AT_MOST: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetOfferedExtensions {}

endpoint!(
    GetOfferedExtensions: GET "/v2/extensions/offers" (), Admin => OfferedExtensions
);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfferedExtensions {
    pub offers: Vec<OfferedExtension>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfferedExtension {
    pub extension: String,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub site: Option<String>,
    pub brings: Brings,
    pub api: u32,
    #[serde(alias = "may")]
    pub scopes: Value,
    pub account: Value,
    pub runs: Option<String>,
    pub needs: Option<String>,
    pub mark: String,
    pub yours: Yours,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddExtension {
    pub from: ExtensionFrom,
}

endpoint!(AddExtension: POST "/v2/extensions" (), Admin => () {
    const MOST: usize = AS_JSON_AT_MOST * Package::LARGEST + 16 * 1024;
});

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
pub struct CheckExtension {
    pub device: DeviceId,
    pub extension: String,
}

endpoint!(CheckExtension:
    POST "/v2/devices/{device}/extensions/{extension}/check" (device, extension), Admin => ()
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionsThere {
    #[serde(rename = "extensions", skip_serializing_if = "Option::is_none")]
    pub checked: Option<BTreeMap<String, ExtensionThere>>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepExtension {
    pub extension: String,
    pub package: Package,
}

impl Setting for KeepExtension {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if !self.package.fits() {
            let most = Package::LARGEST / 1024;
            let why = format!("An extension can have {most} KB at most.");
            return Err(CantSet::because(why));
        }
        if !state.extensions.contains_key(&self.extension) {
            has_room(state.extensions.len(), "extensions")?;
        }
        let installation = state.installation(&self.extension);
        let mut kept = Kept::without_files(&self.package);
        kept.installation = installation;
        state.extensions.insert(self.extension.clone(), kept);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let is_known = state.extensions.contains_key(&self.extension);
        let did = if is_known { "changed" } else { "added" };
        format!(
            "{did} the extension {}",
            extension::name_of(&self.extension)
        )
    }
}
