mod inspect;
mod store;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use store::CROSS_DEVICE_MOVE_UNSUPPORTED;
pub use store::{
    EXTENSION_NOTES_TABLE, LEGACY_SANDBOX_AND_EDITOR, LEGACY_TABLES, RENAME_TO_ARTIFACTS,
    affected_for_delete, all, delete, delete_affected_in_tx, delete_for_thread, deletions_on,
    finish_deletion, fit, forget_devices, list_created, load_extension_note, load_routing_meta,
    load_summary, owner_device_for_thread, queue_deletion, rehome_for_thread, replace_device,
    report_diagnostic, save_extension_note, take_all_reported, take_report, unlist_missing,
    validate_move_target_for_delete, with_indexed_owner,
};

use crate::{
    Gateway, GatewayError, Keep, Result, View, While, now_ms,
    shared::{
        access::{Caller, RequestedBy},
        api::{Goes, Listener, Routes, asks, comes_back},
        devices,
        settings::set,
    },
};
use meh_daemon_common::keyed_lock::KeyedLock;
use meh_link::{
    api::{
        Index,
        artifacts::{
            ArtifactBlobSelection, ArtifactEvent, ArtifactInspectEvent, ArtifactReport,
            ClaimArtifactEval, ClaimArtifactEvalReply, DEFAULT_EVAL_TIMEOUT_MS, EditArtifactReply,
            EditArtifactRequest, EvalArtifactOutcome, FollowArtifact, InspectArtifact,
            ListArtifactVersions, ListArtifactVersionsReply, ListArtifacts, ListArtifactsReply,
            MAX_EVAL_SCRIPT_BYTES, MAX_EVAL_TIMEOUT_MS, ManageArtifact, ManageArtifactAction,
            MoveArtifactTarget, MutateArtifactState, PinArtifact, ReadArtifact, ReadArtifactReply,
            ReplyArtifactEval, UpdateArtifactFrame, WorkerArtifactData, WorkerEvalArtifactRequest,
            WorkerListArtifactsRequest, WorkerManageArtifactRequest,
            WorkerMutateArtifactStateRequest, WorkerReadArtifactReply, WorkerReadArtifactRequest,
            same_artifact_family, space_for_owner,
        },
        worker_commands::{
            EditArtifact as WorkerEditArtifactCmd,
            ListArtifactVersions as WorkerListArtifactVersionsCmd,
            ManageArtifact as WorkerManageArtifactCmd,
            MutateArtifactState as WorkerMutateArtifactStateCmd,
            ReadArtifact as WorkerReadArtifactCmd,
        },
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    artifact::{ArtifactSummary, StateMutationOutcome, validate_rel_path},
    id::{ArtifactId, DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Mutex, broadcast, watch},
    time::Instant,
};

const EVENT_CHANNEL_CAPACITY: usize = 64;
const DEFAULT_LIST_LIMIT: usize = 100;
const DIAGNOSTIC_DEDUP_WINDOW_MS: u64 = 60_000;
const MAX_DIAGNOSTIC_FORWARDS_PER_MIN: usize = 5;
pub const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);
const RETURN_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
enum ArtifactSignal {
    Reported {
        at_ms: u64,
        events: Vec<ArtifactEvent>,
    },
    Local(Box<ArtifactEvent>),
    Resnapshot,
}

pub struct State {
    streams: BTreeMap<ArtifactId, broadcast::Sender<ArtifactSignal>>,
    outdated_owners: BTreeSet<ArtifactId>,
    listed_elsewhere: BTreeMap<(DeviceId, ArtifactId), ArtifactSummary>,
    diagnostic_seen: BTreeMap<(ArtifactId, u64, String), u64>,
    diagnostic_window: BTreeMap<ArtifactId, Vec<u64>>,
    inspect: inspect::InspectRegistry,
    notes_rev: watch::Sender<u64>,
    locks: KeyedLock<ArtifactId>,
    creates: KeyedLock<(ThreadId, String)>,
    devices_return_until: Instant,
}

impl State {
    pub fn load() -> Self {
        Self {
            streams: BTreeMap::new(),
            outdated_owners: BTreeSet::new(),
            listed_elsewhere: BTreeMap::new(),
            diagnostic_seen: BTreeMap::new(),
            diagnostic_window: BTreeMap::new(),
            inspect: inspect::InspectRegistry::default(),
            notes_rev: watch::channel(0).0,
            locks: KeyedLock::default(),
            creates: KeyedLock::default(),
            devices_return_until: Instant::now() + RETURN_WITHIN,
        }
    }

