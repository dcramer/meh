use crate::{desk::Desk, words::say};
use meh_extensions::{Ask, Call, Extension, Thread, ThreadInList, ours};
use meh_link::api::{Threads, threads_below};
use meh_proto::{folder::Found, id::ThreadId, ui::View};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub async fn all(desk: &Desk, thread: ThreadId) -> Vec<Arc<Extension>> {
    let state = desk.state();
    let trying = desk
        .worker()
        .summary(thread)
        .ok()
        .and_then(|its| its.trying);
    let tried = match trying {
        Some(trying) => desk.package_in(thread, &trying.folder).await.ok(),
        None => None,
    };
    let reads = move || {
        let is_on = |id: &str| !state.extensions_off.contains(id);
        let ours = ours().iter().filter(|it| is_on(&it.id));
        let ours = ours.cloned();
        let kept = state.extensions.iter().filter(|(id, _)| is_on(id));
        let kept = kept
            .filter_map(|(id, kept)| Some(Arc::new(Extension::kept(id, &kept.package()?).ok()?)));
        let tried = tried.and_then(|package| Some(Arc::new(Extension::tried(&package).ok()?)));
        let mut all: Vec<_> = ours.chain(kept).collect();
        all.retain(|it| tried.as_ref().is_none_or(|tried| tried.id != it.id));
        all.extend(tried);
        all.retain(|it| it.is.panel.is_some());
        all
    };
    meh_telemetry::blocking(reads).await.unwrap_or_default()
}

pub async fn read(desk: &Desk, thread: ThreadId, it: &Extension) -> Result<String, String> {
    let project = desk.worker().project(thread).map_err(say)?;
    let threads = match it.is.scopes.threads {
        true => desk
            .project_threads(project)
            .await
            .map_err(say)?
            .those_known(),
        false => desk.threads_here(project).map_err(say)?,
    };
    let listed = threads.get(&thread).ok_or("this thread is gone")?;
    let known = Thread::known(thread, listed, &desk.state());
    let below = Arc::new(in_list(&threads, thread));
    let call = Call::Panel { at: Value::Null };
    let is_gone = &AtomicBool::new(false);
    let drawn = it.panel(&known, &call, |ask| {
        let below = below.clone();
        async move {
            match ask {
                Ask::Look(look) => {
                    let found = desk.look_in_folder(thread, look).await?.found;
                    is_gone.fetch_or(matches!(found, Found::Gone), Ordering::Relaxed);
                    found.answer()
                }
                Ask::List(_) => Ok(json!(below)),
                Ask::Account(_) | Ask::Say(_) => Err("a panel can't do that by itself".to_owned()),
            }
        }
    });
    let drawn = drawn.await;
    let view = match is_gone.load(Ordering::Relaxed) {
        true => View::no_folder(),
        false => drawn?.view,
    };
    Ok(view.in_words())
}

fn in_list(threads: &Threads, thread: ThreadId) -> Vec<ThreadInList> {
    let below = threads_below(threads, thread).into_iter();
    let known = below.filter_map(|id| Some(ThreadInList::known(id, threads.get(&id)?)));
    known.collect()
}
