use super::{AddExtension, AddFromRepository, CheckExtension, RemoveRepository};
use crate::api::{
    agents::InstallAgent, threads::LetTrialRun, updates::UpdateCommand, views::KeepTried,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ConnectorId, DeviceId, KeyId, ProfileId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extensions {
    pub is_experimental: bool,
    pub sections: Vec<Section>,
    pub hint: Option<String>,
    pub update_all: Option<UpdateAll>,
    pub to_start_with: ToStartWith,
    pub repositories: Vec<Repository>,
    pub can_add_repository: bool,
    pub repository_summary: Says,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repository {
    pub repository: String,
    pub name: String,
    pub url: String,
    pub about: String,
    pub says: Option<Says>,
    pub remove: Option<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub repository: String,
    pub detail: String,
    pub words: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateAll {
    pub now: Vec<Adds>,
    pub asks: Option<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToStartWith {
    pub rows: Vec<Row>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub is_experimental: bool,
    pub update: Option<Update>,
    pub says: Option<Says>,
    pub opens: bool,
    pub button: Option<Button>,
    pub kind: String,
    pub repository: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Update {
    Updated,
    #[default]
    #[serde(other)]
    Ready,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    NeedsYou,
    Failed,
    Working,
    Done,
    #[default]
    #[serde(other)]
    Note,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Says {
    pub tone: Tone,
    pub words: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    pub name: String,
    pub does: Does,
    #[serde(default)]
    pub asks: Option<Question>,
    #[serde(default)]
    pub notice: Option<Says>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Does {
    Adds {
        each: Vec<Adds>,
    },
    AddsFromRepository(AddFromRepository),
    RemovesRepository(RemoveRepository),
    Keeps(KeepTried),
    LetsRun(LetTrialRun),
    Removes {
        extension: ExtensionId,
    },
    SetsUp {
        extension: ExtensionId,
    },
    Checks(CheckExtension),
    Installs(InstallAgent),
    UpdatesCommand(UpdateCommand),
    ChecksTools {
        extension: ExtensionId,
    },
    RemovesConnector {
        connector: ConnectorId,
    },
    Opens {
        thread: ThreadId,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adds {
    pub name: String,
    #[serde(flatten)]
    pub adds: AddExtension,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub is_experimental: bool,
    pub button: String,
    pub adds_an_agent: bool,
    pub extensions: Vec<Asked>,
    pub source: Option<Source>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    pub name: String,
    pub brings: Vec<Line>,
    pub may: Vec<Line>,
    pub runs: Option<String>,
}

pub const ICONS: [&str; 17] = [
    "app-window",
    "bot",
    "code-xml",
    "diff",
    "file-text",
    "key",
    "layout-dashboard",
    "log-in",
    "message-square",
    "network",
    "panel-right",
    "pencil",
    "plug",
    "send",
    "square-terminal",
    "terminal",
    "wrench",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub icon: String,
    pub words: String,
    pub more: Option<String>,
    pub is_new: bool,
    pub is_program: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Another {
    pub why: String,
    pub now: Button,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub name: String,
    pub icon: String,
    pub is_experimental: bool,
    pub about: Option<String>,
    pub trouble: Option<String>,
    pub buttons: Vec<Button>,
    pub also_used_at: Option<String>,
    pub runs_on: Option<Where>,
    pub gets: Vec<Gets>,
    pub options: Vec<Choice>,
    pub brings: Vec<Line>,
    pub runs: Option<String>,
    pub may: Option<Vec<Line>>,
    pub once_added: OnceAdded,
    pub works: bool,
    pub agent: Option<ItsAgent>,
    pub source: Option<Source>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItsAgent {
    pub pays_with: String,
    pub needs: Option<Says>,
    pub keys: Vec<YourKey>,
    pub next: NextStep,
    pub installs: Option<Says>,
    pub starts_with: Option<ProfileId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct YourKey {
    pub key: KeyId,
    pub is_on: bool,
    pub lacks_a_model: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum NextStep {
    Models {
        key: KeyId,
    },
    Installs,
    #[default]
    #[serde(other)]
    Waits,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub option: String,
    pub name: String,
    pub about: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gets {
    pub line: Line,
    pub says: String,
    pub button: Option<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Where {
    pub all: String,
    pub own_tag: Option<String>,
    pub why_nowhere: Option<String>,
    pub tags: BTreeSet<String>,
    pub devices: Vec<OneDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OneDevice {
    pub id: DeviceId,
    pub name: String,
    pub could_run: bool,
    #[serde(default)]
    pub says: Says,
    #[serde(default)]
    pub waits_for_you: bool,
    #[serde(default)]
    pub is_checking: bool,
    #[serde(default)]
    pub runs_there: bool,
    #[serde(default)]
    pub button: Option<Button>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnceAdded {
    SetsUp,
    Waits,
    #[default]
    #[serde(other)]
    Done,
}

impl Does {
    pub fn adds(&self) -> &[Adds] {
        match self {
            Self::Adds { each } => each,
            _ => &[],
        }
    }
}

impl Button {
    pub fn sets_up(&self) -> bool {
        matches!(self.does, Does::SetsUp { .. })
    }

    pub fn checks(&self) -> bool {
        matches!(self.does, Does::Checks(_) | Does::ChecksTools { .. })
    }
}

impl Extensions {
    pub fn row(&self, id: &str) -> Option<&Row> {
        let mut all = self.sections.iter().flat_map(|section| &section.rows);
        all.find(|row| row.id == id)
    }
}

impl Where {
    pub fn wait_for_you(&self) -> impl Iterator<Item = &OneDevice> {
        self.devices.iter().filter(|its| its.waits_for_you)
    }

    pub fn could_set_up(&self) -> bool {
        let mut buttons = self.devices.iter().filter_map(|its| its.button.as_ref());
        buttons.any(Button::sets_up)
    }
}
