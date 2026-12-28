use super::{
    given::{About, Given, Of},
    host::Clicks,
    looking::{Runs, in_turn_cancellable, turns},
};
use crate::{
    gateway::{
        Gateway, Keep, Result, View, While,
        base::work::{Did, Every, Job, Next},
        components::views::{self, PageIdentity},
        shared::error::Error,
    },
    now_ms,
};
use meh_extension_db::Cancellation;
use meh_link::api::work::{Key, Kind};
use meh_proto::{
    extension::{ExtensionId, PageId, PageOf, SINCE_PAGES, ours_in},
    ui::{PageGlance, PageKey},
};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::time::timeout;

pub const POLL_EVERY: Duration = Duration::from_secs(3 * 60);
const GLANCE_WITHIN: Duration = Duration::from_secs(10);
const JOB_LIMIT: Duration = Duration::from_secs(15);

enum GlanceOutcome {
    Absent {
        mark: String,
        installation: Option<String>,
        page: Option<PageId>,
    },
    Glanced(Option<PageGlance>),
    Stale,
    Cancelled,
}

struct ClearPendingOnDrop {
    gateway: Gateway,
    key: PageKey,
    open_gen: u64,
}

impl Drop for ClearPendingOnDrop {
    fn drop(&mut self) {
        self.gateway.with(|core| {
            views::clear_pending_open_refresh(&mut core.view(), self.key, self.open_gen);
        });
    }
}

fn of_key(key: PageKey) -> Of {
    match key {
        PageKey::Account { page, .. } => Of::Account(page),
        PageKey::Project { project, page, .. } => Of::Project(project, page),
    }
}

fn pollable_pages(view: &View) -> Vec<PageKey> {
    let state = &view.index().state;
    let projects: Vec<_> = state.real_projects().map(|(id, _)| *id).collect();
    let mut keys = Vec::new();
    for (id, kept) in &state.extensions {
        if !state.has_on(id) {
            continue;
        }
        let Ok(extension) = id.parse::<ExtensionId>() else {
            continue;
        };
        let Ok(ours) = ours_in(&kept.manifest) else {
            continue;
        };
        if ours.api < SINCE_PAGES {
            continue;
        }
        for (page_id, declared) in ours.all_pages() {
            if views::lacks_glance(view, &kept.mark, page_id) {
                continue;
            }
            match declared.of {
                PageOf::Account => {
                    if state.is_signed_in(extension) {
                        keys.push(PageKey::Account {
                            extension,
                            page: page_id,
                        });
                    }
                }
                PageOf::Project => {
                    for &project in &projects {
                        keys.push(PageKey::Project {
                            project,
                            extension,
                            page: page_id,
                        });
                    }
                }
            }
        }
    }
    keys
}

pub fn plan(view: &mut View) {
    views::prune_no_glance(view);
    views::sync_accounts(view);
    let absent_pages: Vec<(ExtensionId, Option<PageId>)> = {
        let state = &view.index().state;
        let mut absent = Vec::new();
        for (id, kept) in &state.extensions {
            let Ok(extension) = id.parse::<ExtensionId>() else {
                continue;
            };
            let Ok(ours) = ours_in(&kept.manifest) else {
                continue;
            };
            for (page_id, _) in ours.all_pages() {
                if views::lacks_glance(view, &kept.mark, page_id) {
                    absent.push((extension, page_id));
                }
            }
        }
        absent
    };
    for (extension, page_id) in absent_pages {
        views::clear_absent_glance(view, extension, page_id);
    }
    views::show_unread(view);
    let pages = pollable_pages(view);
    let mut wanted = BTreeSet::new();
    for page_key in pages {
        let key = Key::new(Kind::PageGlances, page_key.to_string());
        wanted.insert(key.clone());
        let job = Job {
            key,
            every: Every {
                open: Some(POLL_EVERY),
                closed: None,
            },
            last_ms: None,
            limit: JOB_LIMIT,
            is_shown: false,
        };
        view.work(|work| work.want(job, poll));
    }
    view.work(|work| work.keep_only(Kind::PageGlances, &wanted));
}