    pub fn subscribe_notes(&self) -> watch::Receiver<u64> {
        self.notes_rev.subscribe()
    }

    pub(super) fn bump_notes(&self) {
        let next = self.notes_rev.borrow().wrapping_add(1);
        let _ = self.notes_rev.send(next);
    }

    pub fn should_forward_diagnostic(
        &mut self,
        artifact: ArtifactId,
        version: u64,
        message: &str,
        at_ms: u64,
    ) -> bool {
        let cutoff = at_ms.saturating_sub(DIAGNOSTIC_DEDUP_WINDOW_MS);
        self.diagnostic_seen.retain(|_, ts| *ts >= cutoff);
        let key = (artifact, version, message.to_owned());
        if self.diagnostic_seen.contains_key(&key) {
            return false;
        }
        let times = self.diagnostic_window.entry(artifact).or_default();
        times.retain(|ts| *ts >= cutoff);
        if times.len() >= MAX_DIAGNOSTIC_FORWARDS_PER_MIN {
            return false;
        }
        self.diagnostic_seen.insert(key, at_ms);
        times.push(at_ms);
        true
    }

    fn subscribe(&mut self, artifact: ArtifactId) -> broadcast::Receiver<ArtifactSignal> {
        self.streams
            .entry(artifact)
            .or_insert_with(|| broadcast::channel(EVENT_CHANNEL_CAPACITY).0)
            .subscribe()
    }

    pub(super) fn owner_is_outdated(&mut self, artifact: ArtifactId, is_outdated: bool) {
        match is_outdated {
            true => self.outdated_owners.insert(artifact),
            false => self.outdated_owners.remove(&artifact),
        };
    }

    fn send(&mut self, artifact: ArtifactId, signal: ArtifactSignal) {
        if let Some(stream) = self.streams.get(&artifact)
            && stream.send(signal).is_err()
        {
            self.streams.remove(&artifact);
        }
    }

    pub(super) fn publish_local_event(&mut self, artifact: ArtifactId, event: ArtifactEvent) {
        let is_deleted = matches!(event, ArtifactEvent::Deleted);
        if is_deleted || matches!(event, ArtifactEvent::VersionUpdated { .. }) {
            self.inspect
                .invalidate_artifact(artifact, "artifact changed");
        }
        self.send(artifact, ArtifactSignal::Local(Box::new(event)));
        if is_deleted {
            self.streams.remove(&artifact);
        }
    }

    pub fn artifact_lock(&mut self, artifact: ArtifactId) -> Arc<Mutex<()>> {
        self.locks.get(artifact)
    }

    pub fn create_lock(&mut self, thread: ThreadId, key: &str) -> Arc<Mutex<()>> {
        self.creates.get((thread, key.to_owned()))
    }

    pub(super) fn publish_reported(
        &mut self,
        artifact: ArtifactId,
        at_ms: u64,
        events: Vec<ArtifactEvent>,
    ) {
        if events
            .iter()
            .any(|event| matches!(event, ArtifactEvent::VersionUpdated { .. }))
        {
            self.inspect
                .invalidate_artifact(artifact, "artifact changed");
        }
        self.send(artifact, ArtifactSignal::Reported { at_ms, events });
    }

    pub(super) fn publish_resnapshot(&mut self, artifact: ArtifactId) {
        self.inspect
            .invalidate_artifact(artifact, "artifact changed");
        self.send(artifact, ArtifactSignal::Resnapshot);
    }

    pub(super) fn cleanup_deleted(&mut self, artifact: ArtifactId) {
        self.inspect.remove_artifact(artifact, "artifact deleted");
        self.outdated_owners.remove(&artifact);
        self.diagnostic_window.remove(&artifact);
        self.diagnostic_seen.retain(|(id, _, _), _| *id != artifact);
    }
}

pub fn routes() -> Routes {
    Routes::default()
        .on(list_http)
        .on(read_http)
        .on(list_versions_http)
        .on(mutate_state_http)
        .on(pin_http)
        .on(manage_http)
        .on(update_frame_http)
        .on(claim_eval_http)
        .on(reply_eval_http)
        .live::<FollowArtifact, _, _, _>(follow_http)
        .live::<InspectArtifact, _, _, _>(inspect_http)
}

const REMOVED_DEVICE: &str = "The device it was on";

