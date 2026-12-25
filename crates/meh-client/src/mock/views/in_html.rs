use meh_link::api::{
    Index,
    views::{InHtml, LookAtThread, Looked, PageFiles, PageOf, PageWithThreads},
};
use meh_proto::{
    extension::Sampled,
    id::{ProjectId, ThreadId},
    ui::{Around, View},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

const SET: &str = include_str!("../../../../meh-extensions/pages.json");
const API: u32 = 17;
pub(super) const GRAPH: &str = "graph";
const PROGRESS: &str = "own:progress";
const HOURS: &str = "hours";

#[derive(Deserialize)]
struct Kept {
    name: String,
    #[serde(flatten)]
    files: PageFiles,
    pages: Vec<Page>,
}

#[derive(Deserialize)]
struct Page {
    of: String,
    data: Value,
    threads: Option<Value>,
    details: Map<String, Value>,
}

static ALL: LazyLock<Vec<Kept>> =
    LazyLock::new(|| serde_json::from_str(SET).expect("the pretend pages"));

#[derive(Clone, Copy)]
pub enum On {
    Thread(ThreadId),
    Project(ProjectId),
    Account,
}

impl From<PageOf> for On {
    fn from(of: PageOf) -> Self {
        match of {
            PageOf::Project { project } => Self::Project(project),
            PageOf::Account => Self::Account,
        }
    }
}

impl From<PageWithThreads> for On {
    fn from(on: PageWithThreads) -> Self {
        match on {
            PageWithThreads::Thread { thread } => Self::Thread(thread),
            PageWithThreads::Project { project } => Self::Project(project),
        }
    }
}

impl On {
    fn threads(self, index: &Index) -> Vec<ThreadId> {
        let (own, project) = match self {
            Self::Thread(thread) => (
                Some(thread),
                index.threads.get(&thread).map(|its| its.project),
            ),
            Self::Project(project) => (None, Some(project)),
            Self::Account => (None, None),
        };
        let all = index.threads.iter();
        let those = all.filter(|(_, its)| Some(its.project) == project);
        let others = those.map(|(id, _)| *id).filter(|id| Some(*id) != own);
        own.into_iter().chain(others).collect()
    }
}

fn page(index: &Index, name: &str, on: On, now_ms: u64) -> Option<Sampled> {
    let name = name.trim_start_matches("own:");
    let Kept { files, pages, .. } = ALL.iter().find(|its| its.name == name)?;
    let of = match on {
        On::Thread(_) => "panel",
        On::Project(_) => "page",
        On::Account => "page of its account",
    };
    let Page {
        of,
        data,
        threads,
        details,
    } = pages.iter().find(|its| its.of == of)?;
    let items = threads.iter().flat_map(|its| its["items"].as_array());
    let pretend = items.flatten().filter_map(|its| its["thread"].as_str());
    let mut text = json!([data, threads, details]).to_string();
    for (pretend, thread) in pretend.zip(on.threads(index)) {
        text = text.replace(pretend, &thread.to_string());
    }
    let (data, threads, details) = serde_json::from_str(&text).ok()?;
    let its = Sampled {
        of: of.clone(),
        html: files.html.clone(),
        code: files.code.clone(),
        data,
        threads,
        details,
        taps: vec![],
    };
    Some(its.ends_at(now_ms))
}

pub fn look(
    index: &Index,
    (name, on): (&str, On),
    has: Option<&str>,
    now_ms: u64,
) -> Option<Looked> {
    let its = page(index, name, on, now_ms)?;
    let files = PageFiles {
        html: its.html,
        code: its.code,
    };
    let hash = files.hash(API);
    let page = InHtml {
        api: API,
        files: (has != Some(&hash)).then_some(files),
        hash,
        data: its.data,
        threads: its.threads,
    };
    let from = super::from(index, name);
    Some(Looked {
        page: Some(Box::new(page)),
        ..super::looked(View::Unknown, Around::default(), from)
    })
}

pub fn details(index: &Index, asked: &LookAtThread, now_ms: u64) -> Value {
    let its = page(index, &asked.extension, asked.on.into(), now_ms);
    let its = its.and_then(|mut its| its.details.remove(&asked.thread.to_string()));
    its.unwrap_or_else(|| json!({"thread": asked.thread, "plan": [], "parts": []}))
}

pub fn adds(index: &mut Index, now_ms: u64) {
    let progress = json!({"name": "progress", "extensions": {"tools.meh": {
        "api": API, "panel": {"name": "Progress", "icon": "list-checks"},
        "scopes": {"threads": true, "work": true, "say": true},
    }}});
    super::keeps(index, PROGRESS, &progress);
    let hours = json!({"name": HOURS, "extensions": {"tools.meh": {
        "api": API, "name": "Acme", "icon": "box",
        "page": {"name": "Busy hours", "icon": "calendar", "of": "account"},
    }}});
    super::keeps(index, HOURS, &hours);
    super::drawn::signs_in_to(index, HOURS, now_ms);
}
