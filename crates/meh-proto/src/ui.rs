pub mod artifact;
pub mod html_page;
mod plain_text;
mod pull_request;
#[cfg(feature = "schema")]
mod schema;
pub mod select;

pub use self::pull_request::{CheckRow, Gate, PrGroup, PrRow, PullRequestView, Said, Standing};
#[cfg(feature = "schema")]
pub use self::schema::schema;

use crate::{
    extension::{ExtensionId, PageId},
    id::{ProjectId, ThreadId},
    pr::PULL_REQUEST_PANEL,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::{fmt, str::FromStr};

pub const EXTENSION_PAGE: &str = "meh://extension/";

pub fn that_is_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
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
    Status {
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    Notice {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    CopyField {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        primary: bool,
    },
    Markdown {
        text: String,
    },
    Facts {
        rows: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        code: Vec<String>,
    },
    Rows {
        rows: Vec<Row>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        find: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_ms: Option<f64>,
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
    Stats {
        stats: Vec<Stat>,
    },
    Chart {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
        labels: Vec<String>,
        series: Vec<ChartSeries>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        markers: Vec<ChartMarker>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<ChartUnit>,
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
    pub threads: Option<Vec<ThreadRef>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThreadRef {
    pub thread: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

impl Html {
    pub const MAX_DATA_BYTES: usize = 300 * 1024;
    pub const MAX_TEXT_CHARS: usize = 20_000;

    fn mistake(&self) -> Option<&'static str> {
        let data = serde_json::to_vec(&self.data);
        let is_too_big = data.is_ok_and(|its| its.len() > Self::MAX_DATA_BYTES);
        let is_too_long = self.text.chars().count() > Self::MAX_TEXT_CHARS;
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
pub enum Tone {
    Good,
    Warn,
    Bad,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Stat {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum ChartUnit {
    Ms,
    Percent,
    Count,
    Usd,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChartSeries {
    pub label: String,
    pub values: Vec<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChartMarker {
    pub at: usize,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PromptTarget {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl PromptTarget {
    pub fn mistake(&self) -> Option<&'static str> {
        html_page::validate_prompt(&self.text, self.source.as_deref())
    }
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
    Project,
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PageDestination {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageId>,
    #[serde(default)]
    pub at: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RowTiming {
    pub start_ms: f64,
    pub duration_ms: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Row {
    pub icon: Option<Icon>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    pub title: String,
    pub mono: bool,
    pub detail: String,
    pub counts: Option<(u32, u32)>,
    pub body: Option<String>,
    pub indent: u32,
    pub open: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<PageDestination>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trend: Vec<Point>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<RowTiming>,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Button {
    pub label: String,
    #[serde(flatten)]
    pub does: Does,
    #[serde(default)]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub danger: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Asks>,
}

impl<'de> Deserialize<'de> for Button {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut map = serde_json::Map::<String, Value>::deserialize(deserializer)?;
        let label = map
            .remove("label")
            .ok_or_else(|| serde::de::Error::missing_field("label"))
            .and_then(|v| String::deserialize(v).map_err(serde::de::Error::custom))?;
        let primary = match map.remove("primary") {
            Some(v) => bool::deserialize(v).map_err(serde::de::Error::custom)?,
            None => false,
        };
        let danger = match map.remove("danger") {
            Some(v) => bool::deserialize(v).map_err(serde::de::Error::custom)?,
            None => false,
        };
        let quiet = match map.remove("quiet") {
            Some(v) => bool::deserialize(v).map_err(serde::de::Error::custom)?,
            None => false,
        };
        let confirm = match map.remove("confirm") {
            Some(Value::Null) | None => None,
            Some(v) => Some(String::deserialize(v).map_err(serde::de::Error::custom)?),
        };
        let ask = match map.remove("ask") {
            Some(Value::Null) | None => None,
            Some(v) => Some(Asks::deserialize(v).map_err(serde::de::Error::custom)?),
        };
        let known_count = ["action", "link", "copy", "prompt", "destination", "sign_in"]
            .into_iter()
            .filter(|k| map.contains_key(*k))
            .count();
        let does = if known_count > 1 {
            return Err(serde::de::Error::custom(
                "button has more than one action kind",
            ));
        } else if let Some(v) = map.remove("action") {
            Does::Action(v)
        } else if let Some(v) = map.remove("link") {
            Does::Link(String::deserialize(v).map_err(serde::de::Error::custom)?)
        } else if let Some(v) = map.remove("copy") {
            Does::Copy(String::deserialize(v).map_err(serde::de::Error::custom)?)
        } else if let Some(v) = map.remove("prompt") {
            Does::Prompt(PromptTarget::deserialize(v).map_err(serde::de::Error::custom)?)
        } else if let Some(v) = map.remove("destination") {
            Does::Destination(PageDestination::deserialize(v).map_err(serde::de::Error::custom)?)
        } else if let Some(v) = map.remove("sign_in") {
            Does::SignIn(bool::deserialize(v).map_err(serde::de::Error::custom)?)
        } else if !map.is_empty() {
            Does::Unknown
        } else {
            return Err(serde::de::Error::custom("button is missing what it does"));
        };
        Ok(Self {
            label,
            does,
            primary,
            danger,
            quiet,
            confirm,
            ask,
        })
    }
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

pub const MAX_COPY_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Does {
    Action(Value),
    Link(String),
    Copy(String),
    Prompt(PromptTarget),
    Destination(PageDestination),
    SignIn(bool),
    #[cfg_attr(feature = "schema", schemars(skip))]
    #[serde(other)]
    Unknown,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_ms: Option<u64>,
}

impl View {
    pub fn is_only_for_meh(&self) -> bool {
        match self {
            Self::Page { .. }
            | Self::Terminal { .. }
            | Self::PullRequest(_)
            | Self::PullRequests { .. }
            | Self::Input { .. }
            | Self::Bars { .. } => true,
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
        const OPENS_TWO: &str = "a row can only have one of thread, open, or destination";
        const TOTAL_MS: &str = "ui.rows total_ms must be a finite number greater than 0";
        const ROW_TIMING: &str =
            "each row timing needs finite non-negative start_ms and duration_ms";
        const TIMING_NEEDS_TOTAL: &str = "ui.rows with row timing needs a positive total_ms";
        const COLUMNS: &str = "ui.table takes 2 to 5 columns, with as many in each row";
        const IS_WHOLE: &str = "ui.html fills the view, so it can't be in a column";
        const STATS: &str = "ui.stats takes 1 to 6 stats, each with a label and a value";
        const CHART_SERIES: &str = "ui.chart takes 1 to 4 series";
        const CHART_LABELS: &str = "ui.chart takes 2 to 120 labels";
        const CHART_VALUES: &str =
            "each series in ui.chart needs a finite non-negative number or null for every label";
        const CHART_MARKERS: &str = "ui.chart takes at most 12 markers within its labels";
        const COPY_TOO_LONG: &str = "ui.copy text must be non-empty and at most 16 KiB";
        const COPY_FIELD_TOO_LONG: &str = "ui.copy_field value can be 16 KiB at most";
        let asks = |button: &Button| button.ask.is_some();
        let button_mistake = |button: &Button| match &button.does {
            Does::Prompt(prompt) => prompt.mistake(),
            Does::Copy(text) if text.is_empty() || text.len() > MAX_COPY_BYTES => {
                Some(COPY_TOO_LONG)
            }
            Does::Action(_)
            | Does::Link(_)
            | Does::Copy(_)
            | Does::Destination(_)
            | Does::SignIn(_)
            | Does::Unknown => None,
        };
        match self {
            Self::Column { children } if children.iter().any(Self::is_html) => Some(IS_WHOLE),
            Self::Html(its) => its.mistake(),
            Self::Column { children } => children.iter().find_map(Self::mistake),
            Self::Buttons { buttons } => buttons.iter().find_map(button_mistake),
            Self::Rows { rows, total_ms, .. } => {
                if let Some(total) = total_ms
                    && (!total.is_finite() || *total <= 0.0)
                {
                    return Some(TOTAL_MS);
                }
                let bad_timing = |row: &Row| {
                    row.timing.as_ref().is_some_and(|its| {
                        !its.start_ms.is_finite()
                            || its.start_ms < 0.0
                            || !its.duration_ms.is_finite()
                            || its.duration_ms < 0.0
                    })
                };
                if rows.iter().any(bad_timing) {
                    return Some(ROW_TIMING);
                }
                if rows.iter().any(|row| row.timing.is_some()) && total_ms.is_none() {
                    return Some(TIMING_NEEDS_TOTAL);
                }
                let opens_two = |row: &Row| {
                    usize::from(row.thread.is_some())
                        + usize::from(row.open.is_some())
                        + usize::from(row.destination.is_some())
                        > 1
                };
                let asks = rows.iter().flat_map(|row| &row.buttons).any(asks);
                let button = rows
                    .iter()
                    .flat_map(|row| &row.buttons)
                    .find_map(button_mistake);
                let opens_two = rows.iter().any(opens_two).then_some(OPENS_TWO);
                asks.then_some(ASKS).or(button).or(opens_two)
            }
            Self::Nothing { button, .. } => button
                .as_ref()
                .is_some_and(asks)
                .then_some(ASKS)
                .or_else(|| button.as_ref().and_then(button_mistake)),
            Self::Stats { stats } => {
                let is_fine = (1..=6).contains(&stats.len())
                    && stats
                        .iter()
                        .all(|stat| !stat.label.trim().is_empty() && !stat.value.trim().is_empty());
                (!is_fine).then_some(STATS)
            }
            Self::Chart {
                labels,
                series,
                markers,
                ..
            } => {
                if !(1..=4).contains(&series.len()) {
                    return Some(CHART_SERIES);
                }
                if !(2..=120).contains(&labels.len()) {
                    return Some(CHART_LABELS);
                }
                let values_ok = series.iter().all(|its| {
                    its.values.len() == labels.len()
                        && its
                            .values
                            .iter()
                            .flatten()
                            .all(|value| value.is_finite() && *value >= 0.0)
                });
                if !values_ok {
                    return Some(CHART_VALUES);
                }
                let markers_ok =
                    markers.len() <= 12 && markers.iter().all(|marker| marker.at < labels.len());
                (!markers_ok).then_some(CHART_MARKERS)
            }
            Self::Table { head, rows } => {
                let is_even = rows.iter().all(|row| row.len() == head.len());
                (!is_even || !(2..=5).contains(&head.len())).then_some(COLUMNS)
            }
            Self::CopyField { value, .. } if value.len() > MAX_COPY_BYTES => {
                Some(COPY_FIELD_TOO_LONG)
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

    pub fn has_prompts(&self) -> bool {
        let prompts = |button: &Button| matches!(button.does, Does::Prompt(_));
        match self {
            Self::Column { children } => children.iter().any(Self::has_prompts),
            Self::Buttons { buttons } => buttons.iter().any(prompts),
            Self::Nothing { button, .. } => button.iter().any(prompts),
            Self::Rows { rows, .. } => rows.iter().any(|row| row.buttons.iter().any(prompts)),
            _ => false,
        }
    }

    pub fn has_sign_ins(&self) -> bool {
        let signs_in = |button: &Button| matches!(button.does, Does::SignIn(_));
        match self {
            Self::Column { children } => children.iter().any(Self::has_sign_ins),
            Self::Buttons { buttons } => buttons.iter().any(signs_in),
            Self::Nothing { button, .. } => button.iter().any(signs_in),
            Self::Rows { rows, .. } => rows.iter().any(|row| row.buttons.iter().any(signs_in)),
            _ => false,
        }
    }

    pub fn uses_api_19(&self) -> bool {
        let prompts = |button: &Button| matches!(button.does, Does::Prompt(_));
        match self {
            Self::Stats { .. } | Self::Chart { .. } => true,
            Self::Column { children } => children.iter().any(Self::uses_api_19),
            Self::Buttons { buttons } => buttons.iter().any(prompts),
            Self::Nothing { button, .. } => button.iter().any(prompts),
            Self::Rows { rows, .. } => rows
                .iter()
                .any(|row| row.tone.is_some() || row.buttons.iter().any(prompts)),
            _ => false,
        }
    }

    pub fn has_timing(&self) -> bool {
        match self {
            Self::Column { children } => children.iter().any(Self::has_timing),
            Self::Rows { rows, total_ms, .. } => {
                total_ms.is_some() || rows.iter().any(|row| row.timing.is_some())
            }
            _ => false,
        }
    }

    pub fn destinations(&self) -> Vec<&PageDestination> {
        fn of_button(button: &Button) -> Option<&PageDestination> {
            match &button.does {
                Does::Destination(dest) => Some(dest),
                Does::Action(_)
                | Does::Link(_)
                | Does::Copy(_)
                | Does::Prompt(_)
                | Does::SignIn(_)
                | Does::Unknown => None,
            }
        }
        match self {
            Self::Column { children } => children.iter().flat_map(Self::destinations).collect(),
            Self::Buttons { buttons } => buttons.iter().filter_map(of_button).collect(),
            Self::Nothing { button, .. } => button.iter().filter_map(of_button).collect(),
            Self::Rows { rows, .. } => rows
                .iter()
                .flat_map(|row| {
                    row.destination
                        .iter()
                        .chain(row.buttons.iter().filter_map(of_button))
                })
                .collect(),
            _ => vec![],
        }
    }

    pub fn strip_destinations(&mut self) {
        let keep = |button: &Button| !matches!(button.does, Does::Destination(_));
        match self {
            Self::Column { children } => children.iter_mut().for_each(Self::strip_destinations),
            Self::Buttons { buttons } => buttons.retain(keep),
            Self::Nothing { button, .. } => {
                button.take_if(|button| !keep(button));
            }
            Self::Rows { rows, .. } => {
                for row in rows {
                    row.destination = None;
                    row.buttons.retain(keep);
                }
            }
            _ => {}
        }
    }

    pub fn strip_prompts(&mut self) {
        let keep = |button: &Button| !matches!(button.does, Does::Prompt(_));
        match self {
            Self::Column { children } => children.iter_mut().for_each(Self::strip_prompts),
            Self::Buttons { buttons } => buttons.retain(keep),
            Self::Nothing { button, .. } => {
                button.take_if(|button| !keep(button));
            }
            Self::Rows { rows, .. } => {
                for row in rows {
                    row.buttons.retain(keep);
                }
            }
            _ => {}
        }
    }

    pub fn strip_copies(&mut self) {
        let keep = |button: &Button| !matches!(button.does, Does::Copy(_));
        match self {
            Self::Column { children } => children.iter_mut().for_each(Self::strip_copies),
            Self::CopyField { value, label, .. } => {
                let text = match label.as_deref().filter(|s| !s.is_empty()) {
                    Some(l) if !value.is_empty() => format!("{l}: {value}"),
                    Some(l) => l.to_owned(),
                    None => value.clone(),
                };
                *self = Self::Text { text };
            }
            Self::Buttons { buttons } => buttons.retain(keep),
            Self::Nothing { button, .. } => {
                button.take_if(|button| !keep(button));
            }
            Self::Rows { rows, .. } => {
                for row in rows {
                    row.buttons.retain(keep);
                }
            }
            _ => {}
        }
    }

    pub fn rows(rows: Vec<Row>) -> Self {
        Self::Rows {
            rows,
            find: None,
            total_ms: None,
        }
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
            danger: false,
            quiet: false,
            confirm: None,
            ask: None,
        }
    }

    pub fn link(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            does: Does::Link(url.into()),
            primary: false,
            danger: false,
            quiet: false,
            confirm: None,
            ask: None,
        }
    }

    pub fn prompt(label: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            does: Does::Prompt(PromptTarget {
                text: text.into(),
                source: None,
            }),
            primary: false,
            danger: false,
            quiet: false,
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

    pub fn danger(self) -> Self {
        Self {
            danger: true,
            ..self
        }
    }

    pub fn quiet(self) -> Self {
        Self {
            quiet: true,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageGlance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

impl PageGlance {
    pub const MAX_LATEST_BYTES: usize = 128;

    pub fn normalized(mut self) -> Result<Option<Self>, &'static str> {
        if self.tone == Some(Tone::Unknown) {
            return Err("page.glance tone must be good, warn, or bad");
        }
        if let Some(latest) = self.latest {
            if latest.chars().any(char::is_control) {
                return Err("page.glance latest can't contain control characters");
            }
            let trimmed = latest.trim();
            if trimmed.is_empty() {
                return Err("page.glance latest can't be empty");
            }
            if trimmed.len() > Self::MAX_LATEST_BYTES {
                return Err("page.glance latest can be 128 bytes at most");
            }
            self.latest = Some(trimmed.to_owned());
        }
        if self.latest.is_none() && self.unread.is_none() {
            return Ok(None);
        }
        Ok(Some(self))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageUnread {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

impl PageUnread {
    pub fn severity(self) -> u8 {
        match self.tone {
            Some(Tone::Bad) => 3,
            Some(Tone::Warn) => 2,
            None | Some(Tone::Unknown) => 1,
            Some(Tone::Good) => 0,
        }
    }

    pub fn most_urgent(all: impl IntoIterator<Item = Self>) -> Option<Self> {
        all.into_iter().max_by_key(|its| its.severity())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum PageKey {
    Account {
        extension: ExtensionId,
        page: Option<PageId>,
    },
    Project {
        project: ProjectId,
        extension: ExtensionId,
        page: Option<PageId>,
    },
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not the key of a page")]
pub struct NotAPageKey;

impl PageKey {
    pub fn extension(self) -> ExtensionId {
        match self {
            Self::Account { extension, .. } | Self::Project { extension, .. } => extension,
        }
    }

    pub fn page(self) -> Option<PageId> {
        match self {
            Self::Account { page, .. } | Self::Project { page, .. } => page,
        }
    }

    pub fn project(self) -> Option<ProjectId> {
        match self {
            Self::Account { .. } => None,
            Self::Project { project, .. } => Some(project),
        }
    }
}

impl fmt::Display for PageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Account {
                extension,
                page: None,
            } => write!(f, "account:{extension}"),
            Self::Account {
                extension,
                page: Some(page),
            } => write!(f, "account:{extension}/{page}"),
            Self::Project {
                project,
                extension,
                page: None,
            } => write!(f, "project:{project}/{extension}"),
            Self::Project {
                project,
                extension,
                page: Some(page),
            } => write!(f, "project:{project}/{extension}/{page}"),
        }
    }
}

impl FromStr for PageKey {
    type Err = NotAPageKey;

    fn from_str(key: &str) -> Result<Self, Self::Err> {
        if let Some(rest) = key.strip_prefix("account:") {
            let (extension, page) = match rest.split_once('/') {
                None => (rest.parse().map_err(|_| NotAPageKey)?, None),
                Some((ext, page)) => (
                    ext.parse().map_err(|_| NotAPageKey)?,
                    Some(page.parse().map_err(|_| NotAPageKey)?),
                ),
            };
            return Ok(Self::Account { extension, page });
        }
        if let Some(rest) = key.strip_prefix("project:") {
            let (project, rest) = rest.split_once('/').ok_or(NotAPageKey)?;
            let project = project.parse().map_err(|_| NotAPageKey)?;
            let (extension, page) = match rest.split_once('/') {
                None => (rest.parse().map_err(|_| NotAPageKey)?, None),
                Some((ext, page)) => (
                    ext.parse().map_err(|_| NotAPageKey)?,
                    Some(page.parse().map_err(|_| NotAPageKey)?),
                ),
            };
            return Ok(Self::Project {
                project,
                extension,
                page,
            });
        }
        Err(NotAPageKey)
    }
}

impl TryFrom<String> for PageKey {
    type Error = NotAPageKey;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        key.parse()
    }
}

impl From<PageKey> for String {
    fn from(key: PageKey) -> Self {
        key.to_string()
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
    fn stats_chart_tone_and_prompt_validate_and_survive_json() {
        let stats = View::Stats {
            stats: vec![Stat {
                label: "Errors".into(),
                value: "142".into(),
                detail: "+18%".into(),
                tone: Some(Tone::Bad),
            }],
        };
        assert_eq!(stats.mistake(), None);
        assert!(View::Stats { stats: vec![] }.mistake().is_some());
        assert!(
            View::Stats {
                stats: vec![
                    Stat {
                        label: "a".into(),
                        value: "1".into(),
                        detail: String::new(),
                        tone: None,
                    };
                    7
                ],
            }
            .mistake()
            .is_some()
        );
        assert!(
            View::Stats {
                stats: vec![Stat {
                    label: " ".into(),
                    value: "1".into(),
                    detail: String::new(),
                    tone: None,
                }],
            }
            .mistake()
            .is_some()
        );

        let chart = View::Chart {
            label: "Latency".into(),
            labels: vec!["00:00".into(), "01:00".into()],
            series: vec![ChartSeries {
                label: "p95".into(),
                values: vec![Some(42.0), None],
                tone: Some(Tone::Warn),
            }],
            markers: vec![ChartMarker {
                at: 1,
                label: "v2.1".into(),
                detail: "Deployed".into(),
            }],
            unit: Some(ChartUnit::Ms),
        };
        assert_eq!(chart.mistake(), None);
        assert!(
            View::Chart {
                label: String::new(),
                labels: vec!["00:00".into()],
                series: vec![ChartSeries {
                    label: "p95".into(),
                    values: vec![Some(1.0)],
                    tone: None,
                }],
                markers: vec![],
                unit: None,
            }
            .mistake()
            .is_some()
        );
        assert!(
            View::Chart {
                label: String::new(),
                labels: vec!["a".into(), "b".into()],
                series: vec![ChartSeries {
                    label: "p95".into(),
                    values: vec![Some(-1.0), Some(2.0)],
                    tone: None,
                }],
                markers: vec![],
                unit: None,
            }
            .mistake()
            .is_some()
        );
        assert!(
            View::Chart {
                label: String::new(),
                labels: vec!["a".into(), "b".into()],
                series: vec![ChartSeries {
                    label: "p95".into(),
                    values: vec![Some(1.0), Some(2.0)],
                    tone: None,
                }],
                markers: vec![ChartMarker {
                    at: 2,
                    label: "oob".into(),
                    detail: String::new(),
                }],
                unit: None,
            }
            .mistake()
            .is_some()
        );

        let prompt_button = Button {
            label: "Investigate".into(),
            does: Does::Prompt(PromptTarget {
                text: "Look at CALC-4".into(),
                source: Some("acme/api".into()),
            }),
            primary: true,
            danger: false,
            quiet: false,
            confirm: None,
            ask: None,
        };
        let prompt_view = View::Buttons {
            buttons: vec![prompt_button.clone()],
        };
        assert_eq!(prompt_view.mistake(), None);
        assert!(!prompt_view.has_actions());
        assert_eq!(
            serde_json::to_value(&prompt_button).unwrap(),
            json!({
                "label": "Investigate",
                "prompt": {"text": "Look at CALC-4", "source": "acme/api"},
                "primary": true,
            })
        );
        assert!(
            View::Buttons {
                buttons: vec![Button::prompt("Go", "   ")],
            }
            .mistake()
            .is_some()
        );

        let unknown: View = serde_json::from_value(json!({
            "view": "chart",
            "labels": ["a", "b"],
            "series": [{"label": "s", "values": [1, 2], "tone": "future"}],
            "unit": "bytes"
        }))
        .unwrap();
        assert!(matches!(
            unknown,
            View::Chart {
                unit: Some(ChartUnit::Unknown),
                ..
            }
        ));
    }

    #[test]
    fn page_glance_validation_and_unread_priority() {
        assert_eq!(
            PageGlance {
                latest: Some("  inv-42  ".into()),
                unread: None,
                tone: Some(Tone::Warn),
            }
            .normalized(),
            Ok(Some(PageGlance {
                latest: Some("inv-42".into()),
                unread: None,
                tone: Some(Tone::Warn),
            }))
        );
        assert_eq!(
            PageGlance {
                latest: None,
                unread: None,
                tone: Some(Tone::Bad),
            }
            .normalized(),
            Ok(None)
        );
        assert_eq!(
            PageGlance {
                latest: Some("a".repeat(PageGlance::MAX_LATEST_BYTES)),
                unread: None,
                tone: None,
            }
            .normalized()
            .unwrap()
            .unwrap()
            .latest
            .as_deref()
            .map(str::len),
            Some(PageGlance::MAX_LATEST_BYTES)
        );
        for bad in [
            PageGlance {
                latest: Some("   ".into()),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("a".repeat(PageGlance::MAX_LATEST_BYTES + 1)),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("line1\nline2".into()),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("nul\0byte".into()),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("del\x7fchar".into()),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("c1\u{0085}char".into()),
                ..PageGlance::default()
            },
            PageGlance {
                latest: Some("ok".into()),
                unread: None,
                tone: Some(Tone::Unknown),
            },
        ] {
            assert!(bad.clone().normalized().is_err(), "{bad:?}");
        }

        let good = PageUnread {
            tone: Some(Tone::Good),
        };
        let news = PageUnread { tone: None };
        let warn = PageUnread {
            tone: Some(Tone::Warn),
        };
        let bad = PageUnread {
            tone: Some(Tone::Bad),
        };
        assert_eq!(PageUnread::most_urgent([]), None);
        assert_eq!(PageUnread::most_urgent([good]), Some(good));
        assert_eq!(PageUnread::most_urgent([good, news]), Some(news));
        assert_eq!(PageUnread::most_urgent([good, news, warn]), Some(warn));
        assert_eq!(PageUnread::most_urgent([warn, bad, news, good]), Some(bad));

        let ext: ExtensionId = "own:ui-kit".parse().unwrap();
        let named: PageId = "alerts".parse().unwrap();
        let project = ProjectId::made_at(7);
        for key in [
            PageKey::Account {
                extension: ext,
                page: None,
            },
            PageKey::Account {
                extension: ext,
                page: Some(named),
            },
            PageKey::Project {
                project,
                extension: ext,
                page: None,
            },
            PageKey::Project {
                project,
                extension: ext,
                page: Some(named),
            },
        ] {
            let text = key.to_string();
            assert_eq!(text.parse::<PageKey>(), Ok(key), "{text}");
            let json = serde_json::to_string(&key).unwrap();
            assert_eq!(serde_json::from_str::<PageKey>(&json).unwrap(), key);
        }
        for bad in [
            "",
            "account:",
            "account:a/b/c",
            "project:only-one",
            "other:sentry",
        ] {
            assert!(bad.parse::<PageKey>().is_err(), "{bad}");
        }
    }

    #[test]
    fn destination_timing_and_updated_ms_validate_and_strip() {
        let traces: PageId = "traces".parse().unwrap();
        let dest = PageDestination {
            page: Some(traces),
            at: json!({"id": "abc"}),
        };
        let encoded = serde_json::to_value(&dest).unwrap();
        assert_eq!(encoded, json!({"page": "traces", "at": {"id": "abc"}}));
        assert_eq!(
            serde_json::from_value::<PageDestination>(json!({"at": 1})).unwrap(),
            PageDestination {
                page: None,
                at: json!(1)
            }
        );
        assert!(serde_json::from_value::<PageDestination>(json!({"page": ""})).is_err());

        let bad_row_open = View::rows(vec![Row {
            title: "Both".into(),
            open: Some(json!(1)),
            destination: Some(dest.clone()),
            ..Row::default()
        }]);
        assert!(bad_row_open.mistake().is_some());
        let bad_row_thread = View::rows(vec![Row {
            title: "Both".into(),
            thread: Some("t1".into()),
            destination: Some(dest.clone()),
            ..Row::default()
        }]);
        assert!(bad_row_thread.mistake().is_some());

        let mut view = View::Column {
            children: vec![
                View::rows(vec![Row {
                    title: "Trace".into(),
                    destination: Some(dest.clone()),
                    buttons: vec![
                        Button {
                            label: "Go".into(),
                            does: Does::Destination(dest.clone()),
                            primary: false,
                            danger: false,
                            quiet: false,
                            confirm: None,
                            ask: None,
                        },
                        Button::link("Docs", "https://acme.dev"),
                    ],
                    ..Row::default()
                }]),
                View::Buttons {
                    buttons: vec![
                        Button {
                            label: "All".into(),
                            does: Does::Destination(PageDestination {
                                page: None,
                                at: Value::Null,
                            }),
                            primary: true,
                            danger: false,
                            quiet: false,
                            confirm: None,
                            ask: None,
                        },
                        Button::link("More", "https://acme.dev/more"),
                    ],
                },
            ],
        };
        assert_eq!(view.mistake(), None);
        assert_eq!(view.destinations().len(), 3);
        let mut prompts_only = view.clone();
        prompts_only.strip_prompts();
        assert_eq!(prompts_only.destinations().len(), 3);
        view.strip_destinations();
        assert_eq!(view.destinations().len(), 0);

        let good_waterfall = View::Rows {
            rows: vec![
                Row {
                    title: "root".into(),
                    timing: Some(RowTiming {
                        start_ms: 0.0,
                        duration_ms: 120.5,
                    }),
                    ..Row::default()
                },
                Row {
                    title: "skewed".into(),
                    timing: Some(RowTiming {
                        start_ms: 90.0,
                        duration_ms: 50.0,
                    }),
                    ..Row::default()
                },
            ],
            find: None,
            total_ms: Some(120.5),
        };
        assert_eq!(good_waterfall.mistake(), None);

        for bad in [
            View::Rows {
                rows: vec![Row {
                    title: "no total".into(),
                    timing: Some(RowTiming {
                        start_ms: 0.0,
                        duration_ms: 10.0,
                    }),
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Rows {
                rows: vec![Row {
                    title: "zero total".into(),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(0.0),
            },
            View::Rows {
                rows: vec![Row {
                    title: "nan total".into(),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(f64::NAN),
            },
            View::Rows {
                rows: vec![Row {
                    title: "neg start".into(),
                    timing: Some(RowTiming {
                        start_ms: -1.0,
                        duration_ms: 5.0,
                    }),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(10.0),
            },
            View::Rows {
                rows: vec![Row {
                    title: "inf dur".into(),
                    timing: Some(RowTiming {
                        start_ms: 0.0,
                        duration_ms: f64::INFINITY,
                    }),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(10.0),
            },
        ] {
            assert!(bad.mistake().is_some(), "{bad:?}");
        }

        let around = Around {
            updated_ms: Some(1_700_000_000_000),
            ..Around::default()
        };
        assert_eq!(
            serde_json::from_value::<Around>(serde_json::to_value(&around).unwrap()).unwrap(),
            around
        );
        assert_eq!(serde_json::to_value(Around::default()).unwrap(), json!({}));
    }

    #[test]
    fn button_deserializes_future_unknown_action_payloads_safely() {
        let future = json!({
            "label": "Future",
            "future_action": {"nested": [1, 2, 3]},
            "primary": true
        });
        let button: Button = serde_json::from_value(future).unwrap();
        assert_eq!(button.label, "Future");
        assert!(button.primary);
        assert_eq!(button.does, Does::Unknown);

        let copy = json!({"label": "Copy", "copy": "https://mehusercontent.com/s/abc"});
        let copy_btn: Button = serde_json::from_value(copy).unwrap();
        assert_eq!(
            copy_btn.does,
            Does::Copy("https://mehusercontent.com/s/abc".to_owned())
        );
    }
}