pub fn takes_artifacts(view: &View, device: DeviceId) -> Result<()> {
    let index = view.index();
    if !index.state.devices.contains_key(&device) {
        return Err(GatewayError::Offline(REMOVED_DEVICE.into()));
    }
    let name = index.state.device_name(device);
    let is_supported = index
        .workers
        .get(&device)
        .is_some_and(|info| info.artifacts.is_supported);
    if !is_supported {
        let why = format!("{name} needs an update to host artifacts");
        return Err(RpcError::new(RpcErrorKind::TooOld, why).into());
    }
    devices::is_up_to_date(&index.state, device)?;
    match view.has_said_hello(device) {
        true => Ok(()),
        false => Err(GatewayError::Offline(name)),
    }
}

pub fn owners_to_correct(view: &mut View, device: DeviceId) -> Vec<(ArtifactId, ThreadId, u64)> {
    let outdated = view.mine_mut::<State>().outdated_owners.clone();
    let index = view.index();
    let its_own = |artifact: ArtifactId| {
        let summary = index.artifacts.get(&artifact)?;
        let is_here = summary.owner_device == Some(device)
            && store::owner_device_for_thread(index, summary.owner) == Some(device);
        is_here.then_some((artifact, summary.owner, summary.ownership_generation))
    };
    outdated.into_iter().filter_map(its_own).collect()
}

fn save_answer(
    gateway: &Gateway,
    worker: DeviceId,
    summary: ArtifactSummary,
    state: Option<Value>,
) -> Result<Option<ArtifactSummary>> {
    let report = ArtifactReport { summary, state };
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::take_report(step, worker, report)
        })
    })
}

fn was_deleted() -> GatewayError {
    RpcError::new(RpcErrorKind::Gone, "artifact was deleted").into()
}

pub async fn fetch_worker_artifact(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    cmd: WorkerReadArtifactCmd,
) -> Result<(DeviceId, WorkerArtifactData)> {
    let owner_device = gateway.with(|core| -> Result<DeviceId> {
        let view = core.view();
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, cmd.artifact)))??;
        takes_artifacts(&view, owner_device)?;
        Ok(owner_device)
    })?;
    let data = asks(gateway, caller, owner_device, cmd, ANSWERS_WITHIN).await?;
    Ok((owner_device, data))
}

async fn list_http(
    gateway: Gateway,
    _: Caller,
    asked: ListArtifacts,
) -> Result<ListArtifactsReply> {
    let artifacts = gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let items = index.artifacts.values().filter(|item| {
            asked
                .owner
                .is_none_or(|owner| same_artifact_family(index, item.owner, owner))
        });
        filter_summaries(
            items,
            asked.include_archived,
            asked.query.as_deref(),
            asked.limit,
        )
    });
    Ok(ListArtifactsReply { artifacts })
}

async fn list_versions_http(
    gateway: Gateway,
    caller: Caller,
    asked: ListArtifactVersions,
) -> Result<ListArtifactVersionsReply> {
    let owner_device = gateway.with(|core| -> Result<DeviceId> {
        let view = core.view();
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, asked.artifact)))??;
        takes_artifacts(&view, owner_device)?;
        Ok(owner_device)
    })?;
    asks(
        &gateway,
        &caller,
        owner_device,
        WorkerListArtifactVersionsCmd {
            artifact: asked.artifact,
        },
        ANSWERS_WITHIN,
    )
    .await
}

async fn read_http(
    gateway: Gateway,
    caller: Caller,
    asked: ReadArtifact,
) -> Result<ReadArtifactReply> {
    let (_owner_device, data) = fetch_worker_artifact(
        &gateway,
        &caller,
        WorkerReadArtifactCmd {
            artifact: asked.artifact,
            version: asked.version,
            known_state_rev: asked.known_state_rev,
            include_state: true,
            include_checkpoint: asked.version.is_some(),
            blobs: ArtifactBlobSelection::Missing {
                known_hashes: asked.known_hashes,
            },
        },
    )
    .await?;
    let target_version = data.version.version;
    let (indexed, diagnostics) = gateway.with(|core| {
        core.view().read(|db| {
            let indexed = store::load_summary(db, asked.artifact);
            Ok(indexed.and_then(|indexed| {
                let found = store::load_diagnostics(db, asked.artifact, target_version)?;
                Ok((indexed, found))
            }))
        })?
    })?;
    let mut summary = store::with_indexed_owner(&indexed, data.summary);
    summary.has_errors = !diagnostics.is_empty() && target_version == summary.latest_version;
    Ok(ReadArtifactReply {
        summary,
        version: data.version,
        state: data.state,
        checkpoint_state: data.checkpoint_state,
        blobs: data.blobs,
        diagnostics,
    })
}

