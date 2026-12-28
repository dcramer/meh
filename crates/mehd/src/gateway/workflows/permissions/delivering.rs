use crate::{
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, Step, View, While,
        base::work::{Did, Next},
        components::{
            notifications,
            permissions::{gives_up, is_delivered, is_forgotten},
            threads::{is_thread_missing, schedule_job_after_hello},
        },
        shared::{
            api::{Reached, where_it_runs},
            permissions::{StoredRequest, one, open},
            threads::Turned,
        },
    },
    now_ms,
};
use meh_link::{
    answer::{FailureKind, read},
    api::{
        What, for_thread, order,
        permissions::OutcomeReceipt,
        work::{Key, Kind},
    },
};
use meh_proto::id::{DeviceId, PermissionId, ThreadId};
use std::time::Duration;

pub(super) const NOTED_WITHIN: Duration = Duration::from_secs(11 * 60);
const ASKS_AGAIN_AFTER: Duration = Duration::from_secs(30);

fn ended(view: &View) -> Vec<StoredRequest> {
    let all = view.read(open).unwrap_or_else(|error| {
        meh_telemetry::report!(error, "couldn't read the permission requests");
        vec![]
    });
    let ended = all.into_iter().filter(|its| its.outcome().is_some());
    ended.collect()
}

pub fn delivers_there(view: &mut View, device: DeviceId) {
    let is_there = |thread| where_it_runs(view, thread).is_ok_and(|its| its == device);
    let all = ended(view).into_iter();
    let there: Vec<_> = all.filter(|its| is_there(its.thread())).collect();
    for its in there {
        delivers(view, &its);
    }
}

pub fn delivers(view: &mut View, request: &StoredRequest) {
    schedule(view, request.id(), request.thread());
}

fn schedule(view: &mut View, id: PermissionId, thread: ThreadId) {
    if let Ok(device) = where_it_runs(view, thread) {
        let key = Key::new(Kind::PermissionOutcomes, id.to_string());
        schedule_job_after_hello(view, key, device, move |gateway| deliver(gateway, id));
    }
}

pub(super) fn outcome(
    gateway: &Gateway,
    id: PermissionId,
) -> Result<Option<(DeviceId, What, Duration)>> {
    gateway.with(|core| {
        let view = core.view();
        let request = view.read(|db| one(db, id))?;
        let Some(request) = request.filter(StoredRequest::is_open) else {
            return Ok(None);
        };
        let Some(outcome) = request.outcome().cloned() else {
            return Ok(None);
        };
        let device = where_it_runs(&view, request.thread())?;
        let command = for_thread::PermissionOver {
            permission: id,
            call: request.call().to_owned(),
            outcome,
        };
        let what = order::Thread::new(request.thread(), command).into();
        let left_ms = noted_until_ms(&request).map(|until| until.saturating_sub(now_ms()));
        let within = left_ms.map_or(NOTED_WITHIN, Duration::from_millis);
        Ok(Some((device, what, within)))
    })
}

fn settles(
    core: &mut Core,
    change: impl FnOnce(&mut Step) -> Result<Option<StoredRequest>>,
) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        let Some(its) = change(step)?.filter(|its| !its.is_open()) else {
            return Ok(());
        };
        let Some(before) = step.index().threads.get(&its.thread()).cloned() else {
            return Ok(());
        };
        let mut now = before.clone();
        now.asks_permission(None);
        let turned = Turned {
            thread: its.thread(),
            before: Some(before),
            now,
        };
        notifications::threads_changed(step, &[turned])
    })
}

fn noted_until_ms(request: &StoredRequest) -> Option<u64> {
    let told_ms = request.told_ms()?;
    Some(told_ms + NOTED_WITHIN.as_millis() as u64)
}

fn waits_for_its_note(gateway: &Gateway, id: PermissionId) -> Result<Option<Next>> {
    gateway.with(|core| {
        let view = core.view();
        let Some(request) = view.read(|db| one(db, id))? else {
            return Ok(Some(Next::Never));
        };
        let Some(until_ms) = noted_until_ms(&request) else {
            return Ok(None);
        };
        if now_ms() >= until_ms {
            settles(core, |step| gives_up(step, id))?;
            return Ok(Some(Next::Never));
        }
        let listed = view.index().threads.get(&request.thread());
        let is_named = listed.is_some_and(|its| its.summary.permission == Some(id));
        Ok(is_named.then_some(Next::At(until_ms)))
    })
}

fn is_received(gateway: &Gateway, id: PermissionId, receipt: OutcomeReceipt) -> Result<Next> {
    gateway.with(|core| {
        settles(core, |step| is_delivered(step, id, receipt))?;
        let view = core.view();
        let Some(request) = view.read(|db| one(db, id))? else {
            return Ok(Next::Never);
        };
        let again_ms = now_ms() + ASKS_AGAIN_AFTER.as_millis() as u64;
        Ok(noted_until_ms(&request).map_or(Next::Never, |until| Next::At(until.min(again_ms))))
    })
}

fn is_missing(gateway: &Gateway, id: PermissionId, device: DeviceId) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let Some(request) = view.read(|db| one(db, id))? else {
            return Ok(());
        };
        let has_moved = where_it_runs(&view, request.thread()).is_ok_and(|its| its != device);
        if has_moved {
            delivers(&mut core.view(), &request);
            return Ok(());
        }
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            is_forgotten(step, id)
        })
    })
}

fn is_too_old(error: &GatewayError) -> bool {
    matches!(error, GatewayError::Worker(why) if why.kind == FailureKind::TooOld)
}

async fn deliver(gateway: Gateway, id: PermissionId) -> Did {
    if let Some(next) = waits_for_its_note(&gateway, id)? {
        return Ok(next);
    }
    let Some((device, what, within)) = outcome(&gateway, id)? else {
        return Ok(Next::Never);
    };
    match gateway.reaches(None, device, what, within).await {
        Reached::Not | Reached::Lost => {}
        Reached::Answered(Err(error)) if is_too_old(&error) => {}
        Reached::Answered(Err(error)) if is_thread_missing(&error) => {
            is_missing(&gateway, id, device)?
        }
        Reached::Answered(Err(error)) => return Err(error.into()),
        Reached::Answered(Ok(receipt)) => {
            let receipt = read::<for_thread::PermissionOver>(receipt)?;
            return Ok(is_received(&gateway, id, receipt)?);
        }
    }
    Ok(Next::Never)
}
