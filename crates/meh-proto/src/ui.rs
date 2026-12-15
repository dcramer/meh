//! What side-panel tools show (PX4). They describe views with these parts, and each
//! app draws them its own way, so a tool written once works everywhere.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum View {
    Column {
        children: Vec<View>,
    },
    Heading {
        text: String,
    },
    Text {
        text: String,
    },
    /// Secondary text, such as how old a number is.
    Quiet {
        text: String,
    },
    /// Name and value pairs.
    Facts {
        rows: Vec<(String, String)>,
    },
    Rows {
        rows: Vec<Row>,
    },
    /// A unified diff, as git prints it.
    Diff {
        path: String,
        text: String,
    },
    Code {
        path: String,
        text: String,
    },
    Buttons {
        buttons: Vec<Button>,
    },
    /// Runs `action` with what was typed added as `text`.
    Input {
        placeholder: String,
        button: String,
        action: Value,
    },
    /// One bar per value, with a caption under the first and last.
    Bars {
        label: String,
        values: Vec<f64>,
        first: String,
        last: String,
    },
    /// A share of something, from 0 to 100.
    Meter {
        label: String,
        percent: f64,
    },
    Terminal {
        terminal: String,
    },
    /// A web page. `None` is an address bar with nothing loaded yet.
    Page {
        url: Option<String>,
    },
    Nothing {
        title: String,
        text: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    Folder,
    File,
    Passed,
    Failed,
    Running,
    Skipped,
    Person,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub icon: Option<Icon>,
    pub title: String,
    /// For paths and commands (V4).
    pub mono: bool,
    pub detail: String,
    /// Lines added and removed.
    pub counts: Option<(u32, u32)>,
    pub body: Option<String>,
    pub indent: u32,
    pub open: Option<Value>,
    pub buttons: Vec<Button>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub label: String,
    #[serde(flatten)]
    pub does: Does,
    #[serde(default)]
    pub primary: bool,
    /// Ask this first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    /// Sent back to the tool.
    Action(Value),
    /// Opened in the person's browser.
    Link(String),
}

impl Button {
    pub fn new(label: impl Into<String>, action: Value) -> Self {
        Self {
            label: label.into(),
            does: Does::Action(action),
            primary: false,
            confirm: None,
        }
    }

    pub fn link(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            does: Does::Link(url.into()),
            primary: false,
            confirm: None,
        }
    }

    pub fn primary(self) -> Self {
        Self {
            primary: true,
            ..self
        }
    }

    pub fn confirm(self, question: impl Into<String>) -> Self {
        Self {
            confirm: Some(question.into()),
            ..self
        }
    }
}

/// An icon on the panel's edge (V6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub badge: Option<u32>,
}

/// A tool's answer to being opened, or to something you did in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub view: View,
    /// "Marked ready for review" (V9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn views_survive_json() {
        let button = Button::new("Merge", json!({"do": "merge"}))
            .primary()
            .confirm("Sure?");
        let row = Row {
            title: "a".into(),
            counts: Some((1, 2)),
            ..Row::default()
        };
        let view = View::Column {
            children: vec![
                View::Buttons {
                    buttons: vec![button, Button::link("Open", "https://x")],
                },
                View::Rows { rows: vec![row] },
                View::Facts {
                    rows: vec![("Branch".into(), "main".into())],
                },
            ],
        };
        let json = serde_json::to_string(&Shown { view, toast: None }).unwrap();
        let back: Shown = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }
}