async fn mutate_state_http(
    gateway: Gateway,
    caller: Caller,
    asked: MutateArtifactState,
) -> Result<StateMutationOutcome> {
    let lock = gateway.with(|core| core.view().mine_mut::<State>().locks.get(asked.artifact));
    let _alone = lock.lock().await;

    let owner_device = gateway.with(|core| -> Result<DeviceId> {
        let view = core.view();
        let (summary, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, asked.artifact)))??;
        if summary.archived_at_ms.is_some() {
            return Err(store::bad("archived artifact state cannot be mutated"));
        }
        takes_artifacts(&view, owner_device)?;
        Ok(owner_device)
    })?;

    let mutated = asks(
        &gateway,
        &caller,
        owner_device,
        WorkerMutateArtifactStateCmd {
            artifact: asked.artifact,
            mutation: asked.mutation,
            caller_thread: None,
            caller_sandboxed: false,
        },
        ANSWERS_WITHIN,
    )
    .await?;

    if let StateMutationOutcome::Applied { state, .. } = &mutated.outcome {
        save_answer(&gateway, owner_device, mutated.summary, Some(state.clone()))?;
    }
    Ok(mutated.outcome)
}

pub(crate) async fn manage_http(
    gateway: Gateway,
    caller: Caller,
    asked: ManageArtifact,
) -> Result<ArtifactSummary> {
    let ManageArtifact { artifact, action } = asked;
    waits_for_its_device(&gateway, artifact).await?;
    manage_inner(&gateway, &caller, artifact, action, None, false, |_| Ok(())).await
}

async fn waits_for_its_device(gateway: &Gateway, artifact: ArtifactId) -> Result<()> {
    let (owner, until) = gateway.with(|core| {
        let mut view = core.view();
        let owner = view
            .read(|db| Ok(store::load_summary_with_device(db, artifact)))??
            .1;
        Result::Ok((owner, view.mine_mut::<State>().devices_return_until))
    })?;
    let left = until.saturating_duration_since(Instant::now());
    let is_away = |view: &View| {
        let is_known = view.index().state.devices.contains_key(&owner);
        is_known && !view.has_said_hello(owner)
    };
    comes_back(gateway, left, is_away).await;
    Ok(())
}

pub async fn move_with_archived(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    artifact: ArtifactId,
    target: ThreadId,
    expected_generation: u64,
) -> Result<ArtifactSummary> {
    manage_inner(
        gateway,
        caller,
        artifact,
        ManageArtifactAction::Move {
            thread: target,
            expected_generation,
        },
        None,
        true,
        |_| Ok(()),
    )
    .await
}

async fn manage_inner(
    gateway: &Gateway,
    caller: impl Into<RequestedBy>,
    artifact: ArtifactId,
    action: ManageArtifactAction,
    actor_thread: Option<ThreadId>,
    allow_archived_move: bool,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<ArtifactSummary> {
    let lock = gateway.with(|core| core.view().mine_mut::<State>().locks.get(artifact));
    let _alone = lock.lock().await;

    if let ManageArtifactAction::Move {
        thread,
        expected_generation,
    } = &action
        && actor_thread.is_none()
    {
        let now = gateway.with(|core| core.view().read(|db| Ok(load_summary(db, artifact))))??;
        let has_moved = now.ownership_generation.checked_sub(1) == Some(*expected_generation);
        if has_moved && now.owner == *thread {
            return Ok(now);
        }
    }

    let (owner_device, actor_sandboxed, move_target) = gateway.with(|core| -> Result<_> {
        let view = core.view();
        authorize(view.index())?;
        let (summary, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, artifact)))??;
        let actor_sandboxed = match actor_thread {
            Some(thread) => view
                .index()
                .threads
                .get(&thread)
                .ok_or_else(|| store::bad("unknown actor thread"))?
                .summary
                .is_sandboxed,
            None => false,
        };
        if actor_sandboxed && !summary.is_sandboxed {
            return Err(store::bad(
                "sandboxed thread cannot modify an untainted artifact",
            ));
        }
        if let ManageArtifactAction::Rename { name, was: Some(was), .. } = &action
            && *was != summary.name
            && *name != summary.name
        {
            return Err(RpcError::new(RpcErrorKind::MovedOn, "it was renamed since").into());
        }
        let mut move_target = None;
        if let ManageArtifactAction::Move { thread, expected_generation } = &action {
                if actor_thread.is_some() {
                    return Err(store::bad(
                        "moving artifacts between threads is only available from the app",
                    ));
                }
                if summary.archived_at_ms.is_some() && !allow_archived_move {
                    return Err(store::bad("archived artifact cannot be moved"));
                }
                if summary.ownership_generation != *expected_generation {
                    return Err(RpcError::new(
                        RpcErrorKind::MovedOn,
                        format!(
                            "artifact was already moved (expected generation {expected_generation}, current is {})",
                            summary.ownership_generation
                        ),
                    )
                    .into());
                }
                if *thread != summary.owner {
                    let _target_device = store::validate_move_target(
                        view.index(),
                        summary.owner,
                        owner_device,
                        *thread,
                    )?;
                }
                let target_space = space_for_owner(view.index(), *thread);
                let target_sandboxed = view
                    .index()
                    .threads
                    .get(thread)
                    .is_some_and(|t| t.summary.is_sandboxed);
                move_target = Some(MoveArtifactTarget {
                    owner: *thread,
                    space: target_space,
                    target_sandboxed,
                    allow_archived: allow_archived_move,
                });
        }
        takes_artifacts(&view, owner_device)?;
        Ok((owner_device, actor_sandboxed, move_target))
    })?;

    let new_owner = move_target.map(|target| target.owner);
    let managed = asks(
        gateway,
        caller,
        owner_device,
        WorkerManageArtifactCmd {
            artifact,
            action,
            actor_thread,
            actor_sandboxed,
            move_target,
        },
        ANSWERS_WITHIN,
    )
    .await?;

    let saved = save_answer(
        gateway,
        owner_device,
        managed.summary,
        managed.restored_state,
    )?
    .ok_or_else(was_deleted)?;
    if new_owner.is_some_and(|owner| owner != saved.owner) {
        return Err(store::bad("target thread does not exist"));
    }
    Ok(saved)
}

