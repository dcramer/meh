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
    Quiet {
        text: String,
    },
    Facts {
        rows: Vec<(String, String)>,
    },
    Rows {
        rows: Vec<Row>,
    },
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
    Input {
        placeholder: String,
        button: String,
        action: Value,
    },
    Bars {
        label: String,
        values: Vec<f64>,
        first: String,
        last: String,
    },
    Meter {
        label: String,
        percent: f64,
    },
    Terminal {
        terminal: String,
    },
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
    pub mono: bool,
    pub detail: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    Action(Value),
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub badge: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    pub view: View,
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
