use super::{ThreadLog, folder::see};
use meh_client::views::{CHANGE, FILE};
use meh_link::{
    api::{
        Index, WorkerInfo,
        views::{Inside, LookAtPanel, Looked, Panels, Saw},
    },
    shared::SignedIn,
};
use meh_proto::{
    event::FileChange,
    extension::{ExtensionId, InstalledExtension, Package},
    folder::{Entry, File, Found, Look},
    formatting,
    ui::{Around, Button, Does, Glance, Icon, Row, Search, Step, Tab, View},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod components;
pub mod html_page;
mod usage_page;

use html_page::PageLocation;

pub use components::{Page, adds as adds_every_part, pages};
pub use usage_page::{
    fails, fails_once, look as look_at_page, signs_in, signs_in_elsewhere, takes,
};

const THERE: [(&str, &str, &str, &str); 3] = [
    ("changes", "Changes", "diff", CHANGE),
    ("files", "Files", "folder", FILE),
    (SLOW, "Slow requests", "gauge", ""),
];
const OVER_TIME: &str = "sentry";
const SLOW: &str = "own:slow-requests";
pub(super) const SHARE: &str = "own:meh-public-artifacts";
const OPENS_ONE: &str = "Commit what's left, then open a pull request with meh's pr_open tool.";

pub fn adds(index: &mut Index) {
    for (id, name, icon, opens) in THERE {
        let opens = (!opens.is_empty()).then_some(opens);
        let scopes = match id {
            "changes" => json!({"changes": true, "say": true}),
            "files" => json!({"read": true, "changes": true}),
            _ => json!({}),
        };
        let manifest = json!({"name": id, "extensions": {"tools.meh": {
            "api": 11, "scopes": scopes, "panel": {"name": name, "icon": icon, "opens": opens},
        }}});
        keeps(index, id, &manifest);
    }
    let graph = json!({"name": "Graph", "icon": "network"});
    let graph = json!({"name": html_page::GRAPH, "extensions": {"tools.meh": {
        "api": 17, "scopes": {"html": true, "threads": true, "thread_activity": true},
        "panel": graph, "page": graph,
    }}});
    keeps(index, html_page::GRAPH, &graph);
    let sentry = json!({"name": OVER_TIME, "extensions": {"tools.meh": {
        "api": 14, "name": "Sentry", "icon": "sentry",
        "page": {"name": "Over time", "icon": "chart-line", "of": "account"},
    }}});
    keeps(index, OVER_TIME, &sentry);
    let share = json!({"name": "meh-public-artifacts", "extensions": {"tools.meh": {
        "api": 22, "name": "Public Artifacts", "icon": "globe", "scopes": {"artifacts": true},
        "hosts": ["mehusercontent.com"],
        "account": {
            "authorize": "https://id.meh.tools/authorize", "token": "https://id.meh.tools/token",
            "client": "meh", "resource": "https://mehusercontent.com",
            "hosts": {"mehusercontent.com": "Bearer"},
        },
        "artifact": {"name": "Share publicly", "icon": "globe"},
    }}});
    keeps(index, SHARE, &share);
    follows(index);
}

pub(super) fn shares() -> ExtensionId {
    SHARE.parse().expect("an extension's ID")
}

pub(super) fn signs_in_to_share(index: &mut Index) {
    index.state.accounts.insert(shares(), SignedIn::default());
}

pub(super) fn wants_a_sign_in_to_share(from: String) -> Looked {
    let quiet = |text: &str| View::Quiet {
        text: text.to_owned(),
    };
    let sign_in = Button {
        does: Does::SignIn(true),
        ..Button::new("Sign in with GitHub", Value::Null).primary()
    };
    let children = vec![
        quiet(
            "Anyone with the secret link on mehusercontent.com can view a static snapshot for 30 days.",
        ),
        quiet("Sign in to publish. Your links are kept under your GitHub account."),
        View::Buttons {
            buttons: vec![sign_in],
        },
    ];
    looked(View::Column { children }, Around::default(), from)
}

pub(super) fn keeps(index: &mut Index, id: &str, manifest: &Value) {
    let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
    index.state.extensions.insert(id.to_owned(), kept);
}

pub(super) fn from(index: &Index, id: &str) -> String {
    let mut there = index.views.iter().flatten();
    let its = there.find(|its| its.extension == id);
    its.map(|its| its.from.clone()).unwrap_or_default()
}

fn looked(view: View, around: Around, from: String) -> Looked {
    Looked {
        is: Saw::View(Box::new(view)),
        around,
        from,
        as_of: String::new(),
        page: None,
    }
}

pub fn follows(index: &mut Index) {
    index.panels_opened.get_or_insert_default();
    index.views = Some(index.state.views(&BTreeMap::new()));
}

fn found<T: DeserializeOwned>(log: &ThreadLog, look: &Look) -> Option<T> {
    match see(log, look).found {
        Found::Answer(answer) => serde_json::from_value(answer).ok(),
        _ => None,
    }
}

fn changes(log: &ThreadLog) -> Vec<FileChange> {
    found(log, &Look::Changes).unwrap_or_default()
}

pub fn panels(index: &Index, log: &ThreadLog) -> Panels {
    let changes = changes(log);
    let count = changes.len() as u32;
    let sum = |of: fn(&FileChange) -> u32| changes.iter().map(of).sum::<u32>();
    let glance = Glance {
        more: formatting::count(u64::from(count), "file"),
        counts: Some((sum(|its| its.added), sum(|its| its.removed))),
        ..Glance::default()
    };
    let there = index.views.iter().flatten();
    let is_shown = |id: &str| index.state.shows_panel_in(id, log.target);
    let there = there.filter(|its| its.inside == Inside::Thread && is_shown(&its.extension));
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

pub fn look(index: &Index, log: &ThreadLog, asked: &LookAtPanel, now_ms: u64) -> Looked {
    let mut there = index.views.iter().flatten();
    let its = there.find(|its| its.extension == asked.panel && its.inside == Inside::Thread);
    let at = asked.at.clone().unwrap_or_default();
    if let Some(its) = its.filter(|its| its.extension == components::EVERY_PART) {
        return components::look(&at, its.from.clone());
    }
    let on = log.worker;
    let html_page = its.and_then(|its| {
        let of = (its.extension.as_str(), PageLocation::Thread(asked.thread));
        html_page::look(index, of, asked.page_hash.as_deref(), now_ms)
    });
    let is_away = index.workers.get(&on).is_some_and(WorkerInfo::is_away);
    if let Some(looked) = html_page.filter(|_| !is_away) {
        return looked;
    }
    let (view, around) = match its {
        _ if is_away => (None, Around::default()),
        Some(its) if its.opens == [CHANGE] => (changed(log, &at), Around::default()),
        Some(its) if its.extension == SLOW => {
            (Some(usage_page::slow_requests(&at)), Around::default())
        }
        Some(_) => files(log, &meh_client::project_name(index, log.target), &at),
        None => (None, Around::default()),
    };
    let nothing = || {
        Saw::Failed(match is_away {
            true => format!("{} is offline", index.state.device_name(on)),
            false => "There's nothing here".to_owned(),
        })
    };
    Looked {
        is: view.map_or_else(nothing, |view| Saw::View(Box::new(view))),
        around,
        from: its.map(|its| its.from.clone()).unwrap_or_default(),
        as_of: String::new(),
        page: None,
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
    if rows.is_empty() {
        return Some(View::nothing("No changes yet"));
    }
    let rows = View::rows(rows);
    let opens = Button::new("Open a pull request", json!({"does": "open"})).primary();
    let buttons = vec![opens];
    let children = match log.summary.pr {
        Some(_) => vec![rows],
        None => vec![View::Buttons { buttons }, rows],
    };
    Some(View::Column { children })
}

pub fn says(action: &Value) -> Option<&'static str> {
    match action["does"].as_str()? {
        "open" => Some(OPENS_ONE),
        "measure" => Some("Measure this route again."),
        _ => None,
    }
}

fn above(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(above, _)| above)
}

fn at_of(path: &str) -> Value {
    match path {
        "" => Value::Null,
        path => json!({"file": path}),
    }
}

fn trail(project: &str, path: &str) -> Vec<Step> {
    let step = |label: &str, open: &str| Step {
        label: label.to_owned(),
        open: Some(at_of(open)),
    };
    let ends = path.match_indices('/').map(|(at, _)| at);
    let folders = ends.chain([path.len()]).map(|end| &path[..end]);
    let folders = folders.map(|its| step(its.rsplit('/').next().unwrap_or(its), its));
    std::iter::once(step(project, "")).chain(folders).collect()
}

fn row_of(path: &str, folder: bool, changes: &[FileChange]) -> Row {
    let its = changes.iter().find(|its| its.path == path);
    let counts = its.map(|its| (its.added, its.removed));
    let counts = counts.filter(|counts| *counts != (0, 0));
    let is_edited = match folder {
        true => changes.iter().any(|its| its.path.starts_with(path)),
        false => its.is_some() && counts.is_none(),
    };
    Row {
        icon: Some(if folder { Icon::Folder } else { Icon::File }),
        title: path.rsplit('/').next().unwrap_or(path).to_owned(),
        mono: true,
        detail: if is_edited { "edited" } else { "" }.to_owned(),
        counts,
        open: Some(json!({"file": path})),
        ..Row::default()
    }
}

fn files(log: &ThreadLog, project: &str, at: &Value) -> (Option<View>, Around) {
    let says = |name: &str| at[name].as_str().unwrap_or_default().to_owned();
    let (path, changes) = (says("file"), changes(log));
    let search = |typed: &str, open: &str| Search {
        label: "Find a file".to_owned(),
        typed: typed.to_owned(),
        open: Some(at_of(open)).filter(Value::is_object),
    };
    let typed = says("typed");
    if !typed.is_empty() {
        let words = typed.clone();
        let paths = found::<Vec<String>>(log, &Look::Search { words }).unwrap_or_default();
        let rows = paths.iter().map(|its| Row {
            detail: above(its).to_owned(),
            open: Some(json!({"file": its, "found": typed, "from": path})),
            ..row_of(its, false, &changes)
        });
        let rows: Vec<_> = rows.collect();
        let text = "Nothing matches.".to_owned();
        let view = match rows.is_empty() {
            true => View::Quiet { text },
            false => View::rows(rows),
        };
        let around = Around {
            search: Some(search(&typed, &path)),
            ..Around::default()
        };
        return (Some(view), around);
    }
    let list = found::<Option<Vec<Entry>>>(log, &Look::List { path: path.clone() }).flatten();
    let words = says("found");
    let (up, search) = match (words.is_empty(), &list) {
        (false, _) => {
            let search = search(&words, &says("from"));
            (search.at(&words), search)
        }
        (true, Some(_)) => (at_of(above(&path)), search("", &path)),
        (true, None) => (at_of(above(&path)), search("", above(&path))),
    };
    let is_inside = !path.is_empty() && !path.starts_with('/');
    let around = Around {
        up: is_inside.then_some(up).filter(Value::is_object),
        trail: match is_inside {
            true => trail(project, &path),
            false => vec![],
        },
        search: Some(search),
        ..Around::default()
    };
    let Some(entries) = list else {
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
        return (view, around);
    };
    let rows = entries.into_iter().map(|Entry { name, folder }| {
        let its = match path.as_str() {
            "" => name,
            path => format!("{path}/{name}"),
        };
        row_of(&its, folder, &changes)
    });
    (Some(View::rows(rows.collect())), around)
}
