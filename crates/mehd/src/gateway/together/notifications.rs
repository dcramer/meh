use super::threads::{Unheard, hear, read};
use crate::{
    gateway::{
        Core, Gateway, Keep, Result, Step, While,
        components::{
            notifications::{self, Due},
            wanted_sign_ins,
        },
        shared::{access::Caller, api::Routes},
    },
    log_error,
};
use meh_link::api::{
    News,
    notifications::{ClearNotifications, ReadNotifications},
};

pub fn routes() -> Routes {
    Routes::default()
        .on(read_notifications)
        .on(clear_notifications)
}

fn read_these(step: &mut Step, ids: &[String]) -> Result<Vec<Unheard>> {
    let index = step.index();
    let upto = notifications::threads_of(step, ids).into_iter().map(|id| {
        let unread = index.threads.get(&id).and_then(|its| its.summary.unread);
        (id, unread.unwrap_or_default())
    });
    let upto: Vec<_> = upto.collect();
    read(step, &upto)
}

pub async fn read_notifications(
    gateway: Gateway,
    _: Caller,
    asked: ReadNotifications,
) -> Result<()> {
    gateway.with(|core| {
        let unheard = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            read_these(step, &asked.ids)
        })?;
        hear(&mut core.view(), unheard);
        Ok(())
    })
}

pub async fn clear_notifications(
    gateway: Gateway,
    _: Caller,
    asked: ClearNotifications,
) -> Result<()> {
    gateway.with(|core| {
        let unheard = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let unheard = read_these(step, &asked.ids)?;
            notifications::clear(step)?;
            Ok(unheard)
        })?;
        hear(&mut core.view(), unheard);
        Ok(())
    })
}

pub fn tick(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    if !view.is_the_gateway() {
        return;
    }
    notifications::show_what_came(&mut view, now_ms);
    if notifications::may_have_old(&mut view, now_ms) {
        let dropped = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            notifications::drop_old(step, now_ms)
        });
        log_error("couldn't clear old notifications", dropped);
    }
    ring(core, now_ms);
    ring_for_sign_ins(core, now_ms);
}

fn ring_for_sign_ins(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    wanted_sign_ins::follow(&mut view, now_ms);
    let app = notifications::who_rings(&mut view, now_ms);
    let alerts = app.map(|app| (app, wanted_sign_ins::to_ring(&view, now_ms)));
    let (app, alerts) = alerts.unzip();
    let alerts = alerts.unwrap_or_default();
    if alerts.is_empty() && !wanted_sign_ins::has_unsaved(&view) {
        return;
    }
    let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        wanted_sign_ins::keep(step, &alerts)
    });
    let is_new = wanted_sign_ins::starts_to_fail(&mut core.view(), saved.is_err());
    if let Err(error) = saved {
        if is_new {
            meh_telemetry::report!(error, "couldn't save which accounts need a sign-in");
        }
        return;
    }
    for (app, to) in app
        .into_iter()
        .flat_map(|app| alerts.iter().map(move |to| (app, *to)))
    {
        tracing::info!(%app, "told an app to ring for a sign-in");
        core.view().tell(app, News::SignInAlert { to });
    }
}

pub fn ring(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    if !view.is_the_gateway() {
        return;
    }
    let Due { settled, alerts } = notifications::due(&mut view, now_ms);
    if settled.is_empty() {
        return;
    }
    let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        notifications::settle(step, &settled)
    });
    let is_new = notifications::starts_to_fail(&mut core.view(), saved.is_err());
    if let Err(error) = saved {
        if is_new {
            meh_telemetry::report!(error, "couldn't save that a notification rang");
        }
        return;
    }
    for (app, alert) in alerts {
        tracing::info!(%app, "told an app to ring");
        core.view().tell(app, alert);
    }
}

#[cfg(test)]
mod tests;
