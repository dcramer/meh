use super::{
    given::{Given, Of, threads_of},
    looking::versions,
    worked::{Heads, Shows, details, overview, revision},
};
use crate::gateway::{
    Gateway, Result, View,
    components::threads::{self, asks_for_newer, trails_of},
    shared::{access::Caller, account::refused},
};
use meh_extensions::Extension;
use meh_link::api::{
    Index,
    views::{InHtml, LookAtThread, PageFiles, PageWithThreads},
    worked::Worked,
};
use meh_proto::{
    extension::scopes_in,
    id::ThreadId,
    ui::{Html, View as Drawn, WorkOf},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};

pub const FOR_A_NEWER_APP: &str = "Update meh to see this.";
const ONCE_ITS_KEPT: &str = "it gets what threads did once it's kept";

pub enum SeenBy {
    AnAgent,
    AnApp { has: Option<String> },
}

pub type Threads = Arc<[ThreadId]>;

pub struct Files {
    pub api: u32,
    pub hash: String,
    pub files: PageFiles,
}

impl Files {
    pub fn of(it: &Extension) -> std::result::Result<Option<Self>, String> {
        let files = it.page_files()?;
        Ok(files.map(|files| Self {
            api: it.is.api,
            hash: files.hash(it.is.api),
            files,
        }))
    }
}

pub fn for_an_older_app() -> Drawn {
    Drawn::nothing(FOR_A_NEWER_APP)
}

pub fn revision_of(view: &View, threads: &Threads) -> u64 {
    let trails = &view.mine::<threads::State>().trails;
    revision(view.index(), |thread| trails.newest(thread), &**threads)
}

fn may_be_shown(index: &Index, of: Of) -> BTreeSet<ThreadId> {
    let its_own = match of {
        Of::Thread(thread) => Some(thread),
        Of::Project(_) | Of::Account | Of::Settings => None,
    };
    let all = its_own.into_iter().chain(threads_of(index, of));
    all.filter(|thread| index.threads.contains_key(thread))
        .collect()
}

fn those_there(view: &View, of: Of, wanted: &[WorkOf]) -> Vec<Shows> {
    let allowed = may_be_shown(view.index(), of);
    let known = |id: &str| id.parse::<ThreadId>().ok();
    let all = wanted.iter().filter_map(|its| {
        let thread = known(&its.thread).filter(|thread| allowed.contains(thread))?;
        let below = its.below.as_deref().and_then(known);
        Some(Shows { thread, below })
    });
    all.collect()
}

pub struct Shown {
    pub page: InHtml,
    pub threads: Option<(Threads, u64)>,
}

pub async fn shows(
    gateway: &Gateway,
    (given, of): (&Given, Of),
    (its, its_files): (Html, Files),
    has: Option<String>,
) -> Result<Shown> {
    let Files { api, hash, files } = its_files;
    let page = InHtml {
        api,
        files: (has.as_ref() != Some(&hash)).then_some(files),
        hash,
        data: its.data,
        threads: None,
    };
    let Some(wanted) = its.threads else {
        return Ok(Shown {
            page,
            threads: None,
        });
    };
    if given.tried.is_some() {
        let threads = Worked {
            omitted: u32::try_from(wanted.len()).unwrap_or(u32::MAX),
            ..Worked::default()
        };
        return Ok(Shown {
            page: InHtml {
                threads: Some(json!(threads)),
                ..page
            },
            threads: None,
        });
    }
    let (heads, on_it, now) = gateway.with(|core| {
        let view = core.view();
        let heads = Heads::of(view.index(), &those_there(&view, of, &wanted));
        let on_it: Threads = heads.threads().into();
        let now = revision_of(&view, &on_it);
        (heads, on_it, now)
    });
    let trails = trails_of(gateway, &on_it).await?;
    asks_for_newer(gateway, &trails, &on_it);
    let made = meh_telemetry::blocking(move || json!(overview(heads, &trails))).await;
    let threads = made.map_err(|error| refused(error.to_string()))?;
    Ok(Shown {
        page: InHtml {
            threads: Some(threads),
            ..page
        },
        threads: Some((on_it, now)),
    })
}

pub async fn look_at_thread(
    gateway: Gateway,
    caller: Caller,
    asked: LookAtThread,
) -> Result<Value> {
    let LookAtThread {
        extension,
        thread,
        on,
        from,
    } = asked;
    let of = match on {
        PageWithThreads::Thread { thread } => Of::Thread(thread),
        PageWithThreads::Project { project } => Of::Project(project),
    };
    let versions = versions(&gateway, &caller, &extension, of).await?;
    let given = versions.into_iter().find(|(its, _)| its.from == from);
    let (given, of) = given.ok_or_else(|| refused("that changed meanwhile. Look again"))?;
    if given.tried.is_some() {
        return Err(refused(ONCE_ITS_KEPT));
    }
    let listed = gateway.with(|core| {
        let view = core.view();
        let kept = view.index().state.extensions.get(&given.id);
        let scopes = kept.and_then(|kept| scopes_in(&kept.manifest).ok());
        if !scopes.is_some_and(|scopes| scopes.work) {
            return Err(refused(
                "it didn't say in plugin.json that it does that: scopes.work",
            ));
        }
        let is_there = may_be_shown(view.index(), of).contains(&thread);
        let listed = view.index().threads.get(&thread).filter(|_| is_there);
        listed
            .cloned()
            .ok_or_else(|| refused("that thread isn't on this page"))
    })?;
    let trails = trails_of(&gateway, &[thread]).await?;
    asks_for_newer(&gateway, &trails, &[thread]);
    let trail = trails.get(&thread).map(|trail| &**trail);
    Ok(json!(details(&listed, thread, trail)))
}