async fn pin_http(gateway: Gateway, caller: Caller, asked: PinArtifact) -> Result<()> {
    if !asked.pinned {
        return set(gateway, caller, asked).await;
    }
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let summary = store::load_summary(step.tx(), asked.artifact)?;
            if summary.archived_at_ms.is_some() {
                return Err(RpcError::from("archived artifacts cannot be pinned").into());
            }
            step.set(&asked)
        })
    })
}

async fn subscribe_and_fetch_snapshot(
    gateway: &Gateway,
    caller: &Caller,
    artifact: ArtifactId,
) -> Result<(broadcast::Receiver<ArtifactSignal>, u64, ArtifactEvent)> {
    let (rx, owner_device) = gateway.with(|core| -> Result<_> {
        let mut view = core.view();
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, artifact)))??;
        takes_artifacts(&view, owner_device)?;
        let rx = view.mine_mut::<State>().subscribe(artifact);
        Ok((rx, owner_device))
    })?;

    let data = asks(
        gateway,
        caller,
        owner_device,
        WorkerReadArtifactCmd {
            artifact,
            version: None,
            known_state_rev: None,
            include_state: true,
            include_checkpoint: false,
            blobs: ArtifactBlobSelection::None,
        },
        ANSWERS_WITHIN,
    )
    .await?;

    let (indexed, diagnostics) = gateway.with(|core| {
        core.view().read(|db| {
            let indexed = store::load_summary(db, artifact);
            Ok(indexed.and_then(|indexed| {
                let found = store::load_diagnostics(db, artifact, data.summary.latest_version)?;
                Ok((indexed, found))
            }))
        })?
    })?;
    let mut summary = store::with_indexed_owner(&indexed, data.summary);
    summary.has_errors = !diagnostics.is_empty();
    let as_of_ms = summary.updated_at_ms;
    let snapshot = ArtifactEvent::Snapshot {
        summary,
        state: data.state.unwrap_or_else(|| json!({})),
        diagnostics,
    };
    Ok((rx, as_of_ms, snapshot))
}

async fn follow_http(
    gateway: Gateway,
    caller: Caller,
    asked: FollowArtifact,
    listener: Listener<ArtifactEvent>,
) -> Result<Goes> {
    let (mut rx, mut as_of_ms, snapshot) =
        subscribe_and_fetch_snapshot(&gateway, &caller, asked.artifact).await?;
    Ok(Box::pin(async move {
        if !listener.hears(&snapshot).await {
            return;
        }
        loop {
            let received = tokio::select! {
                biased;
                () = listener.leaves() => return,
                signal = rx.recv() => signal,
            };
            let events = match received {
                Ok(ArtifactSignal::Local(event)) => vec![*event],
                Ok(ArtifactSignal::Reported { at_ms, events }) if at_ms > as_of_ms => {
                    as_of_ms = at_ms;
                    events
                }
                Ok(ArtifactSignal::Reported { .. }) => continue,
                Ok(ArtifactSignal::Resnapshot) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    let again = subscribe_and_fetch_snapshot(&gateway, &caller, asked.artifact);
                    let Ok((next_rx, next_as_of_ms, snapshot)) = again.await else {
                        return;
                    };
                    (rx, as_of_ms) = (next_rx, next_as_of_ms);
                    vec![snapshot]
                }
                Err(broadcast::error::RecvError::Closed) => return,
            };
            for event in events {
                let is_deleted = matches!(event, ArtifactEvent::Deleted);
                if !listener.hears(&event).await || is_deleted {
                    return;
                }
            }
        }
    }))
}