async fn run_glance(
    gateway: &Gateway,
    key: PageKey,
    expected_identity: Option<&PageIdentity>,
    require_open: bool,
) -> Result<GlanceOutcome> {
    let of = of_key(key);
    let ext_id = key.extension().as_str().to_owned();
    let (mut cancel_rx, started_identity, given, already_absent, is_open) =
        gateway.with(|core| {
            let view = core.view();
            let cancel_rx = views::subscribe_glances_cancel(&view);
            let is_open = view.devices().has_an_app_open();
            if require_open && !is_open {
                return Ok((cancel_rx, None, None, false, false));
            }
            let current_identity = views::page_identity(&view, key);
            let Some(current_identity) = current_identity else {
                return Ok((cancel_rx, None, None, false, is_open));
            };
            if let Some(expected) = expected_identity
                && expected != &current_identity
            {
                return Ok((cancel_rx, None, None, false, is_open));
            }
            if views::lacks_glance(&view, &current_identity.mark, key.page()) {
                return Ok((cancel_rx, Some(current_identity), None, true, is_open));
            }
            let given = Given::now(&view, &ext_id, of)?;
            Result::Ok((
                cancel_rx,
                Some(current_identity),
                Some(given),
                false,
                is_open,
            ))
        })?;
    if require_open && !is_open {
        return Ok(GlanceOutcome::Cancelled);
    }
    let Some(started_identity) = started_identity else {
        return Ok(GlanceOutcome::Stale);
    };
    if already_absent {
        return Ok(GlanceOutcome::Absent {
            mark: started_identity.mark,
            installation: started_identity.installation,
            page: key.page(),
        });
    }
    let Some(given) = given else {
        return Ok(GlanceOutcome::Stale);
    };
    let waiting = turns(gateway).for_a_look(&ext_id);
    let turn = if require_open {
        tokio::select! {
            turn = waiting => turn,
            _ = cancel_rx.changed() => return Ok(GlanceOutcome::Cancelled),
        }
    } else {
        waiting.await
    };
    let still_ready = gateway.with(|core| {
        let view = core.view();
        if require_open && !view.devices().has_an_app_open() {
            return Err(GlanceOutcome::Cancelled);
        }
        if !given.is_still(&view, of) {
            return Err(GlanceOutcome::Stale);
        }
        if let Some(expected) = expected_identity
            && views::page_identity(&view, key).as_ref() != Some(expected)
        {
            return Err(GlanceOutcome::Stale);
        }
        Ok(())
    });
    if let Err(early) = still_ready {
        return Ok(early);
    }
    let gw = gateway.clone();
    let given_check = given.clone();
    let page = key.page();
    let work = move |cancel: Arc<Cancellation>| async move {
        let runs = Runs::loads(gw, None, given, Clicks::None, cancel)?;
        let runs = match runs {
            Ok(runs) => runs,
            Err(why) => return Err(Error::Refused(why).into()),
        };
        let account = match &runs.given.about {
            About::Account(its) => Some(its),
            About::Project(_) | About::Thread(_) => None,
        };
        let has_glance = runs
            .it
            .has_page_glance_for(page, account)
            .map_err(Error::Refused)?;
        if !has_glance {
            return Ok(Err(runs.mark.clone()));
        }
        let ran = match timeout(GLANCE_WITHIN, runs.page_glance(of)).await {
            Ok(ran) => ran?,
            Err(_) => {
                return Err(Error::Refused("page.glance took too long".to_owned()).into());
            }
        };
        match ran.said {
            Ok(glance) => Ok(Ok(glance)),
            Err(why) => Err(Error::Refused(why).into()),
        }
    };
    let ran = if require_open {
        tokio::select! {
            ran = in_turn_cancellable(turn, work) => ran?,
            _ = cancel_rx.changed() => return Ok(GlanceOutcome::Cancelled),
        }
    } else {
        in_turn_cancellable(turn, work).await?
    };
    let glance = match ran {
        Err(mark) => {
            if mark != started_identity.mark {
                return Ok(GlanceOutcome::Stale);
            }
            let absent_outcome = gateway.with(|core| {
                let view = core.view();
                if require_open && !view.devices().has_an_app_open() {
                    return GlanceOutcome::Cancelled;
                }
                let is_current = view
                    .index()
                    .state
                    .extensions
                    .get(ext_id.as_str())
                    .is_some_and(|kept| {
                        kept.mark == mark && kept.installation == started_identity.installation
                    });
                if !is_current {
                    return GlanceOutcome::Stale;
                }
                GlanceOutcome::Absent {
                    mark,
                    installation: started_identity.installation,
                    page,
                }
            });
            return Ok(absent_outcome);
        }
        Ok(glance) => glance,
    };
    let is_still = gateway.with(|core| {
        let view = core.view();
        if require_open && !view.devices().has_an_app_open() {
            return false;
        }
        if !given_check.is_still(&view, of) {
            return false;
        }
        if let Some(expected) = expected_identity
            && views::page_identity(&view, key).as_ref() != Some(expected)
        {
            return false;
        }
        true
    });
    if !is_still {
        return Ok(GlanceOutcome::Stale);
    }
    Ok(GlanceOutcome::Glanced(glance))
}

pub async fn poll(gateway: Gateway, key_str: String) -> Did {
    let Ok(key) = key_str.parse::<PageKey>() else {
        return Ok(Next::Never);
    };
    let now = now_ms();
    let (is_open, started_gen, pending_open, retry_at) = gateway.with(|core| {
        let view = core.view();
        (
            view.devices().has_an_app_open(),
            views::page_generation(&view, key),
            views::has_pending_open_refresh(&view, key),
            views::backoff_until(&view, key, now),
        )
    });
    if !is_open {
        return Ok(Next::Usual);
    }
    if let Some(at) = retry_at {
        return Ok(Next::At(at));
    }
    if pending_open {
        return Ok(Next::Usual);
    }
    poll_with_generation(gateway, key, started_gen, true).await
}

