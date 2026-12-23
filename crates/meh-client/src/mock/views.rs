use super::{ThreadLog, folder::see};
use crate::views::{CHANGE, FILE};
use meh_link::api::{
    Index, WorkerInfo,
    views::{Inside, LookAtPanel, Looked, Panels, Saw},
};
use meh_proto::{
    extension::{Kept, Package},
    folder::{Entry, File, Found, Look},
    ui::{Button, Glance, Icon, Row, Tab, View},
    words,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const THERE: [(&str, &str, &str, &str, &[&str]); 3] = [
    ("changes", "Changes", "diff", CHANGE, &[]),
    ("files", "Files", "folder", FILE, &[]),
    ("graph", "Graph", "network", "", &["graph"]),
];
const OPENS_ONE: &str = "Commit what's left, then open a pull request with meh's pr_open tool.";

#[derive(Deserialize)]
struct Changed {
    path: String,
    added: u32,
    removed: u32,
}

pub fn adds(index: &mut Index) {
    for (id, name, icon, opens, draws) in THERE {
        let opens = (!opens.is_empty()).then_some(opens);
        let manifest = json!({"name": id, "extensions": {"tools.meh": {
            "api": 11, "panel": {"name": name, "icon": icon, "opens": opens, "draws": draws},
        }}});
        let kept = Kept::without_files(&Package::new(manifest.to_string(), ""));
        index.state.extensions.insert(id.to_owned(), kept);
    }
    follows(index);
}

pub fn follows(index: &mut Index) {
    index.views = Some(index.state.views(&BTreeMap::new()));
}

fn found<T: DeserializeOwned>(log: &ThreadLog, look: &Look) -> Option<T> {
    match see(log, look).found {
        Found::Answer(answer) => serde_json::from_value(answer).ok(),
        _ => None,
    }
}

fn changes(log: &ThreadLog) -> Vec<Changed> {
    found(log, &Look::Changes).unwrap_or_default()
}

pub fn panels(index: &Index, log: &ThreadLog) -> Panels {
    let changes = changes(log);
    let count = changes.len() as u32;
    let sum = |of: fn(&Changed) -> u32| changes.iter().map(of).sum::<u32>();
    let glance = Glance {
        more: words::count(u64::from(count), "file"),
        counts: Some((sum(|its| its.added), sum(|its| its.removed))),
        ..Glance::default()
    };
    let there = index.views.iter().flatten();
    let there = there.filter(|its| its.inside == Inside::Thread);
    let tabs = there.map(|its| Tab {
        id: its.extension.clone(),
        name: its.name.clone(),
        icon: its.icon.clone(),
        badge: (count > 0 && its.opens == [CHANGE]).then_some(count),
        glance: (count > 0 && its.opens == [CHANGE]).then(|| glance.clone()),
        ..Tab::default()
    });
    Panels {
        tabs: tabs.collect(),
        ..Panels::default()
    }
}

pub fn look(index: &Index, log: &ThreadLog, asked: &LookAtPanel) -> Looked {
    let mut there = index.views.iter().flatten();
    let its = there.find(|its| its.extension == asked.panel && its.inside == Inside::Thread);
    let at = asked.at.clone().unwrap_or_default();
    let on = log.worker;
    let is_away = index.workers.get(&on).is_some_and(WorkerInfo::is_away);
    let (view, up) = match its {
        _ if is_away => (None, None),
        Some(its) if its.opens == [CHANGE] => (changed(log, &at), None),
        Some(_) => files(log, &at),
        None => (None, None),
    };
    let nothing = || {
        Saw::Failed(match is_away {
            true => format!("{} is offline", index.state.device_name(on)),
            false => "There's nothing here".to_owned(),
        })
    };
    Looked {
        is: view.map_or_else(nothing, |view| Saw::View(Box::new(view))),
        up,
        from: its.map(|its| its.from.clone()).unwrap_or_default(),
        as_of: String::new(),
    }
}

fn changed(log: &ThreadLog, at: &Value) -> Option<View> {
    if let Some(path) = at["change"].as_str() {
        let path = path.to_owned();
        let text = found(log, &Look::Diff { path: path.clone() })?;
        return Some(View::Diff { path, text });
    }
    let rows = changes(log).into_iter().map(|its| Row {
        open: Some(json!({"change": its.path})),
        title: its.path,
        mono: true,
        counts: Some((its.added, its.removed)),
        ..Row::default()
    });
    let rows: Vec<_> = rows.collect();
    let text = "Files the agent edits show up here.";
    if rows.is_empty() {
        return Some(View::nothing("No changes yet", text));
    }
    let rows = View::Rows { rows, find: None };
    let opens = Button::new("Open a pull request", json!({"does": "open"})).primary();
    let buttons = vec![opens];
    let children = match log.summary.pr {
        Some(_) => vec![rows],
        None => vec![View::Buttons { buttons }, rows],
    };
    Some(View::Column { children })
}

pub fn says(action: &Value) -> Option<&'static str> {
    (action["does"] == "open").then_some(OPENS_ONE)
}

fn files(log: &ThreadLog, at: &Value) -> (Option<View>, Option<Value>) {
    let path = at["file"].as_str().unwrap_or_default().to_owned();
    let above = path.rsplit_once('/').map_or("", |(above, _)| above);
    let up = Some(json!({"file": above}));
    let list = found::<Option<Vec<Entry>>>(log, &Look::List { path: path.clone() });
    let Some(entries) = list.flatten() else {
        let read = found(log, &Look::Read { path: path.clone() });
        let view = read.map(|file| match file {
            File::Text(text) => View::Code {
                path,
                text,
                line: at["line"].as_u64().map(|line| line as u32),
                saves: true,
            },
            File::TooBig(_) | File::NotText(_) => View::File { path },
        });
        return (view, up);
    };
    let rows = entries.into_iter().map(|Entry { name, folder }| {
        let its = match path.as_str() {
            "" => name.clone(),
            path => format!("{path}/{name}"),
        };
        Row {
            icon: Some(if folder { Icon::Folder } else { Icon::File }),
            title: name,
            mono: true,
            open: Some(json!({"file": its})),
            ..Row::default()
        }
    });
    let rows = rows.collect();
    (Some(View::Rows { rows, find: None }), up)
}
