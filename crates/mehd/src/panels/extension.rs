use crate::{desk::Desk, words::say};
use meh_extensions::{Ask, Call, Extension, Thread, ThreadInList, ours, those_on};
use meh_link::api::threads_below;
use meh_proto::{folder::Found, id::ThreadId, ui::View};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::runtime::Handle;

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
        let load = |it: Result<Extension, String>| it.ok().map(Arc::new);
        let kept = state.extensions.iter();
        let kept = kept.filter_map(|(id, kept)| load(Extension::kept(id, &kept.package()?)));
        let all = ours().iter().cloned().chain(kept);
        let tried = tried.and_then(|package| load(Extension::tried(&package)));
        let mut all = those_on(all, &state.extensions_off, tried);
        all.retain(|it| it.has_tab());
        all
    };
    meh_telemetry::blocking(reads).await.unwrap_or_default()
}

pub async fn read(desk: &Desk, thread: ThreadId, it: &Arc<Extension>) -> Result<String, String> {
    if it.is_only_a_page() {
        return Ok("It's a page of the project. extension_try says what it draws".to_owned());
    }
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
    let below = ThreadInList::those(threads_below(&threads, thread), &threads);
    let (desk, it, here) = (desk.clone(), it.clone(), Handle::current());
    let draws = move || here.block_on(draw(&desk, &it, &known, below));
    let view = meh_telemetry::blocking(draws).await.map_err(say)??;
    Ok(view.in_words())
}

async fn draw(
    desk: &Desk,
    it: &Extension,
    known: &Thread,
    below: Vec<ThreadInList>,
) -> Result<View, String> {
    let (thread, below) = (known.id, &below);
    let call = Call::Panel { at: Value::Null };
    let is_gone = &AtomicBool::new(false);
    let drawn = it.panel(known, &call, |ask| async move {
        match ask {
            Ask::Look(look) => {
                let found = desk.look_in_folder(thread, look).await?.found;
                is_gone.fetch_or(matches!(found, Found::Gone), Ordering::Relaxed);
                found.answer()
            }
            Ask::List(_) => Ok(json!(below)),
            Ask::Account(_) | Ask::Say(_) => Err("a panel can't do that by itself".to_owned()),
        }
    });
    let drawn = drawn.await;
    match is_gone.load(Ordering::Relaxed) {
        true => Ok(View::no_folder()),
        false => Ok(drawn?.view),
    }
}
