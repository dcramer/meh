use super::Part;
use crate::Drawn;
use meh_proto::ui::{
    Asks, Button, Does, View,
    select::{SelectAction, SelectControl},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAction {
    Open(String),
    Pick {
        label: String,
        choice: String,
    },
    Search(String),
    Click {
        label: String,
        #[serde(default)]
        typed: Option<String>,
    },
    Back,
}

fn back(part: Part, at: &Value, drawn: &Drawn) -> Option<Value> {
    let around = &drawn.around;
    let up = around.up.clone().unwrap_or_default();
    let is_there = match part {
        Part::Panel => {
            let search = around.search.as_ref();
            let is_found = search.is_some_and(|its| !its.typed.is_empty()) && around.up.is_none();
            !at.is_null() && around.trail.is_empty() && !is_found
        }
        Part::Page | Part::Settings | Part::Artifact => {
            let is_a_step = !at.is_null() && !drawn.view.is_chosen_on_top(at);
            is_a_step || !up.is_null()
        }
    };
    is_there.then_some(up)
}

pub fn format_drawn(part: Part, at: &Value, drawn: &Drawn) -> String {
    let back = back(part, at, drawn).map(|_| "[Back]".to_owned());
    let all = [
        back.unwrap_or_default(),
        drawn.around.to_plain_text(),
        drawn.view.to_plain_text(),
    ];
    let all: Vec<_> = all.into_iter().filter(|its| !its.is_empty()).collect();
    all.join("\n")
}

fn parts(view: &View) -> Vec<&View> {
    match view {
        View::Column { children } => children.iter().flat_map(parts).collect(),
        its => vec![its],
    }
}

fn the_one<T>(all: Vec<(&str, T)>, name: &str, what: &str, more: &str) -> Result<T, String> {
    let (named, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|(its, _)| *its == name);
    match named.len() {
        0 if others.is_empty() => Err(format!("there's no {what} here")),
        0 => {
            let others: Vec<_> = others.iter().map(|(name, _)| format!("{name:?}")).collect();
            let others = others.join(", ");
            Err(format!("there's no {what} called {name:?}, only {others}"))
        }
        1 => Ok(named.into_iter().next().expect("there's one").1),
        many => Err(format!("{many} {what}s are called {name:?}{more}")),
    }
}

impl UiAction {
    pub fn takes(&self, part: Part, at: &Value, drawn: &Drawn) -> Result<SelectAction, String> {
        let parts = parts(&drawn.view);
        match self {
            Self::Back => {
                let trail = drawn.around.trail.first();
                let up = back(part, at, drawn).ok_or_else(|| match trail {
                    Some(step) => format!("the way back here is its trail: open({:?})", step.label),
                    None => "there's no way back here".to_owned(),
                });
                up.map(|up| SelectAction::Opens(Some(up)))
            }
            Self::Open(title) => opens(drawn, &parts, title),
            Self::Pick { label, choice } => {
                let all = parts.iter().filter_map(|part| SelectControl::of(part));
                let all: Vec<_> = all.collect();
                let named = all.iter().map(|its| (&*its.label, its)).collect();
                let pick = the_one(named, label, "pick", "")?;
                let lines = pick.lines(pick.chosen.as_ref());
                let named = lines.iter().map(|its| (&*its.label, &its.then));
                the_one(named.collect(), choice, "choice", "").cloned()
            }
            Self::Search(words) => {
                let search = drawn.around.search.as_ref();
                let search =
                    search.ok_or("there's no ui.search here. What ui.rows finds is up to meh")?;
                Ok(SelectAction::Opens(Some(search.at(words))))
            }
            Self::Click { label, typed } => {
                let all = parts.iter().flat_map(|part| buttons(part));
                let named = all.map(|its| (&*its.label, its)).collect();
                let more = ": say which with row(title).click(label)";
                clicks(the_one(named, label, "button", more)?, typed.as_deref())
            }
        }
    }
}

fn opens(drawn: &Drawn, parts: &[&View], title: &str) -> Result<SelectAction, String> {
    let is_a_thread = || Err(format!("{title:?} is a thread, which opens in meh"));
    let mut all = vec![];
    for part in parts {
        match part {
            View::Rows { rows, .. } => {
                all.extend(rows.iter().map(|its| {
                    (
                        &*its.title,
                        (&its.open, its.thread.is_some(), its.destination.as_ref()),
                    )
                }));
            }
            View::Graph { boxes } => {
                all.extend(
                    boxes
                        .iter()
                        .map(|its| (&*its.title, (&its.open, its.thread.is_some(), None))),
                );
            }
            _ => {}
        }
    }
    if !all.iter().any(|(name, _)| *name == title) {
        all.extend(
            drawn
                .around
                .trail
                .iter()
                .map(|its| (&*its.label, (&its.open, false, None))),
        );
    }
    let is_named = |part: &&View| matches!(part, View::Rows { rows, .. } if rows.iter().any(|row| row.title == title));
    let more = match parts.iter().any(is_named) {
        false => ", so give each box a title of its own",
        true => ": say which with row(title, 0).open(title)",
    };
    match the_one(all, title, "row", more)? {
        (_, true, _) => is_a_thread(),
        (_, _, Some(dest)) => match dest.page {
            Some(page) => Err(format!("{title:?} opens page {page}")),
            None => Err(format!("{title:?} opens the primary page")),
        },
        (Some(open), _, _) => Ok(SelectAction::Opens(Some(open.clone()))),
        (None, _, _) => Err(format!("{title:?} opens nothing")),
    }
}

fn buttons(view: &View) -> Vec<&Button> {
    match view {
        View::Buttons { buttons } => buttons.iter().collect(),
        View::Rows { rows, .. } => rows.iter().flat_map(|row| &row.buttons).collect(),
        View::Nothing { button, .. } => button.iter().collect(),
        _ => vec![],
    }
}

fn clicks(button: &Button, typed: Option<&str>) -> Result<SelectAction, String> {
    let label = &button.label;
    let action = match &button.does {
        Does::Link(url) => return Err(format!("{label:?} is a link to {url}")),
        Does::Copy(text) => return Err(format!("{label:?} copies {text:?}")),
        Does::SignIn(_) => return Err(format!("{label:?} signs in")),
        Does::Unknown => return Err(format!("{label:?} does something unknown")),
        Does::Prompt(prompt) => {
            return match &prompt.source {
                Some(source) => Err(format!("{label:?} opens a prompt for {source}")),
                None => Err(format!("{label:?} opens a prompt")),
            };
        }
        Does::Destination(dest) => {
            return match dest.page {
                Some(page) => Err(format!("{label:?} opens page {page}")),
                None => Err(format!("{label:?} opens the primary page")),
            };
        }
        Does::Action(action) => action,
    };
    let Some(asks) = &button.ask else {
        return match typed {
            Some(_) => Err(format!("{label:?} doesn't ask for text")),
            None => Ok(SelectAction::Does(action.clone())),
        };
    };
    let text = Asks::takes(typed.unwrap_or(&asks.initial));
    let text = text.ok_or_else(|| {
        let most = Asks::LONGEST;
        format!(
            "{label:?} asks for {:?}: give 1 to {most} characters as typed",
            asks.label
        )
    })?;
    Ok(SelectAction::Does(Asks::says(action, text)))
}

pub fn format_rows(view: &View) -> Vec<String> {
    let parts = parts(view).into_iter();
    let rows = parts.filter_map(|part| match part {
        View::Rows { rows, total_ms, .. } => Some((rows, *total_ms)),
        _ => None,
    });
    let rows = rows.flat_map(|(rows, total_ms)| {
        rows.iter().map(move |row| View::Rows {
            rows: vec![row.clone()],
            find: None,
            total_ms,
        })
    });
    rows.map(|row| row.to_plain_text()).collect()
}

pub fn parse_drawn(data: &Value) -> Result<Drawn, String> {
    serde_json::from_value(data.clone()).map_err(|error| error.to_string())
}
