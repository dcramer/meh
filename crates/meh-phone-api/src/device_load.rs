use meh_proto::id::{DeviceId, ThreadId};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DeviceLoad {
    pub device: DeviceId,
    pub is_old: bool,
    pub opens_on: LoadKind,
    pub beside: Option<String>,
    pub why_none: Option<String>,
    pub meters: Vec<LoadMeter>,
    pub report: Option<LoadDetails>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadDetails {
    pub cpu: LoadDay,
    pub memory: LoadDay,
    pub disk: LoadDisk,
    pub cleaned: Option<CleanedUp>,
    pub has_threads: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LoadKind {
    Cpu,
    Memory,
    Disk,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadMeter {
    pub kind: LoadKind,
    pub name: String,
    pub value: String,
    pub percent: u8,
    pub note: String,
    pub is_short: bool,
    pub needs_you: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadDay {
    pub title: String,
    pub has_data: bool,
    pub split: Option<LoadSplit>,
    pub scale: LoadScale,
    pub times: Vec<String>,
    pub steps: Vec<Option<LoadStep>>,
    pub threads: LoadThreads,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadSplit {
    pub threads: Option<String>,
    pub others: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadScale {
    pub top: String,
    pub middle: String,
    pub bottom: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadStep {
    pub threads: f32,
    pub others: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadDisk {
    pub title: String,
    pub total: String,
    pub of_used: String,
    pub parts: Vec<DiskPart>,
    pub threads: LoadThreads,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct DiskPart {
    pub name: String,
    pub size: String,
    pub share: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadThreads {
    pub heading: String,
    pub none: String,
    pub lines: Vec<LoadThread>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct LoadThread {
    pub thread: ThreadId,
    pub title: String,
    pub about: String,
    pub says: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct CleanedUp {
    pub freed: String,
    pub threads: Vec<LoadThread>,
}
