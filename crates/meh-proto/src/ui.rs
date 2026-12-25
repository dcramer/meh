mod in_words;
pub mod pick;
mod pull_request;
#[cfg(feature = "schema")]
mod schema;

pub use self::pull_request::{CheckRow, Gate, PrGroup, PrRow, PullRequestView, Said, Standing};
#[cfg(feature = "schema")]
pub use self::schema::schema;

use crate::{id::ThreadId, pr::PULL_REQUEST_PANEL};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

pub const EXTENSION_PAGE: &str = "meh://extension/";

fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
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
    Markdown {
        text: String,
    },
    Facts {
        rows: Vec<(String, String)>,
        #[cfg_attr(feature = "schema", schemars(skip))]
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        code: Vec<String>,
    },
    Rows {
        rows: Vec<Row>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        find: Option<String>,
    },
    Graph {
        boxes: Vec<GraphBox>,
    },
    Diff {
        path: String,
        text: String,
    },
    Code {
        path: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        saves: bool,
    },
    File {
        path: String,
    },
    Buttons {
        buttons: Vec<Button>,
    },
    #[cfg_attr(feature = "schema", schemars(skip))]
    Input {
        placeholder: String,
        button: String,
        action: Value,
    },
    Pick {
        label: String,
        choices: Vec<Choice>,
        #[serde(
            default,
            deserialize_with = "that_is_there",
            skip_serializing_if = "Option::is_none"
        )]
        chosen: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        does: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        none: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create: Option<Choice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    #[cfg_attr(feature = "schema", schemars(skip))]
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
    Shares {
        shares: Vec<Share>,
    },
    Table {
        head: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    #[cfg_attr(feature = "schema", schemars(skip))]
    PullRequest(Box<PullRequestView>),
    #[cfg_attr(feature = "schema", schemars(skip))]
    PullRequests {
        groups: Vec<PrGroup>,
    },
    #[cfg_attr(feature = "schema", schemars(skip))]
    Terminal {
        terminal: String,
    },
    #[cfg_attr(feature = "schema", schemars(skip))]
    Page {
        url: Option<String>,
    },
    Nothing {
        title: String,
        #[serde(default)]
        text: String,
        #[cfg_attr(feature = "schema", schemars(skip))]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        button: Option<Button>,
    },
    Html(Box<Html>),
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Html {
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Vec<WorkOf>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkOf {
    pub thread: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<String>,
}

impl Html {
    pub const LARGEST_DATA: usize = 300 * 1024;
    pub const LONGEST_TEXT: usize = 20_000;

    fn mistake(&self) -> Option<&'static str> {
        let data = serde_json::to_vec(&self.data);
        let is_too_big = data.is_ok_and(|its| its.len() > Self::LARGEST_DATA);
        let is_too_long = self.text.chars().count() > Self::LONGEST_TEXT;
        is_too_big
            .then_some("data of ui.html can be 300 KB at most")
            .or(is_too_long.then_some("text of ui.html can have 20,000 characters at most"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choice {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Share {
    pub label: String,
    pub value: f64,
    pub says: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Point {
    pub value: Option<f64>,
    pub says: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Icon {
    Folder,
    File,
    Passed,
    Failed,
    Running,
    Skipped,
    Person,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Row {
    pub icon: Option<Icon>,
    pub title: String,
    pub mono: bool,
    pub detail: String,
    pub counts: Option<(u32, u32)>,
    pub body: Option<String>,
    pub indent: u32,
    pub open: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trend: Vec<Point>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    pub buttons: Vec<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct GraphBox {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(with = "Option<String>"))]
    pub thread: Option<ThreadId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub below: Option<String>,
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<Value>,
}

impl GraphBox {
    pub fn id(&self) -> Option<String> {
        let thread = self.thread.map(|thread| thread.to_string());
        thread.or_else(|| self.id.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Button {
    pub label: String,
    #[serde(flatten)]
    pub does: Does,
    #[serde(default)]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Asks>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Asks {
    pub label: String,
    #[serde(default)]
    pub initial: String,
}

impl Asks {
    pub const LONGEST: usize = 80;

    pub fn takes(typed: &str) -> Option<&str> {
        let text = typed.trim();
        let fits = !text.is_empty() && text.chars().count() <= Self::LONGEST;
        fits.then_some(text)
    }

    pub fn says(action: &Value, text: &str) -> Value {
        let mut about = json!({"text": text});
        if let Some(its) = action.get("about") {
            about["about"] = its.clone();
        }
        json!({"does": action["does"], "about": about})
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Does {
    Action(Value),
    Link(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Step {
    pub label: String,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub open: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Search {
    pub label: String,
    #[serde(default)]
    pub typed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Value>,
}

impl Search {
    pub const LONGEST: usize = 200;

    pub fn at(&self, typed: &str) -> Value {
        let typed: String = typed.trim().chars().take(Self::LONGEST).collect();
        let open = self.open.clone().filter(Value::is_object);
        let mut at = open.unwrap_or_default();
        if !typed.is_empty() {
            at["typed"] = json!(typed);
        }
        at
    }

    pub fn mistake(&self) -> Option<&'static str> {
        let opens = self.open.as_ref();
        let is_fine = opens.is_none_or(Value::is_object);
        (!is_fine).then_some("what ui.search opens has to be an object")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Around {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trail: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<Search>,
}

impl View {
    pub fn has_a_kind(name: &str) -> bool {
        !matches!(
            serde_json::from_value(json!({"view": name})),
            Ok(Self::Unknown)
        )
    }

    pub fn is_only_for_meh(&self) -> bool {
        match self {
            Self::Page { .. }
            | Self::Terminal { .. }
            | Self::PullRequest(_)
            | Self::PullRequests { .. } => true,
            Self::Column { children } => children.iter().any(Self::is_only_for_meh),
            _ => false,
        }
    }

    pub fn files(&self) -> Vec<&str> {
        match self {
            Self::Column { children } => children.iter().flat_map(Self::files).collect(),
            Self::File { path }
            | Self::Code {
                path, saves: true, ..
            } => vec![path],
            _ => vec![],
        }
    }

    pub fn mistake(&self) -> Option<&'static str> {
        const ASKS: &str = "a button can only ask for text in ui.buttons";
        const OPENS_TWO: &str = "a row has either thread or open, not both";
        const COLUMNS: &str = "ui.table takes 2 to 5 columns, with as many in each row";
        const IS_WHOLE: &str = "ui.html fills the view, so it can't be in a column";
        let asks = |button: &Button| button.ask.is_some();
        match self {
            Self::Column { children } if children.iter().any(Self::is_html) => Some(IS_WHOLE),
            Self::Html(its) => its.mistake(),
            Self::Column { children } => children.iter().find_map(Self::mistake),
            Self::Rows { rows, .. } => {
                let opens_two = |row: &Row| row.thread.is_some() && row.open.is_some();
                let asks = rows.iter().flat_map(|row| &row.buttons).any(asks);
                let opens_two = rows.iter().any(opens_two).then_some(OPENS_TWO);
                asks.then_some(ASKS).or(opens_two)
            }
            Self::Nothing { button, .. } => button.as_ref().is_some_and(asks).then_some(ASKS),
            Self::Table { head, rows } => {
                let is_even = rows.iter().all(|row| row.len() == head.len());
                (!is_even || !(2..=5).contains(&head.len())).then_some(COLUMNS)
            }
            _ => None,
        }
    }

    fn is_on_top(&self) -> bool {
        matches!(
            self,
            Self::Pick {
                does: None,
                none: None,
                create: None,
                ..
            }
        )
    }

    pub fn on_top(&self) -> &[Self] {
        let Self::Column { children } = self else {
            return &[];
        };
        let ends = children.iter().position(|child| !child.is_on_top());
        &children[..ends.unwrap_or(children.len())]
    }

    #[must_use]
    pub fn below_the_top(&self) -> Self {
        let on_top = self.on_top();
        let Self::Column { children } = self else {
            return self.clone();
        };
        let details = on_top.iter().filter_map(|pick| match pick {
            Self::Pick { detail, .. } => detail.clone().map(|text| Self::Quiet { text }),
            _ => None,
        });
        let rest = children[on_top.len()..].iter().cloned();
        Self::Column {
            children: details.chain(rest).collect(),
        }
    }

    pub fn is_chosen_on_top(&self, at: &Value) -> bool {
        let is_it = |pick: &Self| matches!(pick, Self::Pick { chosen: Some(its), .. } if its == at);
        self.on_top().iter().any(is_it)
    }

    pub fn makes_a_new_one(&self) -> bool {
        match self {
            Self::Column { children } => children.iter().any(Self::makes_a_new_one),
            Self::Pick { create, chosen, .. } => {
                let create = create.as_ref().map(|its| &its.value);
                create.is_some() && create == chosen.as_ref()
            }
            _ => false,
        }
    }

    pub fn threads(&self) -> Vec<ThreadId> {
        match self {
            Self::Column { children } => children.iter().flat_map(Self::threads).collect(),
            Self::Graph { boxes } => boxes.iter().filter_map(|it| it.thread).collect(),
            _ => vec![],
        }
    }

    fn is_html(&self) -> bool {
        matches!(self, Self::Html(_))
    }

    pub fn html(&self) -> Option<&Html> {
        match self {
            Self::Html(its) => Some(its),
            _ => None,
        }
    }

    pub fn has_a_graph(&self) -> bool {
        match self {
            Self::Column { children } => children.iter().any(Self::has_a_graph),
            Self::Graph { .. } => true,
            _ => false,
        }
    }

    pub fn has_actions(&self) -> bool {
        let acts = |button: &Button| matches!(button.does, Does::Action(_));
        match self {
            Self::Column { children } => children.iter().any(Self::has_actions),
            Self::Buttons { buttons } => buttons.iter().any(acts),
            Self::Nothing { button, .. } => button.iter().any(acts),
            Self::Rows { rows, .. } => rows.iter().any(|row| row.buttons.iter().any(acts)),
            Self::Pick { does, .. } => does.is_some(),
            Self::Input { .. } => true,
            _ => false,
        }
    }

    pub fn rows(rows: Vec<Row>) -> Self {
        Self::Rows { rows, find: None }
    }

    pub fn nothing(title: impl Into<String>) -> Self {
        Self::nothing_since(title, "")
    }

    pub fn nothing_since(title: impl Into<String>, why: impl Into<String>) -> Self {
        Self::Nothing {
            title: title.into(),
            text: why.into(),
            button: None,
        }
    }

    pub fn no_folder() -> Self {
        Self::nothing_since(
            "No folder",
            "It's been cleaned up. Send a message to bring it back.",
        )
    }
}

impl Button {
    pub fn new(label: impl Into<String>, action: Value) -> Self {
        Self {
            label: label.into(),
            does: Does::Action(action),
            primary: false,
            confirm: None,
            ask: None,
        }
    }

    pub fn link(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            does: Does::Link(url.into()),
            primary: false,
            confirm: None,
            ask: None,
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

pub const TERMINAL_PANEL: &str = "terminal";
pub const MEHS_PANELS: [&str; 4] = [PULL_REQUEST_PANEL, TERMINAL_PANEL, "preview", "info"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub badge: Option<u32>,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub glance: Option<Glance>,
    #[serde(default)]
    pub below: bool,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Button>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glance {
    pub says: String,
    pub counts: Option<(u32, u32)>,
    pub more: String,
    pub failed: bool,
}

impl Glance {
    pub fn new(says: impl Into<String>, more: impl Into<String>) -> Self {
        Self {
            says: says.into(),
            more: more.into(),
            ..Self::default()
        }
    }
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

    #[test]
    fn a_part_from_a_newer_meh_leaves_the_rest() {
        let view = json!({"view": "column", "children": [
            {"view": "hologram", "beams": [1, 2]},
            {"view": "rows", "rows": [{"title": "a.rs", "icon": "comet"}]},
        ]});
        let row = Row {
            title: "a.rs".into(),
            icon: Some(Icon::Unknown),
            ..Row::default()
        };
        let children = vec![View::Unknown, View::rows(vec![row])];
        assert_eq!(
            serde_json::from_value::<View>(view).unwrap(),
            View::Column { children }
        );
    }

    #[test]
    fn a_tab_from_an_older_mehd_has_only_its_name() {
        let tab: Tab =
            serde_json::from_str(r#"{"id":"changes","name":"Changes","badge":3}"#).unwrap();
        assert_eq!((tab.name.as_str(), tab.badge), ("Changes", Some(3)));
        assert_eq!((tab.glance, tab.url, tab.below), (None, None, false));
        assert_eq!(tab.next, None);
    }

    #[test]
    fn what_is_typed_goes_with_what_a_search_opens() {
        let search = |open: Value| -> Search {
            serde_json::from_value(json!({"label": "Find", "open": open})).unwrap()
        };
        let its = search(json!({"file": "src"}));
        assert_eq!(its.at(" a b "), json!({"file": "src", "typed": "a b"}));
        assert_eq!(its.at("  "), json!({"file": "src"}));
        assert_eq!(search(Value::Null).at("a"), json!({"typed": "a"}));
        assert_eq!(search(Value::Null).at(""), Value::Null);
        let long = its.at(&"é".repeat(Search::LONGEST + 1));
        let typed = long["typed"].as_str().unwrap();
        assert_eq!(typed.chars().count(), Search::LONGEST);
        assert_eq!(search(Value::Null).mistake(), None);
        for odd in [json!("src"), json!(1), json!([1])] {
            assert!(search(odd).mistake().is_some());
        }
    }

    #[test]
    fn a_table_is_even_and_a_row_opens_one_thing() {
        let table = |columns: usize, cells: usize| View::Table {
            head: vec![String::new(); columns],
            rows: vec![vec![String::new(); cells]],
        };
        for (columns, cells, is_fine) in [(1, 1, false), (2, 2, true), (5, 5, true), (6, 6, false)]
        {
            assert_eq!(table(columns, cells).mistake().is_none(), is_fine);
        }
        assert!(table(3, 2).mistake().is_some());
        let row = |thread: bool, open: bool| {
            let row = Row {
                thread: thread.then(String::new),
                open: open.then_some(Value::Null),
                ..Row::default()
            };
            let children = vec![View::rows(vec![row])];
            View::Column { children }.mistake().is_none()
        };
        assert!(row(true, false) && row(false, true) && !row(true, true));
    }

    #[test]
    fn picks_that_come_first_are_on_top_and_what_they_say_stays_below() {
        let pick = |more: Value| {
            let mut its = json!({"view": "pick", "label": "Time", "choices": [], "chosen": 30});
            let more = more.as_object().unwrap().clone();
            its.as_object_mut().unwrap().extend(more);
            serde_json::from_value::<View>(its).unwrap()
        };
        let quiet = |text: &str| View::Quiet { text: text.into() };
        let (plain, told) = (pick(json!({})), pick(json!({"detail": "An estimate."})));
        let children = vec![plain.clone(), told.clone(), quiet("Fine."), plain.clone()];
        let view = View::Column { children };
        assert_eq!(view.on_top(), [plain.clone(), told]);
        let below = vec![quiet("An estimate."), quiet("Fine."), plain];
        assert_eq!(view.below_the_top(), View::Column { children: below });
        assert!(view.is_chosen_on_top(&json!(30)) && !view.is_chosen_on_top(&json!(7)));

        for acts in [json!({"does": "send"}), json!({"none": "Off"})] {
            let children = vec![pick(acts)];
            let view = View::Column { children };
            assert!(view.on_top().is_empty(), "it chooses something to keep");
            assert_eq!(view.below_the_top(), view);
        }
        assert_eq!(quiet("Fine.").below_the_top(), quiet("Fine."));
    }

    #[test]
    fn views_survive_json() {
        let button = Button::new("Merge", json!({"do": "merge"}))
            .primary()
            .confirm("Sure?");
        let row = Row {
            title: "a".into(),
            counts: Some((1, 2)),
            thread: Some("one from another service".into()),
            trend: vec![Point {
                value: None,
                says: "Nothing".into(),
            }],
            ..Row::default()
        };
        let view = View::Column {
            children: vec![
                View::Buttons {
                    buttons: vec![button, Button::link("Open", "https://x")],
                },
                View::rows(vec![row]),
                View::Facts {
                    rows: vec![("Branch".into(), "main".into())],
                    code: vec!["Branch".into()],
                },
            ],
        };
        let json = serde_json::to_string(&Shown { view, toast: None }).unwrap();
        let back: Shown = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }
}
