use super::threads::{Unheard, hear, read};
use crate::{
    gateway::{
        Core, Gateway, Keep, Result, Step, While,
        components::notifications::{self, Due},
        shared::{access::Caller, api::Routes},
    },
    log_error,
};
use meh_link::api::notifications::{ClearNotifications, ReadNotifications};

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
    caller: Caller,
    asked: ReadNotifications,
) -> Result<()> {
    let unheard = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            read_these(step, &asked.ids)
        })
    })?;
    hear(&gateway, &caller, unheard).await;
    Ok(())
}

pub async fn clear_notifications(
    gateway: Gateway,
    caller: Caller,
    asked: ClearNotifications,
) -> Result<()> {
    let unheard = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let unheard = read_these(step, &asked.ids)?;
            notifications::clear(step)?;
            Ok(unheard)
        })
    })?;
    hear(&gateway, &caller, unheard).await;
    Ok(())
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
