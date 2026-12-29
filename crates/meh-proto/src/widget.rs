use crate::ui::{Button, Does, Row, Stat, Tone, View};
use serde::{Deserialize, Serialize};

pub const MAX_WIDGET_BYTES: usize = 32 * 1024;
pub const MAX_WIDGET_BLOCKS: usize = 24;
pub const MAX_WIDGET_STATS: usize = 6;
pub const MAX_WIDGET_FACTS: usize = 16;
pub const MAX_WIDGET_ROWS: usize = 40;
pub const MAX_WIDGET_TOTAL_ROWS: usize = 60;
pub const MAX_WIDGET_INDENT: u32 = 8;
pub const MAX_WIDGET_TITLE_CHARS: usize = 200;
pub const MAX_WIDGET_LABEL_CHARS: usize = 80;
pub const MAX_WIDGET_VALUE_CHARS: usize = 120;
pub const MAX_WIDGET_DETAIL_CHARS: usize = 240;
pub const MAX_WIDGET_TEXT_CHARS: usize = 4000;
pub const MAX_WIDGET_QUIET_CHARS: usize = 1000;
pub const MAX_WIDGET_FACT_VALUE_CHARS: usize = 500;
pub const MAX_WIDGET_BODY_CHARS: usize = 1000;
pub const MAX_WIDGET_URL_CHARS: usize = 2000;
const MAX_COLUMN_DEPTH: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Widget {
    #[serde(skip_serializing_if = "String::is_empty")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub link: Option<WidgetLink>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<WidgetBlock>,
}

pub mod by_seq {
    use super::Widget;
    use serde::{
        Deserializer, Serializer,
        de::{self, MapAccess, Visitor},
        ser::SerializeMap,
    };
    use std::{collections::BTreeMap, fmt};

    pub fn serialize<S>(widgets: &BTreeMap<u64, Widget>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(widgets.len()))?;
        for (seq, widget) in widgets {
            map.serialize_entry(&seq.to_string(), widget)?;
        }
        map.end()
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<BTreeMap<u64, Widget>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BySeq;

        impl<'de> Visitor<'de> for BySeq {
            type Value = BTreeMap<u64, Widget>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map from sequence numbers to widgets")
            }

