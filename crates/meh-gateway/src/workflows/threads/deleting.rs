use super::{
    expiring::{ARCHIVED_AGAIN, MOVED, TOO_MANY},
    is_forgotten,
};
use crate::{
    Core, Gateway, Keep, Result, Step, View, While,
    components::{artifacts, github, permissions, threads},
    shared::{
        access::Caller,
        api::{Words, where_it_runs, words},
    },
};
use meh_link::{
    api::{
        Index, Listed, ThreadCommand, ThreadNews,
        artifacts::ArtifactDisposition,
        gateway_rpc,
        threads::{
            AsksAThread as _, DeleteThread, DeleteThreadWithArtifacts, DeleteThreads,
            DeleteThreadsWithArtifacts, ExpireThreads, LeftAlone,
        },
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{ArtifactId, DeviceId, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

const IS_A_SPACE: &str = "delete the space instead";
const OPEN_BELOW: &str = "one of its subthreads is still open";
const HAS_ARTIFACTS: &str = "this thread owns artifacts; choose whether to delete or move them";

pub fn went(view: &mut View, thread: ThreadId, before: &Listed) {
    threads::has_news(view, thread, ThreadNews::Gone);
    github::threads_changed(view, [(Some(&before.summary), None)]);
}

pub async fn delete_thread(gateway: Gateway, caller: Caller, asked: DeleteThread) -> Result<()> {
    delete_one_thread(gateway, caller, asked.thread, asked.command(), None).await
}

pub async fn delete_thread_with_artifacts(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteThreadWithArtifacts,
) -> Result<()> {
    let thread = asked.thread;
    let disposition = asked.disposition.clone();
    let expected = asked.expected_artifacts.clone();
    delete_one_thread(
        gateway,
        caller,
        thread,
        asked.command(),
        Some((disposition, expected)),
    )
    .await
}

async fn delete_one_thread(
    gateway: Gateway,
    caller: Caller,
    thread: ThreadId,
    command: ThreadCommand,
    with_artifacts: Option<(ArtifactDisposition, BTreeSet<ArtifactId>)>,
) -> Result<()> {
    if let Some((ArtifactDisposition::Move { target }, ref expected_artifacts)) = with_artifacts {
        let to_move = gateway.with(|core| -> Result<_> {
            let view = core.view();
            if threads::starting(&view, thread).is_some() {
                return Ok(Vec::new());
            }
            let index = view.index();
            isnt_a_space(index, thread).map_err(RpcError::from)?;
            let all = threads::with_all_below(&view, thread);
            let deleting_set: BTreeSet<ThreadId> = all.iter().map(|(id, _)| *id).collect();
            let affected = artifacts::affected_for_delete(index, &deleting_set);
            if affected.iter().any(|a| !expected_artifacts.contains(&a.id)) {
                return Err(RpcError::new(
                    RpcErrorKind::MovedOn,
                    "another artifact was added since you looked",
                )
                .into());
            }
            if !affected.is_empty() {
                artifacts::validate_move_target_for_delete(
                    index,
                    &affected,
                    &deleting_set,
                    target,
                )?;
            }
            Ok(affected)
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

    let queued_devices = gateway.with(|core| -> Result<BTreeSet<DeviceId>> {
        let view = core.view();
        if let Some(its) = threads::starting(&view, thread) {
            let devices = core.act(&caller, Keep::ForSure, |step| {
                step.log_anyway(format!("took back new thread {thread}"));
                threads::forget_start(step, thread, its.on)
            })?;
            let mut view = core.view();
            for device in devices {
                threads::deletes_there(&mut view, device);
            }
            return Ok(BTreeSet::new());
        }
        let index = view.index();
        let what = gateway_rpc::Thread::new(thread, command).into();
        let words = words(index, where_it_runs(&view, thread)?, &what);
        isnt_a_space(index, thread).map_err(RpcError::from)?;
        let all = threads::with_all_below(&view, thread);
        let deleting_set: BTreeSet<ThreadId> = all.iter().map(|(id, _)| *id).collect();
        let mut artifact_devices = BTreeSet::new();
        match with_artifacts {
            Some((ArtifactDisposition::Delete, expected_artifacts)) => {
                delete_with_before(
                    core,
                    Some(&caller),
                    &all,
                    words,
                    |step| {
                        artifact_devices = artifacts::delete_affected_in_tx(
                            step,
                            &deleting_set,
                            &expected_artifacts,
                        )?;
                        Ok(())
                    },
                    |_| Ok(()),
                )?;
            }
            Some((ArtifactDisposition::Move { .. }, _)) => {
                delete_with_before(
                    core,
                    Some(&caller),
                    &all,
                    words,
                    |step| {
                        if !artifacts::affected_for_delete(step.index(), &deleting_set).is_empty() {
                            return Err(RpcError::new(
                                RpcErrorKind::MovedOn,
                                "another artifact was added since you looked",
                            )
                            .into());
                        }
                        Ok(())
                    },
                    |_| Ok(()),
                )?;
            }
            None => {
                if !artifacts::affected_for_delete(index, &deleting_set).is_empty() {
                    return Err(RpcError::new(RpcErrorKind::MovedOn, HAS_ARTIFACTS).into());
                }
                goes(core, Some(&caller), &all, words)?;
            }
        }
        Ok(artifact_devices)
    })?;
    if !queued_devices.is_empty() {
        gateway.with(|core| {
            let mut view = core.view();
            for device in queued_devices {
                crate::workflows::artifacts::reconcile_device(&mut view, device);
            }
        });
    }
    Ok(())
}

pub async fn delete_threads(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteThreads,
) -> Result<LeftAlone> {
    delete_many_threads(gateway, caller, asked.device, &asked.archived_at_ms, None).await
}

pub async fn delete_threads_with_artifacts(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteThreadsWithArtifacts,
) -> Result<LeftAlone> {
    delete_many_threads(
        gateway,
        caller,
        asked.device,
        &asked.archived_at_ms,
        Some((asked.disposition, asked.expected_artifacts)),
    )
    .await
}

async fn delete_many_threads(
    gateway: Gateway,
    caller: Caller,
    device: DeviceId,
    archived_at_ms: &BTreeMap<ThreadId, u64>,
    with_artifacts: Option<(ArtifactDisposition, BTreeSet<ArtifactId>)>,
) -> Result<LeftAlone> {
    if archived_at_ms.len() > ExpireThreads::MOST_THREADS {
        return Err(RpcError::from(TOO_MANY).into());
    }
    let mut move_failed_threads: BTreeMap<ThreadId, String> = BTreeMap::new();
    if let Some((ArtifactDisposition::Move { target }, ref expected_artifacts)) = with_artifacts {
        let planned_moves = gateway.with(|core| {
            let view = core.view();
            let index = view.index();
            let there: Vec<_> = archived_at_ms
                .keys()
                .filter(|id| index.threads.contains_key(id))
                .copied()
                .collect();
            let groups = threads::each_with_all_below(&view, there);
            let candidate_deleting: BTreeSet<ThreadId> = groups
                .iter()
                .flat_map(|(_, all)| all.iter().map(|(id, _)| *id))
                .collect();
            let mut to_move = Vec::new();
            for (thread, all) in &groups {
                if is_as_seen(&view, *thread, all, device, archived_at_ms).is_err() {
                    continue;
                }
                let family_set: BTreeSet<ThreadId> = all.iter().map(|(id, _)| *id).collect();
                let affected = artifacts::affected_for_delete(index, &family_set);
                if affected.is_empty()
                    || affected.iter().any(|a| !expected_artifacts.contains(&a.id))
                {
                    continue;
                }
                if artifacts::validate_move_target_for_delete(
                    index,
                    &affected,
                    &candidate_deleting,
                    target,
                )
                .is_ok()
                {
                    to_move.push((*thread, affected));
                }
            }
            to_move
        });
        for (thread, affected) in planned_moves {
            for summary in affected {
                if let Err(err) = artifacts::move_with_archived(
                    &gateway,
                    &caller,
                    summary.id,
                    target,
                    summary.ownership_generation,
                )
                .await
                {
                    move_failed_threads.insert(thread, err.to_string());
                    break;
                }
            }
        }
    }

    let (left_alone, queued_devices) =
        gateway.with(|core| -> Result<(LeftAlone, BTreeSet<DeviceId>)> {
            let view = core.view();
            let index = view.index();
            let there: Vec<_> = archived_at_ms
                .keys()
                .filter(|id| index.threads.contains_key(id))
                .copied()
                .collect();
            let groups = threads::each_with_all_below(&view, there);
            let mut why = BTreeMap::new();
            let mut blocked_members = BTreeSet::new();
            let candidate_deleting: BTreeSet<ThreadId> = groups
                .iter()
                .flat_map(|(_, all)| all.iter().map(|(id, _)| *id))
                .collect();
            for (thread, all) in &groups {
                if let Some(err) = move_failed_threads.get(thread) {
                    why.insert(*thread, err.clone());
                    blocked_members.extend(all.iter().map(|(id, _)| *id));
                    continue;
                }
                let family_set: BTreeSet<ThreadId> = all.iter().map(|(id, _)| *id).collect();
                let affected = artifacts::affected_for_delete(index, &family_set);
                if let Err(stays) = is_as_seen(&view, *thread, all, device, archived_at_ms) {
                    why.insert(*thread, stays.to_owned());
                    if !affected.is_empty() {
                        blocked_members.extend(all.iter().map(|(id, _)| *id));
                    }
                    continue;
                }
                match &with_artifacts {
                    None => {
                        if !affected.is_empty() {
                            why.insert(*thread, HAS_ARTIFACTS.to_owned());
                            blocked_members.extend(all.iter().map(|(id, _)| *id));
                        }
                    }
                    Some((ArtifactDisposition::Delete, expected_artifacts)) => {
                        if affected.iter().any(|a| !expected_artifacts.contains(&a.id)) {
                            why.insert(
                                *thread,
                                "another artifact was added since you looked".to_owned(),
                            );
                            blocked_members.extend(all.iter().map(|(id, _)| *id));
                        }
                    }
                    Some((ArtifactDisposition::Move { target }, expected_artifacts)) => {
                        if affected.iter().any(|a| !expected_artifacts.contains(&a.id)) {
                            why.insert(
                                *thread,
                                "another artifact was added since you looked".to_owned(),
                            );
                            blocked_members.extend(all.iter().map(|(id, _)| *id));
                            continue;
                        }
                        if !affected.is_empty() {
                            let reason = match artifacts::validate_move_target_for_delete(
                                index,
                                &affected,
                                &candidate_deleting,
                                *target,
                            ) {
                                Err(err) => err.to_string(),
                                Ok(()) => "another artifact was added since you looked".to_owned(),
                            };
                            why.insert(*thread, reason);
                            blocked_members.extend(all.iter().map(|(id, _)| *id));
                        }
                    }
                }
            }
            let (mut goes_too, mut said) = (BTreeMap::new(), vec![]);
            for (thread, all) in groups {
                if why.contains_key(&thread) {
                    continue;
                }
                if blocked_members.contains(&thread) {
                    why.insert(
                        thread,
                        "a parent thread couldn't be deleted with its artifacts".to_owned(),
                    );
                    continue;
                }
                let what = gateway_rpc::Thread::new(thread, ThreadCommand::Delete).into();
                said.extend(words(index, where_it_runs(&view, thread)?, &what));
                goes_too.extend(all);
            }
            let mut artifact_devices = BTreeSet::new();
            if !goes_too.is_empty() {
                let deleting_set: BTreeSet<ThreadId> = goes_too.keys().copied().collect();
                let all: Vec<_> = goes_too.into_iter().collect();
                match with_artifacts {
                    Some((ArtifactDisposition::Delete, expected_artifacts)) => {
                        delete_with_before(
                            core,
                            Some(&caller),
                            &all,
                            said,
                            |step| {
                                artifact_devices = artifacts::delete_affected_in_tx(
                                    step,
                                    &deleting_set,
                                    &expected_artifacts,
                                )?;
                                Ok(())
                            },
                            |_| Ok(()),
                        )?;
                    }
                    Some((ArtifactDisposition::Move { .. }, _)) => {
                        delete_with_before(
                            core,
                            Some(&caller),
                            &all,
                            said,
                            |step| {
                                if !artifacts::affected_for_delete(step.index(), &deleting_set)
                                    .is_empty()
                                {
                                    return Err(RpcError::new(
                                        RpcErrorKind::MovedOn,
                                        "another artifact was added since you looked",
                                    )
                                    .into());
                                }
                                Ok(())
                            },
                            |_| Ok(()),
                        )?;
                    }
                    None => {
                        goes(core, Some(&caller), &all, said)?;
                    }
                }
            }
            Ok((LeftAlone { why }, artifact_devices))
        })?;
    if !queued_devices.is_empty() {
        gateway.with(|core| {
            let mut view = core.view();
            for dev in queued_devices {
                crate::workflows::artifacts::reconcile_device(&mut view, dev);
            }
        });
    }
    Ok(left_alone)
}

fn isnt_a_space(index: &Index, thread: ThreadId) -> std::result::Result<(), &'static str> {
    let listed = index.threads.get(&thread);
    match listed.is_some_and(|listed| listed.target.space().is_some()) {
        true => Err(IS_A_SPACE),
        false => Ok(()),
    }
}

fn is_as_seen(
    view: &View,
    thread: ThreadId,
    all: &[(ThreadId, DeviceId)],
    device: DeviceId,
    archived_at_ms: &BTreeMap<ThreadId, u64>,
) -> std::result::Result<(), &'static str> {
    isnt_a_space(view.index(), thread)?;
    let threads = &view.index().threads;
    for (id, on) in all {
        let is_picked = archived_at_ms.contains_key(id);
        if is_picked && *on != device {
            return Err(MOVED);
        }
        let summary = threads.get(id).map(|its| &its.summary);
        let archived = summary.and_then(|its| its.archived.and(its.archived_at_ms));
        let seen = archived_at_ms.get(id);
        match archived {
            None if *id != thread => return Err(OPEN_BELOW),
            now if seen.is_some() && now.as_ref() != seen => return Err(ARCHIVED_AGAIN),
            _ => {}
        }
    }
    Ok(())
}

pub fn goes(
    core: &mut Core,
    by: Option<&Caller>,
    all: &[(ThreadId, DeviceId)],
    words: impl IntoIterator<Item = Words>,
) -> Result<()> {
    delete_with(core, by, all, words, |_| Ok(()))
}

pub fn delete_with(
    core: &mut Core,
    by: Option<&Caller>,
    all: &[(ThreadId, DeviceId)],
    words: impl IntoIterator<Item = Words>,
    also: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    delete_with_before(core, by, all, words, |_| Ok(()), also)
}

pub fn delete_with_before(
    core: &mut Core,
    by: Option<&Caller>,
    all: &[(ThreadId, DeviceId)],
    words: impl IntoIterator<Item = Words>,
    before: impl FnOnce(&mut Step) -> Result<()>,
    also: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    let view = core.view();
    let listed = all
        .iter()
        .filter_map(|(id, _)| view.index().threads.get_key_value(id));
    let listed: Vec<_> = listed.map(|(id, its)| (*id, its.clone())).collect();
    let delete = |step: &mut Step| {
        before(step)?;
        let mut artifact_devices = BTreeSet::new();
        for (thread, _) in all {
            artifact_devices.extend(is_forgotten(step, *thread)?);
            permissions::set_subthread(step, *thread, false)?;
        }
        let devices = threads::delete(step, all)?;
        words.into_iter().for_each(|it| step.log_anyway(it.did));
        also(step)?;
        Ok((devices, artifact_devices))
    };
    let (devices, artifact_devices): (BTreeSet<_>, BTreeSet<_>) = match by {
        Some(caller) => core.act(caller, Keep::ForSure, delete),
        None => core.save(While::ItsTheGateway, Keep::ForSure, delete),
    }?;
    let mut view = core.view();
    for (thread, before) in &listed {
        went(&mut view, *thread, before);
    }
    for device in devices {
        threads::deletes_there(&mut view, device);
    }
    for device in artifact_devices {
        crate::workflows::artifacts::reconcile_device(&mut view, device);
    }
    Ok(())
}
