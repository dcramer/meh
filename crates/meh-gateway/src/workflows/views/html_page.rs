use super::{
    context::{Given, Of, threads_of},
    render::versions,
    thread_activity::{ActivityHeads, ThreadNode, overview, revision, thread_details},
};
use crate::{
    Gateway, Result, View,
    components::threads::{self, load_trails, refresh_trails},
    shared::{access::Caller, account::refused},
};
use meh_extensions::Extension;
use meh_link::api::{
    Index,
    thread_activity::ThreadActivities,
    views::{HtmlPage, PageFiles, PageScope, ReadThreadDetails},
};
use meh_proto::{
    extension::{SINCE_HTML, scopes_in},
    id::ThreadId,
    ui::{Html, ThreadRef, View as Drawn},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

pub const UPDATE_REQUIRED: &str = "Update meh to see this.";
const ONLY_WHEN_INSTALLED: &str = "it gets what threads did once it's kept";

pub enum Viewer {
    Agent,
    App {
        page_hash: Option<String>,
        supports_prompt: bool,
        supports_destination: bool,
        supports_copy: bool,
    },
}

pub type Threads = Arc<[ThreadId]>;

pub struct LoadedFiles {
    pub api: u32,
    pub hash: String,
    pub files: PageFiles,
}

impl LoadedFiles {
    pub fn of(extension: &Extension) -> std::result::Result<Option<Self>, String> {
        let files = extension.page_files()?;
        let api = extension.is.api.min(SINCE_HTML);
        Ok(files.map(|files| Self {
            api,
            hash: files.hash(api),
            files,
        }))
    }
}

pub fn update_required() -> Drawn {
    Drawn::nothing(UPDATE_REQUIRED)
}

pub fn threads_revision(view: &View, threads: &Threads) -> u64 {
    let trails = &view.mine::<threads::State>().trails;
    revision(view.index(), |thread| trails.revision(thread), &**threads)
}

fn visible_threads(index: &Index, of: Of) -> BTreeSet<ThreadId> {
    let own = match of {
        Of::Thread(thread) => Some(thread),
        Of::Artifact(_) | Of::Project(_, _) | Of::Account(_) | Of::Settings => None,
    };
    let all = own.into_iter().chain(threads_of(index, of));
    all.filter(|thread| index.threads.contains_key(thread))
        .collect()
}

fn visible_nodes(view: &View, of: Of, requested: &[ThreadRef]) -> Vec<ThreadNode> {
    let visible = visible_threads(view.index(), of);
    let parse = |id: &str| id.parse::<ThreadId>().ok();
    let nodes = requested.iter().filter_map(|its| {
        let thread = parse(&its.thread).filter(|thread| visible.contains(thread))?;
        let parent = its.parent.as_deref().and_then(parse);
        Some(ThreadNode { thread, parent })
    });
    nodes.collect()
}

pub struct RenderedPage {
    pub page: HtmlPage,
    pub threads: Option<(Threads, u64)>,
}

pub async fn render(
    gateway: &Gateway,
    (given, of): (&Given, Of),
    (html, files): (Html, LoadedFiles),
    page_hash: Option<String>,
) -> Result<RenderedPage> {
    let LoadedFiles { api, hash, files } = files;
    let page = HtmlPage {
        api,
        files: (page_hash.as_ref() != Some(&hash)).then_some(files),
        hash,
        data: html.data,
        threads: None,
    };
    let Some(requested) = html.threads else {
        return Ok(RenderedPage {
            page,
            threads: None,
        });
    };
    if given.tried.is_some() {
        let threads = ThreadActivities {
            omitted: u32::try_from(requested.len()).unwrap_or(u32::MAX),
            ..ThreadActivities::default()
        };
        return Ok(RenderedPage {
            page: HtmlPage {
                threads: Some(json!(threads)),
                ..page
            },
            threads: None,
        });
    }
    let (heads, included, revision) = gateway.with(|core| {
        let view = core.view();
        let heads = ActivityHeads::of(view.index(), &visible_nodes(&view, of, &requested));
        let included: Threads = heads.threads().into();
        let revision = threads_revision(&view, &included);
        (heads, included, revision)
    });
    let trails = load_trails(gateway, &included).await?;
    refresh_trails(gateway, &trails, &included);
    let activities = meh_telemetry::blocking(move || json!(overview(heads, &trails))).await;
    let threads = activities.map_err(|error| refused(error.to_string()))?;
    Ok(RenderedPage {
        page: HtmlPage {
            threads: Some(threads),
            ..page
        },
        threads: Some((included, revision)),
    })
}

pub async fn read_thread_details(
    gateway: Gateway,
    caller: Caller,
    request: ReadThreadDetails,
) -> Result<Value> {
    let ReadThreadDetails {
        extension,
        page,
        thread,
        scope,
        from,
    } = request;
    let of = match scope {
        PageScope::Thread { thread } => Of::Thread(thread),
        PageScope::Project { project } => Of::Project(project, page),
    };
    let versions = versions(&gateway, &caller.clone().into(), &extension, of).await?;
    let given = versions.into_iter().find(|(its, _)| its.from == from);
    let (given, of) = given.ok_or_else(|| refused("that has changed. Review it and try again"))?;
    if given.tried.is_some() {
        return Err(refused(ONLY_WHEN_INSTALLED));
    }
    let listed = gateway.with(|core| {
        let view = core.view();
        let installed = view.index().state.extensions.get(&given.id);
        let scopes = installed.and_then(|its| scopes_in(&its.manifest).ok());
        if !scopes.as_ref().is_some_and(|scopes| scopes.html) {
            return Err(refused(
                "it didn't declare this capability in plugin.json: scopes.html",
            ));
        }
        if !scopes.is_some_and(|scopes| scopes.thread_activity) {
            return Err(refused(
                "it didn't declare this capability in plugin.json: scopes.thread_activity",
            ));
        }
        let is_visible = visible_threads(view.index(), of).contains(&thread);
        let listed = view.index().threads.get(&thread).filter(|_| is_visible);
        listed
            .cloned()
            .ok_or_else(|| refused("that thread isn't on this page"))
    })?;
    let trails = load_trails(&gateway, &[thread]).await?;
    refresh_trails(&gateway, &trails, &[thread]);
    let trail = trails.get(&thread).map(|trail| &**trail);
    Ok(json!(thread_details(&listed, thread, trail)))
}
