use super::{context::now, render::is_mehs_own};
use crate::{
    Gateway, Result,
    base::subscriptions::ClientUpdate,
    components::{
        artifacts, threads,
        views::{self, RestsOn, Watch},
    },
    shared::{
        access::{Asker, Caller},
        account::refused,
        api::{comes_back, where_it_runs},
    },
};
use meh_link::{
    api::{
        News, gateway_rpc, thread_rpc,
        views::{GetPanels, LookAtPanel, WaitForViews, What},
    },
    rpc::read,
};
use meh_proto::{folder::Watched, id::ThreadId};
use std::{future::pending, sync::Arc, time::Duration};
use tokio::{
    select,
    sync::{
        broadcast::{Receiver, error::RecvError},
        watch,
    },
    task::JoinSet,
    time::{Instant, sleep, sleep_until},
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const WATCHED_WITHIN: Duration = Duration::from_secs(40);
const SETTLES_FOR: Duration = Duration::from_millis(250);
const WHILE_IT_WORKS: Duration = Duration::from_secs(2);
const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(2);

struct Waits {
    what: What,
    was: Option<Arc<RestsOn>>,
    files: Option<Arc<Watch>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    Same,
    WorkedOn,
    Different,
}

fn thread_of(what: &What) -> Option<ThreadId> {
    match what {
        What::Panel(LookAtPanel { thread, .. }) | What::Panels(GetPanels { thread, .. }) => {
            Some(*thread)
        }
        What::Page(_) | What::Artifact(_) | What::ArtifactGlances(_) => None,
    }
}

impl Waits {
    fn is(&self, gateway: &Gateway, asker: &Asker) -> Is {
        let Some(was) = &self.was else {
            return Is::Different;
        };
        if was.until.is_some_and(|until| until <= Instant::now()) {
            return Is::Different;
        }
        if self.files.as_ref().is_some_and(|files| files.has_changed()) {
            return Is::Different;
        }
        match gateway.with(|core| now(&core.view(), asker, &self.what, was)) {
            Ok(now) if now.given != was.now.given => Is::Different,
            Ok(now) if now.seq != was.now.seq => Is::WorkedOn,
            Ok(_) => Is::Same,
            Err(_) => Is::Different,
        }
    }
}

async fn watches(gateway: Gateway, thread: ThreadId, watched: Vec<Watched>) {
    loop {
        let device = gateway.with(|core| where_it_runs(&core.view(), thread));
        let Ok(device) = device else { return };
        comes_back(&gateway, WATCHED_WITHIN, |view| !view.is_linked(device)).await;
        let watched = watched.clone();
        let what = gateway_rpc::Thread::new(thread, thread_rpc::WatchFolder { watched }).into();
        let told = gateway.ask_device(None, device, None, what, WATCHED_WITHIN);
        let told = told.await.map(read::<thread_rpc::WatchFolder>);
        match told {
            Ok(Ok(true)) => return,
            Ok(Ok(false)) => {}
            Err(error) if super::host::is_lost(&error) => sleep(TRIES_AGAIN_AFTER).await,
            Ok(Err(_)) | Err(_) => return sleep(TRIES_AGAIN_AFTER).await,
        }
    }
}

fn watches_its_files(gateway: &Gateway, what: &What, was: &RestsOn) -> Option<Arc<Watch>> {
    let thread = thread_of(what).filter(|_| !was.watched.is_empty())?;
    Some(gateway.with(|core| {
        let mut view = core.view();
        views::watch(&mut view, thread, &was.watched, || {
            watches(gateway.clone(), thread, was.watched.clone())
        })
    }))
}

async fn hears(news: &mut Receiver<ClientUpdate>) {
    loop {
        match news.recv().await {
            Ok((_, News::Load { .. })) => {}
            Err(RecvError::Closed) => pending().await,
            Ok(_) | Err(RecvError::Lagged(_)) => break,
        }
    }
    sleep(SETTLES_FOR).await;
    *news = news.resubscribe();
}

async fn trail_changed(trails: &mut watch::Receiver<()>, has_pages: bool) {
    if !has_pages || trails.changed().await.is_err() {
        pending::<()>().await;
    }
}

async fn artifact_notes_changed(notes: &mut watch::Receiver<u64>, has_artifacts: bool) {
    if !has_artifacts || notes.changed().await.is_err() {
        pending::<()>().await;
    }
}

async fn one_ends(all: &[Waits]) {
    let mut ends = JoinSet::new();
    for files in all.iter().filter_map(|its| its.files.clone()) {
        ends.spawn(async move { files.ends().await });
    }
    if ends.join_next().await.is_none() {
        pending::<()>().await;
    }
}

pub async fn wait_for_views(
    gateway: Gateway,
    caller: Caller,
    asked: WaitForViews,
) -> Result<Vec<usize>> {
    let asker = Asker::from(caller);
    if asked.views.len() > WaitForViews::MOST_AT_ONCE {
        return Err(refused("that's more than one screen shows"));
    }
    for on_screen in &asked.views {
        if let What::Panel(its) = &on_screen.what {
            is_mehs_own(&gateway, &asker, &its.panel)?;
        }
    }
    let start = Instant::now();
    let mut news = gateway.with(|core| core.view().hear());
    let mut trails = gateway.with(|core| core.view().mine::<threads::State>().trails.subscribe());
    let mut artifact_notes =
        gateway.with(|core| core.view().mine::<artifacts::State>().subscribe_notes());
    let has_artifacts = asked
        .views
        .iter()
        .any(|v| matches!(v.what, What::Artifact(_) | What::ArtifactGlances(_)));
    let all = asked.views.into_iter().map(|on_screen| {
        let was = gateway.with(|core| views::rests_on(&core.view(), &on_screen.as_of));
        let files = was
            .as_ref()
            .and_then(|was| watches_its_files(&gateway, &on_screen.what, was));
        Waits {
            what: on_screen.what,
            was,
            files,
        }
    });
    let all: Vec<_> = all.collect();
    let pages = all
        .iter()
        .filter_map(|its| its.was.as_ref()?.threads.clone());
    let threads: Vec<_> = pages.flat_map(|threads| threads.to_vec()).collect();
    let has_pages = !threads.is_empty();
    let _open = threads::OpenPage::new(&gateway, threads);
    loop {
        let is_over = start.elapsed() >= ANSWERS_WITHIN;
        let has_worked = start.elapsed() >= WHILE_IT_WORKS;
        let how: Vec<_> = all.iter().map(|its| its.is(&gateway, &asker)).collect();
        let is_told = |is: &Is| match is {
            Is::Same => false,
            Is::WorkedOn => has_worked,
            Is::Different => true,
        };
        let different = how.iter().enumerate().filter(|(_, is)| is_told(is));
        let different: Vec<_> = different.map(|(at, _)| at).collect();
        if is_over || !different.is_empty() {
            return Ok(different);
        }
        let next = match how.contains(&Is::WorkedOn) {
            true => WHILE_IT_WORKS,
            false => ANSWERS_WITHIN,
        };
        let untils = all.iter().filter_map(|its| its.was.as_ref()?.until);
        let next = untils.fold(start + next, Instant::min);
        select! {
            () = sleep_until(next) => {}
            () = hears(&mut news) => {}
            () = one_ends(&all) => {}
            () = trail_changed(&mut trails, has_pages) => {}
            () = artifact_notes_changed(&mut artifact_notes, has_artifacts) => {}
        }
    }
}