fn validate_frame_id(raw: &str) -> Result<()> {
    if raw.is_empty()
        || raw.len() > 128
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(RpcError::from("invalid frame_id").into());
    }
    Ok(())
}

struct FrameDropGuard {
    gateway: Gateway,
    artifact: ArtifactId,
    frame_id: String,
    conn_gen: u64,
}

impl Drop for FrameDropGuard {
    fn drop(&mut self) {
        self.gateway.with(|core| {
            core.view().mine_mut::<State>().inspect.unregister(
                self.artifact,
                &self.frame_id,
                self.conn_gen,
            );
        });
    }
}

async fn inspect_http(
    gateway: Gateway,
    caller: Caller,
    asked: InspectArtifact,
    listener: Listener<ArtifactInspectEvent>,
) -> Result<Goes> {
    validate_frame_id(&asked.frame_id)?;
    let device = caller.device();
    let (conn_gen, mut rx) = gateway.with(|core| -> Result<_> {
        let mut view = core.view();
        view.read(|db| Ok(store::load_summary(db, asked.artifact)))??;
        let device_name = view
            .index()
            .state
            .devices
            .get(&device)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "device".to_owned());
        view.mine_mut::<State>()
            .inspect
            .register(inspect::RegisterFrame {
                artifact: asked.artifact,
                frame_id: asked.frame_id.clone(),
                device,
                device_name,
                version: asked.version,
                visible: asked.visible,
                thread: asked.thread,
                eval_allowed: asked.eval_allowed,
                seq: asked.seq,
                now_ms: now_ms(),
            })
            .map_err(|msg| RpcError::from(msg).into())
    })?;
    let guard = FrameDropGuard {
        gateway,
        artifact: asked.artifact,
        frame_id: asked.frame_id,
        conn_gen,
    };
    Ok(Box::pin(async move {
        let _guard = guard;
        loop {
            let received = tokio::select! {
                biased;
                () = listener.leaves() => return,
                event = rx.recv() => event,
            };
            match received {
                Some(event) => {
                    if !listener.hears(&event).await {
                        return;
                    }
                }
                None => return,
            }
        }
    }))
}

async fn update_frame_http(
    gateway: Gateway,
    caller: Caller,
    asked: UpdateArtifactFrame,
) -> Result<()> {
    validate_frame_id(&asked.frame_id)?;
    let device = caller.device();
    gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .update(device, &asked, now_ms())
            .map_err(|msg| RpcError::from(msg).into())
    })
}

async fn claim_eval_http(
    gateway: Gateway,
    caller: Caller,
    asked: ClaimArtifactEval,
) -> Result<ClaimArtifactEvalReply> {
    validate_frame_id(&asked.frame_id)?;
    let device = caller.device();
    gateway.with(|core| {
        let mut view = core.view();
        let (summary, sandbox_tainted, _) =
            view.read(|db| Ok(store::load_routing_meta(db, asked.artifact)))??;
        view.mine_mut::<State>()
            .inspect
            .claim(
                device,
                &asked,
                summary.latest_version,
                sandbox_tainted,
                now_ms(),
            )
            .map_err(|msg| RpcError::from(msg).into())
    })
}

async fn reply_eval_http(gateway: Gateway, caller: Caller, asked: ReplyArtifactEval) -> Result<()> {
    validate_frame_id(&asked.frame_id)?;
    let device = caller.device();
    gateway.with(|core| {
        core.view()
            .mine_mut::<State>()
            .inspect
            .reply(device, asked)
            .map_err(|msg| RpcError::from(msg).into())
    })
}

