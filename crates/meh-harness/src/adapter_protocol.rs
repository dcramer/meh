pub use crate::sessions::Files;
use meh_proto::{
    content::Block,
    event::{
        BackgroundTask, Blocked, ContextUsed, FileChange, ModelChoice, PlanItem, StepKind,
        StepStatus, Usage, WakeUp, workflow::WorkflowAgent,
    },
    extension::{Api, OfferedModel},
    profile::{Model, Organization},
    usage_totals::UsageTotals,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{collections::BTreeMap, fmt, path::PathBuf};

pub const KEYS_ONLY: u32 = 1;
pub const MOST_MODELS: usize = 5_000;

pub const START: &str = "start";
pub const SAY: &str = "say";
pub const STEER: &str = "steer";
pub const GIVE_BACK: &str = "give_back";
pub const STOP: &str = "stop";
pub const STOP_TASK: &str = "stop_task";
pub const ANSWER: &str = "answer";
pub const MOVE_TO_BACKGROUND: &str = "move_to_background";
pub const BETWEEN_STEPS: &str = "between_steps";

pub const TURN_ENDED: &str = "turn_ended";
pub const CUT_OFF: &str = "cut_off";
pub const ASKS: &str = "asks";

pub const OPEN: &str = "open";
pub const MODELS: &str = "models";
pub const ASK: &str = "ask";
pub const WHAT_IT_HEARD: &str = "what_it_heard";
pub const FILES: &str = "files";
pub const WHO: &str = "who";
pub const LIMITS: &str = "limits";

pub const NOT_SIGNED_IN: i64 = 1;
pub const SESSION_GONE: i64 = 2;
pub const NEVER: i64 = 3;
pub const STOPPED: i64 = 4;
pub const UNSURE: i64 = 5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub protocol: u32,
    pub program: PathBuf,
    pub folder: PathBuf,
    pub keeps_in: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub choice: Choice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pays: Option<Pays>,
    #[serde(default)]
    pub servers: Vec<Server>,
    #[serde(default)]
    pub skills: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub used: UsageTotals,
    pub plans_nothing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl From<&ModelChoice> for Choice {
    fn from(choice: &ModelChoice) -> Self {
        Self {
            model: choice.model.clone(),
            effort: choice.effort.clone(),
        }
    }
}

impl From<&Choice> for ModelChoice {
    fn from(choice: &Choice) -> Self {
        Self {
            model: choice.model.clone(),
            effort: choice.effort.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub apis: BTreeMap<Api, String>,
    pub word: String,
    pub models: Vec<OfferedModel>,
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, apis, .. } = self;
        write!(f, "Provider({id} at {apis:?})")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pays {
    SignedIn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<PathBuf>,
    },
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        way: Option<String>,
        on_a_plan: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    SignedIn(SignedIn),
    Local(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedIn {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub organization: Option<Organization>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsIn {
    #[serde(deserialize_with = "said")]
    pub who: Option<Who>,
}

fn said<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(from)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Left {
    pub limits: Option<Vec<Limit>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub limits: Vec<Limit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default = "of_all")]
    pub limit: String,
    #[serde(default)]
    pub name: Option<String>,
    pub window: String,
    pub used_percent: f64,
    #[serde(default)]
    pub resets_at_ms: Option<u64>,
}

fn of_all() -> String {
    "all".to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub environment: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub session: String,
    #[serde(default)]
    pub can: Can,
    #[serde(default)]
    pub who: Option<Who>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Can {
    pub steer: bool,
    pub steers_at_once: bool,
    pub names_threads: bool,
    pub says_when_blocked: bool,
    pub runs_in_the_background: bool,
    pub moves_to_background: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Say {
    pub message: String,
    pub content: Vec<Block>,
    pub choice: Choice,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Steer {
    pub message: String,
    pub content: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GiveBack {
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenBack {
    #[serde(deserialize_with = "said")]
    pub given_back: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub has_moved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopTask {
    pub task: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub message: String,
    pub question: String,
    pub answer: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Said {
    TurnBegan,
    TurnEnded(TurnEnded),
    CutOff { error: String },
    Heard { message: String, saved: bool },
    Dropped { message: String },
    Writes { reply: String, append: String },
    Wrote(Wrote),
    Thinks,
    Thinking { summary: String },
    Step(Step),
    Plan { items: Vec<PlanItem> },
    Compacted,
    Retries { why: String },
    Used(Used),
    ContextUsed(ContextUsed),
    Limits(Limits),
    Paused(Paused),
    Blocked(Blocked),
    Background { tasks: Vec<BackgroundTask> },
    BackgroundSaid(BackgroundSaid),
    Workflow(Workflow),
    WakeUps { wake_ups: Vec<WakeUp> },
    PlansNothing { is_so: bool },
    Asks(Question),
    Named { title: String },
    Session { session: String },
    Can(Can),
    Rests { can: bool, may_begin: bool },
    SignedOut,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnEnded {
    #[serde(flatten)]
    pub how: Ended,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<UsageTotals>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted: Option<UsageTotals>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wrote {
    pub reply: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paused {
    #[serde(default)]
    pub window: String,
    pub until_ms: u64,
    pub auto_resume: bool,
    #[serde(default)]
    pub tries_again: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workflow {
    pub task: String,
    pub steps: Vec<WorkflowStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStep {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub agents: Vec<WorkflowAgent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundSaid {
    pub task: String,
    pub command: String,
    pub output: String,
    #[serde(default)]
    pub last_output_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum Ended {
    Finished,
    Stopped,
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub kind: StepKind,
    pub subject: String,
    pub status: StepStatus,
    #[serde(default)]
    pub files: Vec<FileChange>,
    #[serde(default)]
    pub result: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Used {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    pub began_ms: u64,
    pub ended_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chunk_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub question: String,
    pub text: String,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<usize>,
    #[serde(default = "yes")]
    pub blocks: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Open {
    pub protocol: u32,
    pub program: PathBuf,
    pub keeps_in: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pays: Option<Pays>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Models {
    pub models: Vec<Model>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub text: String,
    pub choice: Choice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replied {
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatItHeard {
    pub session: String,
    pub messages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_known: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItHeard {
    pub messages: Vec<String>,
    pub knows_all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesOf {
    pub session: String,
}
