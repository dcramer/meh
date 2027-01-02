use crate::ReviewableSkill;
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ProfileId,
    thread::State,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ConnectorInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub host: Option<String>,
    pub address: String,
    pub is_on_the_device: bool,
    pub subtitle: String,
    pub only_for: Option<String>,
    pub used_in: Option<String>,
    pub mark: Option<State>,
    pub needs_you: bool,
    pub account: ServiceAccount,
    pub problems: Vec<String>,
    pub skills: Option<LinkedSkills>,
    pub aloud: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub kind: String,
    pub is_experimental: bool,
    pub host: Option<String>,
    pub subtitle: String,
    pub used_in: Option<String>,
    pub mark: Option<State>,
    pub needs_you: bool,
    pub account: Option<ServiceAccount>,
    pub setup_note: Option<String>,
    pub problems: Vec<String>,
    pub profiles: Vec<ExtensionProfileRef>,
    pub pages: Vec<ExtensionPageRef>,
    pub skills: Option<LinkedSkills>,
    pub aloud: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ExtensionProfileRef {
    pub id: ProfileId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ExtensionPageRef {
    #[cfg_attr(test, schemars(with = "String"))]
    pub extension_id: ExtensionId,
    #[cfg_attr(test, schemars(with = "Option<String>"))]
    pub page: Option<PageId>,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ServiceAccount {
    pub owner: String,
    pub words: String,
    pub about: String,
    pub needs_you: bool,
    pub main: Option<ServiceOffer>,
    pub more: Vec<ServiceOffer>,
    pub doing: Option<String>,
    pub is_checking: bool,
    pub desktop_note: Option<String>,
    pub in_browser: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ServiceOffer {
    pub label: String,
    pub action: ServiceAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceAction {
    SignIn,
    SwitchAccount,
    SignOut,
    Check,
    AddKey,
    SetKey { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LinkedSkills {
    pub id: String,
    pub how_many: String,
    pub needs_you: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SkillSourceInfo {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub only_for: Option<String>,
    pub detail: String,
    pub is_loud: bool,
    pub how_many: String,
    pub on_count: u32,
    pub needs_you: bool,
    pub is_reading: bool,
    pub trouble: Option<String>,
    pub checked: Option<String>,
    pub has_more: bool,
    pub takes_all: bool,
    pub search: bool,
    pub owner: Option<SkillSourceOwner>,
    pub skills: Vec<SkillSourceSkill>,
    pub aloud: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SkillSourceOwner {
    pub kind: SkillSourceKind,
    pub id: String,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SkillSourceKind {
    Connector,
    Extension,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct SkillSourceSkill {
    pub id: String,
    pub name: String,
    pub about: String,
    pub says: Option<String>,
    pub sum: Option<String>,
    pub is_on: bool,
    pub is_downloading: bool,
    pub needs_review: bool,
    pub can_toggle: bool,
    pub cant_use: bool,
    pub review: Option<ReviewableSkill>,
}
