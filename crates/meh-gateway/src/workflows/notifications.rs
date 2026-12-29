use super::threads::{Unheard, hear, read};
use crate::{
    Core, Gateway, Keep, Result, Step, View, While,
    components::{
        members,
        notifications::{self, AlertKind, DueAlerts},
        todos, updates,
    },
    shared::{access::Caller, api::Routes, flags, legacy_chats},
};
use meh_link::api::{
    News,
    flags::FlagEntry,
    notifications::{ClearNotifications, ListNotifications, NotificationPage, ReadNotifications},
    todos::What,
    worker_rpc,
};
use meh_proto::id::{DeviceId, ThreadId};

pub fn routes() -> Routes {
    Routes::default()
        .on(list_notifications)
        .on(read_notifications)
        .on(clear_notifications)
}

pub async fn list_notifications(
    gateway: Gateway,
    caller: Caller,
    asked: ListNotifications,
) -> Result<NotificationPage> {
    gateway.with(|core| {
        let view = core.view();
        let mut page = notifications::list(&view, &asked)?;
        let not_listed = &mut page.not_on_the_list;
        not_listed.retain(|_, its| its.target.is_shown_if(asked.knows_spaces));
        legacy_chats::reply_as_known(asked.knows_chats, not_listed);
        match view.beyond_doubt(caller.device()) {
            Ok(()) if asked.flags => page.copied_keys = members::copied_keys(&view),
            Ok(()) => {}
            Err(_) => {
                let flags = page.flags.into_iter().map(FlagEntry::without_evidence);
                page.flags = flags.collect();
            }
        }
        Ok(page)
    })
}

type Read = (Vec<Unheard>, Vec<ThreadId>);

fn read_these(step: &mut Step, ids: &[String]) -> Result<Read> {
    let index = step.index();
    let threads = notifications::threads_of(step, ids);
    let upto = threads.iter().map(|id| {
        let unread = index.threads.get(id).and_then(|its| its.summary.unread);
        (*id, unread.unwrap_or_default())
    });
    let upto: Vec<_> = upto.collect();
    Ok((read(step, &upto)?, threads))
}

fn follow_the_read(core: &mut Core, (unheard, threads): Read) {
    let mut view = core.view();
    hear(&mut view, unheard);
    for thread in threads {
        notifications::enqueue_push_clear(&mut view, thread);
    }
}

pub async fn read_notifications(
    gateway: Gateway,
    caller: Caller,
    asked: ReadNotifications,
) -> Result<()> {
    gateway.with(|core| {
        let read = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            if step.beyond_doubt(&caller).is_ok() {
                notifications::read_flags(step, &asked.ids, asked.upto_ms)?;
            }
            read_these(step, &asked.ids)
        })?;
        follow_the_read(core, read);
        Ok(())
    })
}

pub async fn clear_notifications(
    gateway: Gateway,
    _: Caller,
    asked: ClearNotifications,
) -> Result<()> {
    gateway.with(|core| {
        let read = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let read = read_these(step, &asked.ids)?;
            notifications::clear(step)?;
            Ok(read)
        })?;
        follow_the_read(core, read);
        Ok(())
    })
}

pub fn tick(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    if !view.is_the_gateway() {
        return;
    }
    notifications::show_what_came(&mut view, now_ms);
    log_what_happened(core);
    dispatch_due_alerts(core, now_ms);
    send_todo_alerts(core, now_ms);
    send_join_request_alerts(core, now_ms);
}

pub fn found_on(core: &mut Core, device: DeviceId, its: worker_rpc::Mismatches) -> Result<u64> {
    let through = its.found.iter().map(|its| its.number).max();
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        notifications::found_on(step, device, its.found)
    })?;
    Ok(through.unwrap_or_default())
}

fn log_what_happened(core: &mut Core) {
    let view = core.view();
    let finished = updates::finished(&view);
    let are_waiting = flags::are_waiting(&view);
    if finished.is_empty() && !are_waiting {
        return;
    }
    let keep = match are_waiting {
        true => Keep::ForSure,
        false => Keep::Soon,
    };
    let saved = core.save(While::ItsTheGateway, keep, |step| {
        let raised = flags::take(step)?;
        let own = step.own();
        notifications::has_flags(step, own, raised)?;
        match finished.is_empty() {
            true => Ok(()),
            false => notifications::have_updated(step, &finished),
        }
    });
    let is_new = updates::starts_to_fail(&mut core.view(), saved.is_err());
    match saved {
        Ok(()) => updates::were_logged(&mut core.view()),
        Err(error) if is_new => {
            meh_telemetry::report!(error, "couldn't save what was updated or found");
        }
        Err(_) => {}
    }
}

fn send_join_request_alerts(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    for device in members::unnotified_join_requests(&view) {
        let about = AlertKind::AboutDevice(device);
        if let Some(app) = notifications::pick_alert_target(&view, now_ms, about) {
            members::mark_join_request_notified(&mut view, device);
            tracing::info!(%app, "told an app to ring for a device at the door");
            view.tell(app, News::DoorAlert { device });
        }
    }
}

fn alert_about(view: &View, now_ms: u64, what: What) -> Option<(DeviceId, News)> {
    let (kind, news) = match what {
        What::SignIn(to) => (AlertKind::ToSignIn, News::SignInAlert { to }),
        What::Device { device, about } => {
            let news = News::DeviceAlert { device, about };
            (AlertKind::AboutDevice(device), news)
        }
        _ => return None,
    };
    Some((notifications::pick_alert_target(view, now_ms, kind)?, news))
}

fn send_todo_alerts(core: &mut Core, now_ms: u64) {
    let mut view = core.view();
    todos::follow(&mut view, now_ms);
    let due = todos::to_ring(&view, now_ms).into_iter();
    let due = due.filter_map(|what| Some((what, alert_about(&view, now_ms, what)?)));
    let (alerted_todos, alerts): (Vec<_>, Vec<_>) = due.unzip();
    if alerted_todos.is_empty() && !todos::has_unsaved(&view) {
        return;
    }
    let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        todos::keep(step, &alerted_todos)
    });
    let is_new = todos::starts_to_fail(&mut core.view(), saved.is_err());
    if let Err(error) = saved {
        if is_new {
            meh_telemetry::report!(error, "couldn't save what needs you");
        }
        return;
    }
    for (app, alert) in alerts {
        let mut view = core.view();
        if view.devices().is_open_app(app) {
            tracing::info!(%app, "told an app to ring for what needs you");
            view.tell(app, alert);
        } else {
            notifications::enqueue_push(&mut view, app, &alert);
        }
    }
}

pub fn dispatch_due_alerts(core: &mut Core, now_ms: u64) {
    let view = core.view();
    if !view.is_the_gateway() {
        return;
    }
    let DueAlerts {
        settled,
        alerts,
        pushes,
    } = notifications::due_alerts(&view, now_ms);
    if !settled.is_empty() {
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            notifications::settle_alerts(step, &settled)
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
    for (app, alert) in pushes {
        notifications::enqueue_push(&mut core.view(), app, &alert);
    }
}

#[cfg(test)]
mod tests;
