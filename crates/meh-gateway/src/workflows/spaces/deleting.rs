use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Next},
    components::{automations, living_artifacts, spaces, threads},
    shared::{access::Caller, api::Reached},
    workflows::threads::{delete_with, detaches},
};
use meh_link::{
    api::{
        SpaceSummary, background_jobs::JobKind, gateway_rpc, spaces::DeleteSpace,
        worker_commands::DeleteSpaceFolder,
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{DeviceId, SpaceId, ThreadId};
use std::time::Duration;

const STARTED_MORE: &str = "it has started another thread since you looked";
const DELETES_WITHIN: Duration = Duration::from_secs(2 * 60);

fn open_children(view: &View, thread: ThreadId) -> Vec<ThreadId> {
    let all = view.index().threads.iter();
    let children = all.filter(|(_, its)| {
        its.summary.parent == Some(thread)
            && its.summary.archived.is_none()
            && !its.summary.has_expired()
    });
    children.map(|(id, _)| *id).collect()
}

fn all_of(view: &View, its: &SpaceSummary, with_children: bool) -> Vec<(ThreadId, DeviceId)> {
    let mut all = threads::with_all_below(view, its.thread_id);
    all.retain(|(thread, _)| with_children || *thread == its.thread_id);
    all
}

pub(crate) async fn delete_space(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteSpace,
) -> Result<()> {
    let DeleteSpace {
        space,
        delete_children,
        expected_children,
    } = asked;
    let lock = gateway.with(|core| spaces::lock(&mut core.view(), space));
    let _alone = lock.lock().await;
    gateway.with(|core| {
        let view = core.view();
        let its = spaces::find(&view, space)?;
        if its.deleting {
            return Ok(());
        }
        let is_expected = |id: &ThreadId| {
            let expected = expected_children.as_ref();
            *id == its.thread_id || expected.is_none_or(|all| all.contains(id))
        };
        let mut goes = all_of(&view, &its, delete_children).into_iter();
        if !goes.all(|(thread, _)| is_expected(&thread)) {
            return Err(RpcError::new(RpcErrorKind::MovedOn, STARTED_MORE).into());
        }
        if !delete_children {
            for thread in open_children(&view, its.thread_id) {
                detaches(core, caller.device(), thread)?;
            }
        }
        let view = core.view();
        let owner = its.owner_device_id;
        let has_owner = view.index().state.devices.contains_key(&owner);
        let mut all = all_of(&view, &its, delete_children);
        let unpromoted_runs = view.read(|db| {
            automations::unpromoted_threads_for_owner(
                db,
                meh_proto::thread::ThreadTarget::Space(space),
            )
        })?;
        for (tid, worker_opt) in &unpromoted_runs {
            let worker = view
                .index()
                .threads
                .get(tid)
                .map(|l| l.worker)
                .or(*worker_opt);
            if let Some(worker) = worker
                && !all.iter().any(|(existing, _)| existing == tid)
            {
                all.push((*tid, worker));
            }
        }
        let notes = |step: &mut Step| {
            step.log_anyway(format!("deleted the space {}", its.name));
            let deleted_runs =
                automations::delete_for_owner(step, meh_proto::thread::ThreadTarget::Space(space))?;
            for (tid, _) in deleted_runs {
                threads::forget_automation(step, tid);
            }
            spaces::start_deletion(step, space, &its)?;
            match has_owner {
                true => Ok(()),
                false => {
                    living_artifacts::delete_for_space(step, space)?;
                    spaces::finish_deletion(step, space)
                }
            }
        };
        delete_with(core, Some(&caller), &all, [], notes)?;
        deletes_there(&mut core.view(), owner);
        Ok(())
    })
}

pub fn deletes_there(view: &mut View, owner: DeviceId) {
    threads::schedule_device_job_after_hello(view, JobKind::SpaceDeletions, owner, deletes);
}

fn is_deleted(core: &mut Core, owner: DeviceId, space: SpaceId) -> Result<()> {
    core.save(
        While::ItMoves,
        Keep::ForSure,
        |step| match spaces::deletions_on(step.tx(), owner)?.contains(&space) {
            true => {
                living_artifacts::delete_for_space(step, space)?;
                spaces::finish_deletion(step, space)
            }
            false => Ok(()),
        },
    )
}

async fn deletes(gateway: Gateway, owner: DeviceId) -> Did {
    let due = gateway.with(|core| {
        let view = core.view();
        view.read(|db| spaces::deletions_on(db, owner))
    })?;
    let mut last_error = None;
    for space in due {
        let lock = gateway.with(|core| spaces::lock(&mut core.view(), space));
        let _alone = lock.lock().await;
        let is_due = gateway.with(|core| {
            let view = core.view();
            view.read(|db| spaces::deletions_on(db, owner))
        })?;
        if !is_due.contains(&space) {
            continue;
        }
        let command = DeleteSpaceFolder { space }.into();
        let what = gateway_rpc::Worker { command }.into();
        match gateway.reaches(None, owner, what, DELETES_WITHIN).await {
            Reached::Not | Reached::Lost => return Ok(Next::Never),
            Reached::Answered(Ok(_)) => gateway.with(|core| is_deleted(core, owner, space))?,
            Reached::Answered(Err(error)) => last_error = Some(error),
        }
    }
    last_error.map_or(Ok(Next::Never), |error: GatewayError| Err(error.into()))
}