pub async fn eval_for_worker(
    gateway: &Gateway,
    req: &WorkerEvalArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<EvalArtifactOutcome> {
    if req.script.trim().is_empty() && !req.screenshot {
        return Err(RpcError::from("either script or screenshot: true is required").into());
    }
    if req.script.len() > MAX_EVAL_SCRIPT_BYTES {
        return Err(RpcError::from(format!(
            "script exceeds maximum size of {MAX_EVAL_SCRIPT_BYTES} bytes"
        ))
        .into());
    }
    if let Some(frame_id) = req.frame_id.as_deref() {
        validate_frame_id(frame_id)?;
    }
    let timeout_ms = req
        .timeout_ms
        .unwrap_or(DEFAULT_EVAL_TIMEOUT_MS)
        .clamp(500, MAX_EVAL_TIMEOUT_MS);
    let reserved = gateway.with(|core| -> Result<_> {
        let mut view = core.view();
        authorize(view.index())?;
        let (summary, sandbox_tainted, _) =
            view.read(|db| Ok(store::load_routing_meta(db, req.artifact)))??;
        let caller_thread = view.index().threads.get(&req.thread);
        let thread_sandboxed = caller_thread.is_some_and(|t| t.summary.is_sandboxed);
        if sandbox_tainted && !thread_sandboxed {
            return Err(RpcError::from(
                "cannot inspect a sandbox-tainted artifact from an unsandboxed thread",
            )
            .into());
        }
        if !sandbox_tainted && thread_sandboxed {
            return Err(RpcError::from(
                "cannot inspect an untainted artifact from a sandboxed thread",
            )
            .into());
        }
        let agent_name = caller_thread.and_then(|t| {
            view.index()
                .state
                .profiles
                .get(&t.summary.profile)
                .map(|p| p.name.clone())
        });
        let now = now_ms();
        let deadline_ms = now.saturating_add(timeout_ms);
        Ok(view
            .mine_mut::<State>()
            .inspect
            .reserve(inspect::ReserveEval {
                artifact: req.artifact,
                caller_thread: req.thread,
                caller_sandboxed: thread_sandboxed,
                requested_frame: req.frame_id.as_deref(),
                current_version: summary.latest_version,
                script: req.script.clone(),
                screenshot: req.screenshot,
                agent_name,
                now_ms: now,
                deadline_ms,
            }))
    })?;
    let (frame_id, eval_id, rx) = match reserved {
        Ok(pair) => pair,
        Err(outcome) => return Ok(*outcome),
    };
    match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(_)) => Ok(EvalArtifactOutcome::Indeterminate {
            frame_id,
            reason: "live frame disconnected during evaluation".to_owned(),
        }),
        Err(_) => Ok(gateway.with(|core| {
            core.view()
                .mine_mut::<State>()
                .inspect
                .timeout(req.artifact, &frame_id, &eval_id)
        })),
    }
}

pub async fn edit_for_worker(
    gateway: &Gateway,
    caller_worker: DeviceId,
    req: &EditArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<EditArtifactReply> {
    let _by = gateway.admits_worker(caller_worker)?;
    let lock = gateway.with(|core| core.view().mine_mut::<State>().locks.get(req.artifact));
    let _alone = lock.lock().await;

    let (owner_device, caller_sandboxed) = gateway.with(|core| -> Result<_> {
        let view = core.view();
        authorize(view.index())?;
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, req.artifact)))??;
        takes_artifacts(&view, owner_device)?;
        let caller_sandboxed = view
            .index()
            .threads
            .get(&req.thread)
            .is_some_and(|t| t.summary.is_sandboxed);
        Ok((owner_device, caller_sandboxed))
    })?;

    let edited = asks(
        gateway,
        caller_worker,
        owner_device,
        WorkerEditArtifactCmd {
            caller_sandboxed,
            request: Box::new(req.clone()),
        },
        ANSWERS_WITHIN,
    )
    .await?;

    let saved = save_answer(gateway, owner_device, edited.reply.summary, edited.state)?;
    Ok(EditArtifactReply {
        summary: saved.ok_or_else(was_deleted)?,
        files: edited.reply.files,
    })
}

