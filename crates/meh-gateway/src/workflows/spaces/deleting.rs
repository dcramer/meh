use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Next},
    components::{artifacts, automations, spaces, threads},
    shared::{access::Caller, api::Reached},
    workflows::threads::{delete_with_before, detaches},
};
use meh_link::{
    api::{
        SpaceSummary,
        artifacts::ArtifactDisposition,
        background_jobs::JobKind,
        gateway_rpc,
        spaces::{DeleteSpace, DeleteSpaceWithArtifacts},
        worker_commands::DeleteSpaceFolder,
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{ArtifactId, DeviceId, SpaceId, ThreadId};
use std::{collections::BTreeSet, time::Duration};

const STARTED_MORE: &str = "it has started another thread since you looked";
const HAS_ARTIFACTS: &str = "this space owns artifacts; choose whether to delete or move them";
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
    delete_space_inner(
        gateway,
        caller,
        asked.space,
        asked.delete_children,
        asked.expected_children,
        None,
    )
    .await
}

pub(crate) async fn delete_space_with_artifacts(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteSpaceWithArtifacts,
) -> Result<()> {
    delete_space_inner(
        gateway,
        caller,
        asked.space,
        asked.delete_children,
        asked.expected_children,
        Some((asked.disposition, asked.expected_artifacts)),
    )
    .await
}

async fn delete_space_inner(
    gateway: Gateway,
    caller: Caller,
    space: SpaceId,
    delete_children: bool,
    expected_children: Option<BTreeSet<ThreadId>>,
    with_artifacts: Option<(ArtifactDisposition, BTreeSet<ArtifactId>)>,
) -> Result<()> {
    let lock = gateway.with(|core| spaces::lock(&mut core.view(), space));
    let _alone = lock.lock().await;
    if let Some((ArtifactDisposition::Move { target }, ref expected_artifacts)) = with_artifacts {
        let to_move = gateway.with(|core| -> Result<_> {
            let view = core.view();
            let its = spaces::find(&view, space)?;
            if its.deleting {
                return Ok(Vec::new());
            }
            let unpromoted_runs = view.read(|db| {
                automations::unpromoted_threads_for_owner(
                    db,
                    meh_proto::thread::ThreadTarget::Space(space),
                )
            })?;
            let mut pre_deleting: BTreeSet<ThreadId> = all_of(&view, &its, delete_children)
                .into_iter()
                .map(|(tid, _)| tid)
                .collect();
            pre_deleting.insert(its.thread_id);
            for (tid, _) in &unpromoted_runs {
                pre_deleting.insert(*tid);
            }
            let pre_affected = artifacts::affected_for_delete(view.index(), &pre_deleting);
            if pre_affected
                .iter()
                .any(|a| !expected_artifacts.contains(&a.id))
            {
                return Err(RpcError::new(
                    RpcErrorKind::MovedOn,
                    "another artifact was added since you looked",
                )
                .into());
            }
            if !pre_affected.is_empty() {
                artifacts::validate_move_target_for_delete(
                    view.index(),
                    &pre_affected,
                    &pre_deleting,
                    target,
                )?;
            }
            Ok(pre_affected)
        })?;
        for summary in to_move {
            artifacts::move_with_archived(
                &gateway,
                &caller,
                summary.id,
                target,
                summary.ownership_generation,
            )
            .await?;
        }
    }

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
        let unpromoted_runs = view.read(|db| {
            automations::unpromoted_threads_for_owner(
                db,
                meh_proto::thread::ThreadTarget::Space(space),
            )
        })?;
        let mut pre_deleting: BTreeSet<ThreadId> = all_of(&view, &its, delete_children)
            .into_iter()
            .map(|(tid, _)| tid)
            .collect();
        pre_deleting.insert(its.thread_id);
        for (tid, _) in &unpromoted_runs {
            pre_deleting.insert(*tid);
        }
        let pre_affected = artifacts::affected_for_delete(view.index(), &pre_deleting);
        match &with_artifacts {
            None => {
                if !pre_affected.is_empty() {
                    return Err(RpcError::new(RpcErrorKind::MovedOn, HAS_ARTIFACTS).into());
                }
            }
            Some((ArtifactDisposition::Delete, expected_artifacts)) => {
                if pre_affected
                    .iter()
                    .any(|a| !expected_artifacts.contains(&a.id))
                {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        "another artifact was added since you looked",
                    )
                    .into());
                }
            }
            Some((ArtifactDisposition::Move { .. }, _)) => {
                if !pre_affected.is_empty() {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        "another artifact was added since you looked",
                    )
                    .into());
                }
            }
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
        let mut deleting_set: BTreeSet<ThreadId> = all.iter().map(|(tid, _)| *tid).collect();
        deleting_set.insert(its.thread_id);
        let space_thread_id = its.thread_id;
        let mut artifact_devices = BTreeSet::new();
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
                    let _ = artifacts::delete_for_thread(step, space_thread_id)?;
                    spaces::finish_deletion(step, space)
                }
            }
        };
        delete_with_before(
            core,
            Some(&caller),
            &all,
            [],
            |step| {
                match &with_artifacts {
                    Some((ArtifactDisposition::Delete, expected_artifacts)) => {
                        artifact_devices = artifacts::delete_affected_in_tx(
                            step,
                            &deleting_set,
                            expected_artifacts,
                        )?;
                    }
                    Some((ArtifactDisposition::Move { .. }, _)) => {
                        if !artifacts::affected_for_delete(step.index(), &deleting_set).is_empty() {
                            return Err(RpcError::new(
                                RpcErrorKind::MovedOn,
                                "another artifact was added since you looked",
                            )
                            .into());
                        }
                    }
                    None => {
                        if !artifacts::affected_for_delete(step.index(), &deleting_set).is_empty() {
                            return Err(RpcError::new(RpcErrorKind::MovedOn, HAS_ARTIFACTS).into());
                        }
                    }
                }
                Ok(())
            },
            notes,
        )?;
        let mut view = core.view();
        deletes_there(&mut view, owner);
        for dev in artifact_devices {
            crate::workflows::artifacts::reconcile_device(&mut view, dev);
        }
        Ok(())
    })
}

pub fn deletes_there(view: &mut View, owner: DeviceId) {
    threads::schedule_device_job_after_hello(view, JobKind::SpaceDeletions, owner, deletes);
}

fn is_deleted(core: &mut Core, owner: DeviceId, space: SpaceId) -> Result<()> {
    let artifact_devices =
        core.save(
            While::ItMoves,
            Keep::ForSure,
            |step| match spaces::deletions_on(step.tx(), owner)?.contains(&space) {
                true => {
                    let mut artifact_devices = BTreeSet::new();
                    if let Some(space_thread) = step.index().spaces.get(&space).map(|s| s.thread_id)
                    {
                        artifact_devices.extend(artifacts::delete_for_thread(step, space_thread)?);
                    }
                    spaces::finish_deletion(step, space)?;
                    Ok(artifact_devices)
                }
                false => Ok(BTreeSet::new()),
            },
        )?;
    for device in artifact_devices {
        crate::workflows::artifacts::reconcile_device(&mut core.view(), device);
    }
    Ok(())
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
