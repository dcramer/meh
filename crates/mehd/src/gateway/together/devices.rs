use crate::{
    gateway::{Core, Keep, Result, Step, View, While, components::skills, shared::devices},
    now_ms,
    update::trial::REACHES_WITHIN,
};
use meh_link::api::{AppInfo, News, WorkerInfo};
use meh_proto::id::DeviceId;
use std::time::Duration;

pub const COMES_BACK_WITHIN: Duration = REACHES_WITHIN.saturating_add(Duration::from_secs(60));

pub fn connected(view: &mut View, worker: DeviceId) {
    skills::connected(view, worker);
}

fn also_if_unsaved(core: &mut Core, news: News, save: impl FnOnce(&mut Step) -> Result<()>) {
    if let Err(error) = core.save(While::ItMoves, Keep::Soon, save) {
        meh_telemetry::report!(error, "couldn't save whether a device is there");
        core.view().show(news);
    }
}

fn worker_is(core: &mut Core, worker: DeviceId, info: WorkerInfo) {
    let news = News::Worker {
        worker,
        info: Box::new(info.clone()),
    };
    also_if_unsaved(core, news, |step| devices::worker_is(step, worker, info));
}

fn app_is(core: &mut Core, app: DeviceId, info: AppInfo) {
    let news = News::App {
        app,
        info: info.clone(),
    };
    also_if_unsaved(core, news, |step| devices::app_is(step, app, info));
}

pub fn left(core: &mut Core, worker: DeviceId) {
    let Some(info) = core.view().index().workers.get(&worker).cloned() else {
        return;
    };
    let info = WorkerInfo {
        online: false,
        gone_ms: Some(now_ms()),
        ..info
    };
    worker_is(core, worker, info);
}

pub fn give_up_on_restarts(core: &mut Core, now_ms: u64) {
    let longest = COMES_BACK_WITHIN.as_millis() as u64;
    let view = core.view();
    let restarting = view.index().workers.iter().filter(|(_, info)| {
        let gone = info
            .gone_ms
            .filter(|_| info.update.is_restarting && !info.online);
        gone.is_some_and(|gone| now_ms.saturating_sub(gone) > longest)
    });
    let stayed_away: Vec<_> = restarting.map(|(id, info)| (*id, info.clone())).collect();
    for (worker, mut info) in stayed_away {
        tracing::warn!(%worker, "a device didn't come back from its update");
        info.update.is_restarting = false;
        worker_is(core, worker, info);
        core.view().devices().have_changed();
    }
}

pub fn app_opened(core: &mut Core, app: DeviceId, release: String, system: String) {
    let mut view = core.view();
    view.devices().opens(app);
    view.work(|work| work.apps_are_open(true));
    let info = AppInfo {
        online: true,
        seen_ms: now_ms(),
        release,
        system,
    };
    app_is(core, app, info);
}

pub fn app_closed(core: &mut Core, app: DeviceId) {
    let mut view = core.view();
    if !view.devices().closes(app) {
        return;
    }
    let is_one_open = view.devices().has_an_app_open();
    view.work(|work| work.apps_are_open(is_one_open));
    let Some(info) = view.index().apps.get(&app).cloned() else {
        return;
    };
    let info = AppInfo {
        online: false,
        seen_ms: now_ms(),
        ..info
    };
    app_is(core, app, info);
}

pub fn github_changed(view: &mut View) {
    skills::github_changed(view);
}