            fn visit_map<M>(self, mut access: M) -> Result<Self::Value, M::Error>
            where
                M: MapAccess<'de>,
            {
                let mut out = BTreeMap::new();
                while let Some((key, value)) = access.next_entry::<String, Widget>()? {
                    let seq = key
                        .parse::<u64>()
                        .map_err(|_| de::Error::custom(format!("invalid widget seq: {key}")))?;
                    out.insert(seq, value);
                }
                Ok(out)
            }
        }

        deserializer.deserialize_map(BySeq)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WidgetLink {
    pub label: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WidgetTone {
    Good,
    Warn,
    Bad,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct WidgetStat {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub tone: Option<WidgetTone>,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct WidgetRow {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub tone: Option<WidgetTone>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub indent: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum WidgetBlock {
    Heading {
        text: String,
    },
    Text {
        text: String,
    },
    Quiet {
        text: String,
    },
    Stats {
        stats: Vec<WidgetStat>,
    },
    Facts {
        rows: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<Vec<String>>"))]
        code: Vec<String>,
    },
    Rows {
        rows: Vec<WidgetRow>,
    },
    #[serde(other)]
    Unknown,
}

impl WidgetTone {
    fn from_ui(tone: Tone) -> Result<Self, String> {
        match tone {
            Tone::Good => Ok(Self::Good),
            Tone::Warn => Ok(Self::Warn),
            Tone::Bad => Ok(Self::Bad),
            Tone::Unknown => Err("a widget tone can only be good, warn or bad".to_owned()),
        }
    }
}

fn check_required(text: &str, name: &str, max_chars: usize) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(format!("a widget's {name} can't be empty"));
    }
    if text.chars().count() > max_chars {
        return Err(format!(
            "a widget's {name} can have at most {max_chars} characters"
        ));
    }
    Ok(())
}

fn check_optional(text: &str, name: &str, max_chars: usize) -> Result<(), String> {
    if text.chars().count() > max_chars {
        return Err(format!(
            "a widget's {name} can have at most {max_chars} characters"
        ));
    }
    Ok(())
}

pub fn validate_widget_url(url: &str) -> Result<(), String> {
    if url.len() > MAX_WIDGET_URL_CHARS {
        return Err("a widget link is too long".to_owned());
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("a widget link has to start with https://".to_owned());
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("a widget link has to be a valid https:// address".to_owned());
    }
    Ok(())
}

impl Widget {
    pub fn from_view(view: View) -> Result<Self, String> {
        let mut flat = Vec::new();
        flatten(view, 0, &mut flat)?;
        let mut widget = Self::default();
        let mut total_rows = 0usize;
        for part in flat {
            match part {
                View::Heading { text } => {
                    check_required(&text, "heading", MAX_WIDGET_TITLE_CHARS)?;
                    if widget.title.is_empty() && widget.blocks.is_empty() {
                        widget.title = text;
                    } else {
                        widget.blocks.push(WidgetBlock::Heading { text });
                    }
                }
                View::Text { text } => {
                    check_required(&text, "text", MAX_WIDGET_TEXT_CHARS)?;
                    widget.blocks.push(WidgetBlock::Text { text });
                }
                View::Quiet { text } => {
                    check_required(&text, "quiet text", MAX_WIDGET_QUIET_CHARS)?;
                    widget.blocks.push(WidgetBlock::Quiet { text });
                }
                View::Stats { stats } => {
                    if stats.is_empty() || stats.len() > MAX_WIDGET_STATS {
                        return Err(format!(
                            "a widget's ui.stats needs 1 to {MAX_WIDGET_STATS} stats"
                        ));
                    }
                    let mut out = Vec::with_capacity(stats.len());
                    for Stat {
                        label,
                        value,
                        detail,
                        tone,
                    } in stats
                    {
                        check_required(&label, "stat label", MAX_WIDGET_LABEL_CHARS)?;
                        check_required(&value, "stat value", MAX_WIDGET_VALUE_CHARS)?;
                        check_optional(&detail, "stat detail", MAX_WIDGET_VALUE_CHARS)?;
                        let tone = tone.map(WidgetTone::from_ui).transpose()?;
                        out.push(WidgetStat {
                            label,
                            value,
                            detail,
                            tone,
                        });
                    }
                    widget.blocks.push(WidgetBlock::Stats { stats: out });
                }
                View::Facts { rows, code } => {
                    if rows.is_empty() || rows.len() > MAX_WIDGET_FACTS {
                        return Err(format!(
                            "a widget's ui.facts needs 1 to {MAX_WIDGET_FACTS} rows"
                        ));
                    }
                    if code.len() > MAX_WIDGET_FACTS {
                        return Err(format!(
                            "a widget's ui.facts can have at most {MAX_WIDGET_FACTS} code keys"
                        ));
                    }
                    for (label, value) in &rows {
                        check_required(label, "fact label", MAX_WIDGET_LABEL_CHARS)?;
                        check_optional(value, "fact value", MAX_WIDGET_FACT_VALUE_CHARS)?;
                    }
                    let mut clean_code = Vec::with_capacity(code.len());
                    for key in code {
                        check_required(&key, "fact code key", MAX_WIDGET_LABEL_CHARS)?;
                        if !clean_code.contains(&key) {
                            clean_code.push(key);
                        }
                    }
                    widget.blocks.push(WidgetBlock::Facts {
                        rows,
                        code: clean_code,
                    });
                }
                View::Rows {
                    rows,
                    find,
                    total_ms,
                } => {
                    if find.is_some() {
                        return Err("a widget's ui.rows can't have find".to_owned());
                    }
                    if total_ms.is_some() {
                        return Err("a widget's ui.rows can't have total_ms".to_owned());
                    }
                    if rows.is_empty() || rows.len() > MAX_WIDGET_ROWS {
                        return Err(format!(
                            "a widget's ui.rows needs 1 to {MAX_WIDGET_ROWS} rows"
                        ));
                    }
                    total_rows = total_rows.saturating_add(rows.len());
                    if total_rows > MAX_WIDGET_TOTAL_ROWS {
                        return Err(format!(
                            "a widget can have at most {MAX_WIDGET_TOTAL_ROWS} rows in total"
                        ));
                    }
                    let mut out = Vec::with_capacity(rows.len());
                    for Row {
                        icon,
                        tone,
                        title,
                        mono,
                        detail,
                        counts,
                        body,
                        indent,
                        open,
                        thread,
                        destination,
                        trend,
                        says,
                        timing,
                        buttons,
                    } in rows
                    {
                        if open.is_some()
                            || thread.is_some()
                            || destination.is_some()
                            || timing.is_some()
                            || buttons.len() > 1
                            || counts.is_some()
                            || !trend.is_empty()
                            || icon.is_some()
                        {
                            return Err(
                                "a widget row can only have title, tone, mono, detail, body, indent, says and at most one plain ui.link"
                                    .to_owned(),
                            );
                        }
                        let url = match buttons.into_iter().next() {
                            None => None,
                            Some(Button {
                                does: Does::Link(url),
                                primary: false,
                                confirm: None,
                                ask: None,
                                ..
                            }) => {
                                validate_widget_url(&url)?;
                                Some(url)
                            }
                            Some(_) => {
                                return Err(
                                    "a widget row can only have a plain ui.link, not actions or prompts"
                                        .to_owned(),
                                );
                            }
                        };
                        check_required(&title, "row title", MAX_WIDGET_DETAIL_CHARS)?;
                        check_optional(&detail, "row detail", MAX_WIDGET_DETAIL_CHARS)?;
                        if let Some(body) = &body {
                            check_optional(body, "row body", MAX_WIDGET_BODY_CHARS)?;
                        }
                        check_optional(&says, "row says", MAX_WIDGET_VALUE_CHARS)?;
                        if indent > MAX_WIDGET_INDENT {
                            return Err(format!(
                                "a widget row's indent can be at most {MAX_WIDGET_INDENT}"
                            ));
                        }
                        let tone = tone.map(WidgetTone::from_ui).transpose()?;
                        out.push(WidgetRow {
                            title,
                            tone,
                            mono,
                            detail,
                            body,
                            indent,
                            says,
                            url,
                        });
                    }
                    widget.blocks.push(WidgetBlock::Rows { rows: out });
                }
                View::Buttons { buttons } => {
                    if widget.link.is_some() || buttons.len() != 1 {
                        return Err("a widget can have at most one ui.link".to_owned());
                    }
                    let Button {
                        label,
                        does,
                        primary,
                        confirm,
                        ask,
                    } = buttons.into_iter().next().unwrap();
                    if primary || confirm.is_some() || ask.is_some() {
                        return Err("a widget can only have a plain ui.link".to_owned());
                    }
                    let Does::Link(url) = does else {
                        return Err(
                            "a widget can only have ui.link, not actions, prompts or destinations"
                                .to_owned(),
                        );
                    };
                    check_required(&label, "link label", MAX_WIDGET_LABEL_CHARS)?;
                    validate_widget_url(&url)?;
                    widget.link = Some(WidgetLink { label, url });
                }
                _ => {
                    return Err(
                        "a widget can only use ui.column, ui.heading, ui.text, ui.quiet, ui.stats, ui.facts, ui.rows and ui.link"
                            .to_owned(),
                    );
                }
            }
        }
        widget.validate()?;
        Ok(widget)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.title.is_empty() {
            check_required(&self.title, "title", MAX_WIDGET_TITLE_CHARS)?;
        }
        if let Some(link) = &self.link {
            check_required(&link.label, "link label", MAX_WIDGET_LABEL_CHARS)?;
            validate_widget_url(&link.url)?;
        }
        if self.blocks.is_empty() {
            return Err("a widget needs at least one block".to_owned());
        }
        if self.blocks.len() > MAX_WIDGET_BLOCKS {
            return Err(format!(
                "a widget can have at most {MAX_WIDGET_BLOCKS} blocks"
            ));
        }
        let mut total_rows = 0usize;
        for block in &self.blocks {
            match block {
                WidgetBlock::Heading { text } => {
                    check_required(text, "heading", MAX_WIDGET_TITLE_CHARS)?;
                }
                WidgetBlock::Text { text } => {
                    check_required(text, "text", MAX_WIDGET_TEXT_CHARS)?;
                }
                WidgetBlock::Quiet { text } => {
                    check_required(text, "quiet text", MAX_WIDGET_QUIET_CHARS)?;
                }
                WidgetBlock::Stats { stats } => {
                    if stats.is_empty() || stats.len() > MAX_WIDGET_STATS {
                        return Err(format!(
                            "a widget's stats needs 1 to {MAX_WIDGET_STATS} items"
                        ));
                    }
                    for stat in stats {
                        check_required(&stat.label, "stat label", MAX_WIDGET_LABEL_CHARS)?;
                        check_required(&stat.value, "stat value", MAX_WIDGET_VALUE_CHARS)?;
                        check_optional(&stat.detail, "stat detail", MAX_WIDGET_VALUE_CHARS)?;
                    }
                }
                WidgetBlock::Facts { rows, code } => {
                    if rows.is_empty() || rows.len() > MAX_WIDGET_FACTS {
                        return Err(format!(
                            "a widget's facts needs 1 to {MAX_WIDGET_FACTS} rows"
                        ));
                    }
                    if code.len() > MAX_WIDGET_FACTS {
                        return Err(format!(
                            "a widget's facts can have at most {MAX_WIDGET_FACTS} code keys"
                        ));
                    }
                    for (label, value) in rows {
                        check_required(label, "fact label", MAX_WIDGET_LABEL_CHARS)?;
                        check_optional(value, "fact value", MAX_WIDGET_FACT_VALUE_CHARS)?;
                    }
                    for key in code {
                        check_required(key, "fact code key", MAX_WIDGET_LABEL_CHARS)?;
                    }
                }
                WidgetBlock::Rows { rows } => {
                    if rows.is_empty() || rows.len() > MAX_WIDGET_ROWS {
                        return Err(format!("a widget's rows needs 1 to {MAX_WIDGET_ROWS} rows"));
                    }
                    total_rows = total_rows.saturating_add(rows.len());
                    if total_rows > MAX_WIDGET_TOTAL_ROWS {
                        return Err(format!(
                            "a widget can have at most {MAX_WIDGET_TOTAL_ROWS} rows in total"
                        ));
                    }
                    for row in rows {
                        check_required(&row.title, "row title", MAX_WIDGET_DETAIL_CHARS)?;
                        check_optional(&row.detail, "row detail", MAX_WIDGET_DETAIL_CHARS)?;
                        if let Some(body) = &row.body {
                            check_optional(body, "row body", MAX_WIDGET_BODY_CHARS)?;
                        }
                        check_optional(&row.says, "row says", MAX_WIDGET_VALUE_CHARS)?;
                        if row.indent > MAX_WIDGET_INDENT {
                            return Err(format!(
                                "a widget row's indent can be at most {MAX_WIDGET_INDENT}"
                            ));
                        }
                        if let Some(url) = &row.url {
                            validate_widget_url(url)?;
                        }
                    }
                }
                WidgetBlock::Unknown => {
                    return Err("a widget has an unknown block".to_owned());
                }
            }
        }
        let encoded = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        if encoded.len() > MAX_WIDGET_BYTES {
            return Err("a widget can be 32 KB at most".to_owned());
        }
        Ok(())
    }
}

fn flatten(view: View, depth: usize, out: &mut Vec<View>) -> Result<(), String> {
    if depth > MAX_COLUMN_DEPTH {
        return Err("a widget's ui.column is nested too deeply".to_owned());
    }
    match view {
        View::Column { children } => {
            for child in children {
                flatten(child, depth + 1, out)?;
            }
            Ok(())
        }
        other => {
            out.push(other);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Html, PageDestination, PromptTarget, RowTiming};
    use serde_json::json;

    #[test]
    fn lowers_passive_views_and_extracts_title_and_link() {
        let view = View::Column {
            children: vec![
                View::Heading {
                    text: "MEH-4812".to_owned(),
                },
                View::Stats {
                    stats: vec![Stat {
                        label: "Events".to_owned(),
                        value: "1.4k".to_owned(),
                        detail: String::new(),
                        tone: Some(Tone::Bad),
                    }],
                },
                View::Facts {
                    rows: vec![("Release".to_owned(), "0.4.2".to_owned())],
                    code: vec!["Release".to_owned()],
                },
                View::Rows {
                    rows: vec![Row {
                        title: "GET /v2/threads".to_owned(),
                        tone: Some(Tone::Warn),
                        mono: true,
                        detail: "http.server".to_owned(),
                        indent: 1,
                        says: "1.2 s".to_owned(),
                        buttons: vec![Button {
                            label: "Open".to_owned(),
                            does: Does::Link("https://sentry.io/issues/4812".to_owned()),
                            primary: false,
                            confirm: None,
                            ask: None,
                        }],
                        ..Row::default()
                    }],
                    find: None,
                    total_ms: None,
                },
                View::Quiet {
                    text: "Last seen 2m ago".to_owned(),
                },
                View::Buttons {
                    buttons: vec![Button {
                        label: "Open in Sentry".to_owned(),
                        does: Does::Link("https://sentry.io/issues/4812".to_owned()),
                        primary: false,
                        confirm: None,
                        ask: None,
                    }],
                },
            ],
        };
        let widget = Widget::from_view(view).unwrap();
        assert_eq!(widget.title, "MEH-4812");
        assert_eq!(
            widget.link,
            Some(WidgetLink {
                label: "Open in Sentry".to_owned(),
                url: "https://sentry.io/issues/4812".to_owned(),
            })
        );
        assert_eq!(widget.blocks.len(), 4);
        assert_eq!(
            widget.blocks[1],
            WidgetBlock::Facts {
                rows: vec![("Release".to_owned(), "0.4.2".to_owned())],
                code: vec!["Release".to_owned()],
            }
        );
        match &widget.blocks[2] {
            WidgetBlock::Rows { rows } => {
                assert_eq!(
                    rows[0].url.as_deref(),
                    Some("https://sentry.io/issues/4812")
                );
            }
            other => panic!("expected rows, got {other:?}"),
        }
        let roundtrip: Widget =
            serde_json::from_str(&serde_json::to_string(&widget).unwrap()).unwrap();
        assert_eq!(roundtrip, widget);
        let legacy: Widget = serde_json::from_value(json!({
            "title": "Old",
            "blocks": [
                {"block": "facts", "rows": [["Release", "0.4.0"]]},
                {"block": "rows", "rows": [{"title": "MEH-1"}]}
            ]
        }))
        .unwrap();
        assert!(legacy.validate().is_ok());
    }

    #[test]
    fn rejects_interactive_unsafe_and_oversized_views() {
        let disallowed = [
            View::File {
                path: "a.rs".to_owned(),
            },
            View::Code {
                path: "a.rs".to_owned(),
                text: "fn main() {}".to_owned(),
                line: None,
                saves: true,
            },
            View::Html(Box::new(Html {
                data: json!({}),
                threads: None,
                text: "hi".to_owned(),
            })),
            View::Markdown {
                text: "[x](file:///etc/passwd)".to_owned(),
            },
            View::Buttons {
                buttons: vec![Button {
                    label: "Run".to_owned(),
                    does: Does::Action(json!({"does": "go"})),
                    primary: false,
                    confirm: None,
                    ask: None,
                }],
            },
            View::Buttons {
                buttons: vec![Button {
                    label: "Ask".to_owned(),
                    does: Does::Prompt(PromptTarget {
                        text: "hi".to_owned(),
                        source: None,
                    }),
                    primary: false,
                    confirm: None,
                    ask: None,
                }],
            },
            View::Buttons {
                buttons: vec![Button {
                    label: "Bad link".to_owned(),
                    does: Does::Link("javascript:alert(1)".to_owned()),
                    primary: false,
                    confirm: None,
                    ask: None,
                }],
            },
            View::Buttons {
                buttons: vec![Button {
                    label: "Http link".to_owned(),
                    does: Does::Link("http://sentry.io/issues/1".to_owned()),
                    primary: false,
                    confirm: None,
                    ask: None,
                }],
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    open: Some(json!({"id": 1})),
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    thread: Some("t1".to_owned()),
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    ..Row::default()
                }],
                find: Some("Search".to_owned()),
                total_ms: None,
            },
            View::Buttons {
                buttons: vec![Button {
                    label: "Traces".to_owned(),
                    does: Does::Destination(PageDestination {
                        page: Some("traces".parse().unwrap()),
                        at: json!(null),
                    }),
                    primary: false,
                    confirm: None,
                    ask: None,
                }],
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    destination: Some(PageDestination {
                        page: None,
                        at: json!(null),
                    }),
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    timing: Some(RowTiming {
                        start_ms: 0.0,
                        duration_ms: 10.0,
                    }),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(100.0),
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    ..Row::default()
                }],
                find: None,
                total_ms: Some(100.0),
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    buttons: vec![Button {
                        label: "Run".to_owned(),
                        does: Does::Action(json!({"does": "go"})),
                        primary: false,
                        confirm: None,
                        ask: None,
                    }],
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Rows {
                rows: vec![Row {
                    title: "a".to_owned(),
                    buttons: vec![Button {
                        label: "Bad".to_owned(),
                        does: Does::Link("http://sentry.io/1".to_owned()),
                        primary: false,
                        confirm: None,
                        ask: None,
                    }],
                    ..Row::default()
                }],
                find: None,
                total_ms: None,
            },
            View::Heading {
                text: "Only a heading".to_owned(),
            },
        ];
        for view in disallowed {
            assert!(Widget::from_view(view.clone()).is_err(), "{view:?}");
        }
    }
}
