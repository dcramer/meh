use super::{credential_leases, sync};
use crate::{
    Components, Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{
        agents, connectors, exports, github,
        members::{self, pairing},
        notifications, programs, projects, skills, spaces, threads, updates, views,
    },
    log_error, now_ms,
    shared::{
        api::{Routes, Software},
        devices,
    },
};
use meh_daemon_common::update::rollback::REACHES_WITHIN;
use meh_link::{
    api::{
        AppInfo, News, WorkerInfo,
        background_jobs::JobKind,
        members::{FinishPairing, PairingFinished},
    },
    pairing::{DeviceKind, Introduction, PairError},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

pub const COMES_BACK_WITHIN: Duration = REACHES_WITHIN.saturating_add(Duration::from_secs(60));

pub fn routes() -> Routes {
    Routes::default().open(finish_pairing)
}

pub async fn finish_pairing(gateway: Gateway, asked: FinishPairing) -> Result<PairingFinished> {
    let &Introduction { id, kind, .. } = &asked.introduction;
    gateway.with(|core| {
        let tried = pairing::tried(&mut core.view(), &asked.pairing)?;
        let during = While::ItsTheGateway;
        let finished = core.save_by(Some(id), during, Keep::ForSure, |step| {
            let finished = pairing::finish(step, tried, asked)?;
            notifications::settle_on_device_paired(step, kind)?;
            Ok(finished)
        });
        if let Err(GatewayError::Pairing(PairError::Mismatch)) = &finished {
            members::handle_wrong_code(&mut core.view(), id);
        }
        finished
    })
}

pub fn connected(view: &mut View, worker: DeviceId) {
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        events: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
        webhooks: _,
    } = view.parts();
    agents::connected(view, worker);
    exports::there_is_more(view);
    skills::connected(view, worker);
    spaces::connected(view, worker);
    updates::connected(view, worker);
    programs::tell(view, worker);
    credential_leases::lend(view);
}

fn also_if_unsaved(core: &mut Core, news: Vec<News>, save: impl FnOnce(&mut Step) -> Result<()>) {
    if let Err(error) = core.save(While::ItMoves, Keep::Soon, save) {
        meh_telemetry::report!(error, "couldn't save whether a device is there");
        let mut view = core.view();
        view.show_all(news);
        sync::who_they_were(&mut view);
    }
}

fn worker_is(core: &mut Core, worker: DeviceId, info: WorkerInfo) {
    let threads = threads::when_device_is(core.view().index(), worker, &info);
    let mut news = vec![News::Worker {
        worker,
        info: Box::new(info.clone()),
    }];
    news.extend(threads.into_iter().map(|(thread, listed)| {
        let listed = Box::new(listed);
        News::Thread { thread, listed }
    }));
    also_if_unsaved(core, news, |step| {
        threads::device_is(step, worker, &info)?;
        devices::worker_is(step, worker, info)
    });
}

fn app_is(core: &mut Core, app: DeviceId, info: AppInfo) {
    let news = vec![News::App {
        app,
        info: info.clone(),
    }];
    also_if_unsaved(core, news, |step| devices::app_is(step, app, info));
}

pub fn disconnected(core: &mut Core, worker: DeviceId) {
    let info = core.view().index().workers.get(&worker).cloned();
    if let Some(info) = info {
        let info = WorkerInfo {
            online: false,
            gone_ms: Some(now_ms()),
            ..info
        };
        worker_is(core, worker, info);
    }
    let mut view = core.view();
    let Components {
        account: _,
        agents: _,
        automations: _,
        connectors: _,
        events: _,
        exports: _,
        extensions: _,
        github: _,
        artifacts: _,
        members: _,
        flags: _,
        notifications: _,
        programs: _,
        projects: _,
        sign_ins: _,
        skills: _,
        spaces: _,
        space_clients: _,
        streams: _,
        threads: _,
        updates: _,
        usage: _,
        todos: _,
        views: _,
        webhooks: _,
    } = view.parts();
    connectors::show_each(&mut view);
    skills::follow(&mut view);
    projects::follow_icons(&mut view);
    spaces::disconnected(&mut view, worker);
    threads::disconnected(&mut view, worker);
    updates::changed(&mut view);
}

pub fn tick(core: &mut Core, now_ms: u64) {
    give_up_on_restarts(core, now_ms);
    look_who_is_outdated(core, now_ms);
    core.view().show_whats_due(now_ms);
    members::expire_join_requests(&mut core.view(), now_ms);
}

fn give_up_on_restarts(core: &mut Core, now_ms: u64) {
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
        let mut view = core.view();
        view.devices_mut().have_changed();
        updates::changed(&mut view);
    }
}

fn look_who_is_outdated(core: &mut Core, now_ms: u64) {
    for (worker, is_outdated) in updates::who_is_outdated(&mut core.view(), now_ms) {
        let said = core.save(While::ItMoves, Keep::ForSure, |step| {
            updates::is_outdated(step, worker, is_outdated)
        });
        log_error("couldn't say that a device is outdated", said);
    }
}

pub fn app_opened(core: &mut Core, app: DeviceId, software: Software) -> bool {
    let Software {
        release,
        number,
        system,
    } = software;
    let mut view = core.view();
    let device = view.index().state.devices.get(&app);
    if device.is_none_or(|device| device.kind == DeviceKind::Computer) {
        return false;
    }
    view.devices_mut().opens(app);
    view.work(|work| work.apps_are_open(true));
    github::plan(&mut view);
    let info = AppInfo {
        online: true,
        seen_ms: now_ms(),
        release,
        number,
        system,
    };
    app_is(core, app, info);
    true
}

pub fn app_closed(core: &mut Core, app: DeviceId) {
    let mut view = core.view();
    if !view.devices_mut().closes(app) {
        return;
    }
    view.asks_no_more(app);
    let is_one_open = view.devices().has_an_app_open();
    view.work(|work| {
        work.apps_are_open(is_one_open);
        if !is_one_open {
            work.abort_kind(JobKind::PageGlances);
        }
    });
    if !is_one_open {
        views::cancel_page_glances(&mut view);
    }
    github::plan(&mut view);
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