pub async fn read_for_worker(
    gateway: &Gateway,
    caller_worker: DeviceId,
    req: &WorkerReadArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<WorkerReadArtifactReply> {
    let _by = gateway.admits_worker(caller_worker)?;
    let owner_device = gateway.with(|core| -> Result<DeviceId> {
        let view = core.view();
        authorize(view.index())?;
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, req.artifact)))??;
        takes_artifacts(&view, owner_device)?;
        Ok(owner_device)
    })?;

    let data = asks(
        gateway,
        caller_worker,
        owner_device,
        WorkerReadArtifactCmd {
            artifact: req.artifact,
            version: req.version,
            known_state_rev: None,
            include_state: req.include_state,
            include_checkpoint: false,
            blobs: if req.include_files.is_empty() {
                ArtifactBlobSelection::None
            } else {
                ArtifactBlobSelection::Paths {
                    paths: req.include_files.clone(),
                }
            },
        },
        ANSWERS_WITHIN,
    )
    .await?;

    let mut files = BTreeMap::new();
    for wanted in &req.include_files {
        let clean = validate_rel_path(wanted).map_err(RpcError::from)?;
        if let Some(meta) = data.version.files.get(&clean)
            && let Some(raw) = data.blobs.get(&meta.hash)
        {
            files.insert(clean, raw.clone());
        }
    }
    let (indexed, diagnostics) = gateway.with(|core| {
        core.view().read(|db| {
            let indexed = store::load_summary(db, req.artifact);
            Ok(indexed.and_then(|indexed| {
                let found = match req.include_diagnostics {
                    true => store::load_diagnostics(db, req.artifact, data.version.version)?,
                    false => vec![],
                };
                Ok((indexed, found))
            }))
        })?
    })?;
    let mut summary = store::with_indexed_owner(&indexed, data.summary);
    summary.has_errors = !diagnostics.is_empty() && data.version.version == summary.latest_version;
    Ok(WorkerReadArtifactReply {
        summary,
        version: data.version,
        files,
        state: data.state,
        diagnostics,
    })
}

pub async fn mutate_state_for_worker(
    gateway: &Gateway,
    caller_worker: DeviceId,
    req: &WorkerMutateArtifactStateRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<StateMutationOutcome> {
    let _by = gateway.admits_worker(caller_worker)?;
    let lock = gateway.with(|core| core.view().mine_mut::<State>().locks.get(req.artifact));
    let _alone = lock.lock().await;

    let (owner_device, caller_sandboxed) = gateway.with(|core| -> Result<_> {
        let view = core.view();
        authorize(view.index())?;
        let (_, owner_device) =
            view.read(|db| Ok(store::load_summary_with_device(db, req.artifact)))??;
        takes_artifacts(&view, owner_device)?;
        let caller_sandboxed = view
            .index()
            .threads
            .get(&req.thread)
            .is_some_and(|t| t.summary.is_sandboxed);
        Ok((owner_device, caller_sandboxed))
    })?;

    let mutated = asks(
        gateway,
        caller_worker,
        owner_device,
        WorkerMutateArtifactStateCmd {
            artifact: req.artifact,
            mutation: req.mutation.clone(),
            caller_thread: Some(req.thread),
            caller_sandboxed,
        },
        ANSWERS_WITHIN,
    )
    .await?;

    if let StateMutationOutcome::Applied { state, .. } = &mutated.outcome {
        save_answer(gateway, owner_device, mutated.summary, Some(state.clone()))?;
    }
    Ok(mutated.outcome)
}

pub fn list_for_worker(
    gateway: &Gateway,
    req: &WorkerListArtifactsRequest,
    authorize: impl FnOnce(&Index) -> Result<BTreeSet<ArtifactId>>,
) -> Result<Vec<ArtifactSummary>> {
    gateway.with(|core| {
        let view = core.view();
        let allowed_ids = authorize(view.index())?;
        let scoped = view
            .index()
            .artifacts
            .values()
            .filter(|item| allowed_ids.contains(&item.id));
        Ok(filter_summaries(
            scoped,
            req.include_archived,
            req.query.as_deref(),
            req.limit,
        ))
    })
}

pub async fn manage_for_worker(
    gateway: &Gateway,
    caller_worker: DeviceId,
    req: &WorkerManageArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<ArtifactSummary> {
    let _by = gateway.admits_worker(caller_worker)?;
    manage_inner(
        gateway,
        caller_worker,
        req.artifact,
        req.action.clone(),
        Some(req.thread),
        false,
        authorize,
    )
    .await
}

fn filter_summaries<'a>(
    items: impl Iterator<Item = &'a ArtifactSummary>,
    include_archived: bool,
    query: Option<&str>,
    limit: Option<usize>,
) -> Vec<ArtifactSummary> {
    let needle = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);
    let mut out: Vec<ArtifactSummary> = items
        .filter(|item| include_archived || item.archived_at_ms.is_none())
        .filter(|item| {
            needle
                .as_ref()
                .is_none_or(|q| item.name.to_ascii_lowercase().contains(q))
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms).then(a.id.cmp(&b.id)));
    out.truncate(limit.unwrap_or(DEFAULT_LIST_LIMIT));
    out
}
