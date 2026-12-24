use super::Button;
use crate::{
    event::PullRequest,
    pr::{CheckState, Size},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PullRequestView {
    pub is: PullRequest,
    pub title: String,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default)]
    pub trouble: Option<String>,
    #[serde(default)]
    pub gates: Vec<Gate>,
    #[serde(default)]
    pub buttons: Vec<Button>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub comments: Vec<Said>,
    #[serde(default)]
    pub to_comment: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrGroup {
    pub name: String,
    #[serde(default)]
    pub is_folded: bool,
    pub rows: Vec<PrRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrRow {
    pub is: PullRequest,
    pub open: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Passed,
    Failed,
    Running,
    Waits,
    #[serde(other)]
    Nothing,
}

impl From<CheckState> for Standing {
    fn from(state: CheckState) -> Self {
        match state {
            CheckState::Passed => Self::Passed,
            CheckState::Failed => Self::Failed,
            CheckState::Running => Self::Running,
            CheckState::Skipped => Self::Nothing,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    pub name: String,
    pub stands: Standing,
    pub says: String,
    #[serde(default)]
    pub first: Vec<CheckRow>,
    #[serde(default)]
    pub rest: Vec<CheckRow>,
    #[serde(default)]
    pub rest_says: String,
    #[serde(default)]
    pub is_open: bool,
}

impl Gate {
    pub fn new(name: impl Into<String>, stands: Standing, says: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            stands,
            says: says.into(),
            first: vec![],
            rest: vec![],
            rest_says: String::new(),
            is_open: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRow {
    pub name: String,
    pub stands: Standing,
    #[serde(default)]
    pub took_ms: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub id: String,
    pub author: String,
    #[serde(default)]
    pub about: String,
    pub body: String,
    #[serde(default)]
    pub fix: Option<Button>,
}
