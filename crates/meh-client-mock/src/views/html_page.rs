use meh_link::api::{
    Index,
    views::{HtmlPage, Looked, PageFiles, PageOf, PageScope, ReadThreadDetails},
};
use meh_proto::{
    extension::SampledPage,
    id::{ProjectId, ThreadId},
    ui::{Around, View},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

const SAMPLES_JSON: &str = include_str!("../../../meh-extensions/pages.json");
const API: u32 = 17;
pub(super) const GRAPH: &str = "graph";
const PROGRESS: &str = "own:progress";
const HOURS: &str = "hours";
const CHECKS: &str = "own:checks";
const CHECKS_HTML: &str = include_str!("checks/view.html");
const CHECKS_CODE: &str = include_str!("checks/view.js");

#[derive(Deserialize)]
struct Sample {
    name: String,
    #[serde(flatten)]
    files: PageFiles,
    pages: Vec<SampleData>,
}

#[derive(Deserialize)]
struct SampleData {
    place: String,
    data: Value,
    threads: Option<Value>,
    details: Map<String, Value>,
}

static SAMPLES: LazyLock<Vec<Sample>> =
    LazyLock::new(|| serde_json::from_str(SAMPLES_JSON).expect("the sample pages"));

#[derive(Clone, Copy)]
pub enum PageLocation {
    Thread(ThreadId),
    Project(ProjectId),
    Account,
}

impl From<PageOf> for PageLocation {
    fn from(place: PageOf) -> Self {
        match place {
            PageOf::Project { project } => Self::Project(project),
            PageOf::Account => Self::Account,
        }
    }
}

impl From<PageScope> for PageLocation {
    fn from(location: PageScope) -> Self {
        match location {
            PageScope::Thread { thread } => Self::Thread(thread),
            PageScope::Project { project } => Self::Project(project),
        }
    }
}

impl PageLocation {
    fn thread_ids(self, index: &Index) -> Vec<ThreadId> {
        let (own, project) = match self {
            Self::Thread(thread) => (
                Some(thread),
                index
                    .threads
                    .get(&thread)
                    .and_then(|its| its.target.project()),
            ),
            Self::Project(project) => (None, Some(project)),
            Self::Account => (None, None),
        };
        let all = index.threads.iter();
        let those = all.filter(|(_, its)| project.is_some_and(|project| its.target.is_in(project)));
        let others = those.map(|(id, _)| *id).filter(|id| Some(*id) != own);
        own.into_iter().chain(others).collect()
    }
}

fn checks(index: &Index, location: PageLocation) -> SampledPage {
    let threads = location.thread_ids(index).into_iter().take(2);
    let items: Vec<Value> = threads.map(|id| json!({"thread": id})).collect();
    SampledPage {
        place: "panel".to_owned(),
        html: CHECKS_HTML.into(),
        code: CHECKS_CODE.into(),
        data: Value::Null,
        threads: Some(json!({"items": items, "omitted": 0})),
        details: Map::new(),
        clicks: vec![],
    }
}

fn page(index: &Index, name: &str, location: PageLocation, now_ms: u64) -> Option<SampledPage> {
    if name == CHECKS {
        return Some(checks(index, location));
    }
    let name = name.trim_start_matches("own:");
    let Sample { files, pages, .. } = SAMPLES.iter().find(|its| its.name == name)?;
    let place = match location {
        PageLocation::Thread(_) => "panel",
        PageLocation::Project(_) => "page",
        PageLocation::Account => "page of its account",
    };
    let SampleData {
        place,
        data,
        threads,
        details,
    } = pages.iter().find(|its| its.place == place)?;
    let items = threads.iter().flat_map(|its| its["items"].as_array());
    let samples = items.flatten().filter_map(|its| its["thread"].as_str());
    let mut text = json!([data, threads, details]).to_string();
    for (sample, thread) in samples.zip(location.thread_ids(index)) {
        text = text.replace(sample, &thread.to_string());
    }
    let (data, threads, details) = serde_json::from_str(&text).ok()?;
    let its = SampledPage {
        place: place.clone(),
        html: files.html.clone(),
        code: files.code.clone(),
        data,
        threads,
        details,
        clicks: vec![],
    };
    Some(its.ending_at(now_ms))
}

pub fn look(
    index: &Index,
    (name, location): (&str, PageLocation),
    page_hash: Option<&str>,
    now_ms: u64,
) -> Option<Looked> {
    let its = page(index, name, location, now_ms)?;
    let files = PageFiles {
        html: its.html,
        code: its.code,
    };
    let hash = files.hash(API);
    let page = HtmlPage {
        api: API,
        files: (page_hash != Some(&hash)).then_some(files),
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

pub fn details(index: &Index, asked: &ReadThreadDetails, now_ms: u64) -> Value {
    let its = page(index, &asked.extension, asked.scope.into(), now_ms);
    let its = its.and_then(|mut its| its.details.remove(&asked.thread.to_string()));
    its.unwrap_or_else(
        || json!({"thread": asked.thread, "plan": [], "groups": [], "omitted_groups": 0}),
    )
}

pub fn add_pages(index: &mut Index, now_ms: u64) {
    let progress = json!({"name": "progress", "extensions": {"tools.meh": {
        "api": API, "panel": {"name": "Progress", "icon": "list-checks"},
        "scopes": {"html": true, "threads": true, "thread_activity": true, "say": true},
    }}});
    super::keeps(index, PROGRESS, &progress);
    let checks = json!({"name": "checks", "extensions": {"tools.meh": {
        "api": API, "panel": {"name": "Checks", "icon": "list-checks"},
        "page": {"name": "Checks", "icon": "list-checks"},
        "scopes": {"html": true, "threads": true, "thread_activity": true, "say": true},
    }}});
    super::keeps(index, CHECKS, &checks);
    let hours = json!({"name": HOURS, "extensions": {"tools.meh": {
        "api": API, "name": "Acme", "icon": "box",
        "page": {"name": "Busy hours", "icon": "calendar", "of": "account"},
        "scopes": {"html": true},
    }}});
    super::keeps(index, HOURS, &hours);
    super::usage_page::signs_in_to(index, HOURS, now_ms);
}