async fn poll_with_generation(
    gateway: Gateway,
    key: PageKey,
    started_gen: u64,
    require_open: bool,
) -> Did {
    match run_glance(&gateway, key, None, require_open).await {
        Ok(GlanceOutcome::Absent {
            mark,
            installation,
            page,
        }) => {
            gateway.with(|core| {
                let mut view = core.view();
                if views::mark_absent_if_current(
                    &mut view,
                    key.extension(),
                    page,
                    &mark,
                    installation.as_deref(),
                ) {
                    plan(&mut view);
                }
            });
            Ok(Next::Usual)
        }
        Ok(GlanceOutcome::Glanced(glance)) => {
            gateway.with(|core| {
                views::record_glance(&mut core.view(), key, started_gen, glance, now_ms())
            });
            Ok(Next::Usual)
        }
        Ok(GlanceOutcome::Stale | GlanceOutcome::Cancelled) => Ok(Next::Usual),
        Err(error) => {
            gateway.with(|core| {
                views::record_glance_failure(&mut core.view(), key, started_gen, now_ms());
            });
            tracing::warn!(%key, "couldn't poll page.glance: {error}");
            Err(error.into())
        }
    }
}

#[cfg(test)]
pub async fn poll_now(gateway: Gateway, key_str: String) -> Did {
    let Ok(key) = key_str.parse::<PageKey>() else {
        return Ok(Next::Never);
    };
    let started_gen = gateway.with(|core| views::page_generation(&core.view(), key));
    poll_with_generation(gateway, key, started_gen, false).await
}

pub fn on_page_opened(gateway: &Gateway, key: PageKey, expected_identity: PageIdentity) {
    let now = now_ms();
    let stale_before_ms = now.saturating_sub(POLL_EVERY.as_millis() as u64);
    let planned = match gateway.with(|core| {
        let is_open = core.view().devices().has_an_app_open();
        let Some(plan) =
            views::plan_opened(&core.view(), key, &expected_identity, now, stale_before_ms)
        else {
            return Result::Ok(None);
        };
        if let Some(latest) = plan.latest_to_save {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                views::save_seen(step, key, latest)
            })?;
        }
        let will_refresh = plan.needs_refresh && is_open;
        let open_gen = views::finish_opened(
            &mut core.view(),
            key,
            now,
            plan.clear_boolean,
            will_refresh,
            plan.already_refreshing,
        );
        Result::Ok(will_refresh.then_some((open_gen, expected_identity)))
    }) {
        Ok(planned) => planned,
        Err(error) => {
            meh_telemetry::report!(error, "couldn't record opened page");
            return;
        }
    };
    let Some((open_gen, expected_identity)) = planned else {
        return;
    };
    let gateway = gateway.clone();
    let guard = ClearPendingOnDrop {
        gateway: gateway.clone(),
        key,
        open_gen,
    };
    tokio::spawn(async move {
        let _guard = guard;
        match run_glance(&gateway, key, Some(&expected_identity), true).await {
            Ok(GlanceOutcome::Absent {
                mark,
                installation,
                page,
            }) => {
                gateway.with(|core| {
                    let mut view = core.view();
                    if views::mark_absent_if_current(
                        &mut view,
                        key.extension(),
                        page,
                        &mark,
                        installation.as_deref(),
                    ) {
                        plan(&mut view);
                    }
                });
            }
            Ok(GlanceOutcome::Glanced(glance)) => {
                let saved = gateway.with(|core| {
                    let to_save = views::opened_latest_to_save(
                        &core.view(),
                        key,
                        open_gen,
                        &expected_identity,
                        glance.as_ref(),
                    );
                    if let Some(latest) = to_save {
                        core.save(While::ItsTheGateway, Keep::Soon, |step| {
                            views::save_seen(step, key, latest)
                        })?;
                    }
                    views::record_opened_glance(
                        &mut core.view(),
                        key,
                        open_gen,
                        &expected_identity,
                        glance,
                        now_ms(),
                    );
                    Result::Ok(())
                });
                if let Err(error) = saved {
                    meh_telemetry::report!(error, "couldn't save seen cursor after opening page");
                }
            }
            Ok(GlanceOutcome::Stale | GlanceOutcome::Cancelled) => {}
            Err(error) => {
                gateway.with(|core| {
                    views::record_glance_failure(&mut core.view(), key, open_gen, now_ms());
                });
                tracing::warn!(%key, "couldn't refresh page.glance after open: {error}");
            }
        }
    });
}
