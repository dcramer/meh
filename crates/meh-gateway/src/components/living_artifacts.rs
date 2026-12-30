mod blobs;
mod store;
#[cfg(test)]
mod tests;

pub use blobs::BlobStore;
pub use store::{
    SANDBOX_AND_EDITOR, TABLES, all, delete_for_space, delete_for_thread, fit, load_routing_meta,
    pack_transfer_blobs, report_diagnostic,
};

use crate::{
    Gateway, Keep, Result, While,
    base::{GatewayStorage, Tx},
    shared::{
        access::Caller,
        api::{Goes, Listener, Routes},
        settings::set,
    },
};
use meh_link::{
    api::{
        Index,
        endpoint::File,
        living_artifacts::{
            CreateLivingArtifactReply, CreateLivingArtifactRequest, DeleteLivingArtifact,
            EditLivingArtifactReply, EditLivingArtifactRequest, FollowLivingArtifact,
            ListLivingArtifacts, ListLivingArtifactsReply, LivingArtifactEvent,
            ManageLivingArtifact, MutateLivingArtifactState, PinLivingArtifact, ReadLivingArtifact,
            ReadLivingArtifactBlob, ReadLivingArtifactReply, WorkerListLivingArtifactsRequest,
            WorkerManageLivingArtifactRequest, WorkerMutateLivingArtifactStateRequest,
            WorkerReadLivingArtifactReply, WorkerReadLivingArtifactRequest,
        },
    },
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    id::LivingArtifactId,
    living_artifact::{
        LivingArtifactScope, LivingArtifactSummary, StateMutationOutcome, validate_rel_path,
    },
};
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::broadcast;

const EVENT_CHANNEL_CAPACITY: usize = 64;
const DEFAULT_LIST_LIMIT: usize = 100;
const DIAGNOSTIC_DEDUP_WINDOW_MS: u64 = 60_000;
const MAX_DIAGNOSTIC_FORWARDS_PER_MIN: usize = 5;

pub struct State {
    blobs: BlobStore,
    channels: BTreeMap<LivingArtifactId, broadcast::Sender<LivingArtifactEvent>>,
    diagnostic_seen: BTreeMap<(LivingArtifactId, u64, String), u64>,
    diagnostic_window: BTreeMap<LivingArtifactId, Vec<u64>>,
}

impl State {
    pub fn load(tx: &Tx, storage: &GatewayStorage) -> Result<Self> {
        let blobs = BlobStore::new(storage.artifacts());
        store::unpack_transfer_blobs(tx, &blobs)?;
        Ok(Self {
            blobs,
            channels: BTreeMap::new(),
            diagnostic_seen: BTreeMap::new(),
            diagnostic_window: BTreeMap::new(),
        })
    }

    pub fn should_forward_diagnostic(
        &mut self,
        artifact: LivingArtifactId,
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

    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    pub fn subscribe(
        &mut self,
        artifact: LivingArtifactId,
    ) -> broadcast::Receiver<LivingArtifactEvent> {
        self.channels
            .entry(artifact)
            .or_insert_with(|| broadcast::channel(EVENT_CHANNEL_CAPACITY).0)
            .subscribe()
    }

    pub(super) fn publish_event(&mut self, artifact: LivingArtifactId, event: LivingArtifactEvent) {
        if let Some(tx) = self.channels.get(&artifact) {
            let _ = tx.send(event.clone());
            if matches!(event, LivingArtifactEvent::Deleted) || tx.receiver_count() == 0 {
                self.channels.remove(&artifact);
            }
        }
    }
}

pub fn routes() -> Routes {
    Routes::default()
        .on(list_http)
        .on(read_http)
        .file(read_blob_http)
        .on(mutate_state_http)
        .on(set::<PinLivingArtifact>)
        .on(manage_http)
        .on(delete_http)
        .live::<FollowLivingArtifact, _, _, _>(follow_http)
}

async fn list_http(
    gateway: Gateway,
    _: Caller,
    asked: ListLivingArtifacts,
) -> Result<ListLivingArtifactsReply> {
    let scope = asked.resolved_scope().map_err(RpcError::from)?;
    let artifacts = gateway.with(|core| {
        let view = core.view();
        filter_summaries(
            view.index().living_artifacts.values(),
            scope,
            asked.include_archived,
            asked.query.as_deref(),
            asked.limit,
        )
    });
    Ok(ListLivingArtifactsReply { artifacts })
}

async fn read_http(
    gateway: Gateway,
    _: Caller,
    asked: ReadLivingArtifact,
) -> Result<ReadLivingArtifactReply> {
    gateway.with(|core| {
        let view = core.view();
        let blobs = view.mine::<State>().blobs().clone();
        view.read(|db| {
            Ok(store::read_for_client(
                db,
                &blobs,
                asked.artifact,
                asked.version,
                asked.known_state_rev,
                &asked.known_hashes,
            ))
        })?
    })
}

async fn read_blob_http(
    gateway: Gateway,
    _: Caller,
    asked: ReadLivingArtifactBlob,
) -> Result<File> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let raw = blobs
        .get(&asked.hash)?
        .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "living artifact blob not found"))?;
    Ok(File {
        mime: "application/octet-stream".to_owned(),
        bytes: Bytes(raw),
    })
}

async fn mutate_state_http(
    gateway: Gateway,
    _: Caller,
    asked: MutateLivingArtifactState,
) -> Result<StateMutationOutcome> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::mutate_state(step, asked.artifact, &asked.mutation, None)
        })
    })
}

async fn manage_http(
    gateway: Gateway,
    _: Caller,
    asked: ManageLivingArtifact,
) -> Result<LivingArtifactSummary> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let _gc = blobs.hold_gc();
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::manage(step, &blobs, asked.artifact, &asked.action, None)
        })
    })
}

async fn delete_http(gateway: Gateway, _: Caller, asked: DeleteLivingArtifact) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::delete(step, asked.artifact)?;
            step.edit(|state| {
                state.artifacts_pinned.remove(&asked.artifact);
                Ok(())
            })
        })
    })
}

fn snapshot_and_subscribe(
    gateway: &Gateway,
    artifact: LivingArtifactId,
) -> Result<(
    broadcast::Receiver<LivingArtifactEvent>,
    LivingArtifactEvent,
)> {
    gateway.with(|core| -> Result<_> {
        let snapshot = core.view().read(
            |db| -> crate::base::db::Stored<Result<LivingArtifactEvent>> {
                Ok((|| -> Result<LivingArtifactEvent> {
                    let summary = store::load_summary(db, artifact)?;
                    let (_, _, state) = store::load_state(db, artifact)?;
                    let diagnostics =
                        store::load_diagnostics(db, artifact, summary.latest_version)?;
                    Ok(LivingArtifactEvent::Snapshot {
                        summary,
                        state,
                        diagnostics,
                    })
                })())
            },
        )??;
        let rx = core.view().mine_mut::<State>().subscribe(artifact);
        Ok((rx, snapshot))
    })
}

async fn follow_http(
    gateway: Gateway,
    _: Caller,
    asked: FollowLivingArtifact,
    listener: Listener<LivingArtifactEvent>,
) -> Result<Goes> {
    let (mut rx, snapshot) = snapshot_and_subscribe(&gateway, asked.artifact)?;
    Ok(Box::pin(async move {
        if !listener.hears(&snapshot).await {
            return;
        }
        loop {
            let received = tokio::select! {
                biased;
                () = listener.leaves() => return,
                event = rx.recv() => event,
            };
            match received {
                Ok(event) => {
                    let deleted = matches!(event, LivingArtifactEvent::Deleted);
                    if !listener.hears(&event).await || deleted {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    match snapshot_and_subscribe(&gateway, asked.artifact) {
                        Ok((next_rx, snap)) => {
                            rx = next_rx;
                            if !listener.hears(&snap).await {
                                return;
                            }
                        }
                        Err(_) => return,
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }))
}

pub fn create_for_worker(
    gateway: &Gateway,
    req: &CreateLivingArtifactRequest,
    authorize: impl Fn(&Index) -> Result<()>,
) -> Result<CreateLivingArtifactReply> {
    let blobs = gateway.with(|core| -> Result<BlobStore> {
        authorize(core.view().index())?;
        Ok(core.view().mine::<State>().blobs().clone())
    })?;
    let _gc = blobs.hold_gc();
    let prepared = store::prepare_create(&blobs, req)?;
    gateway.with(|core| {
        authorize(core.view().index())?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::create(step, req, prepared)
        })
    })
}

pub fn edit_for_worker(
    gateway: &Gateway,
    req: &EditLivingArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<EditLivingArtifactReply> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let _gc = blobs.hold_gc();
    gateway.with(|core| {
        authorize(core.view().index())?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::edit(step, &blobs, req)
        })
    })
}

pub fn read_for_worker(
    gateway: &Gateway,
    req: &WorkerReadLivingArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<WorkerReadLivingArtifactReply> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let _gc = blobs.hold_gc();
    gateway.with(|core| {
        authorize(core.view().index())?;
        core.view().read(|db| {
            Ok((|| -> Result<WorkerReadLivingArtifactReply> {
                let summary = store::load_summary(db, req.artifact)?;
                let target_ver = req.version.unwrap_or(summary.latest_version);
                let version = store::load_version(db, req.artifact, target_ver)?;
                let mut files = BTreeMap::new();
                for wanted in &req.include_files {
                    let clean = validate_rel_path(wanted).map_err(RpcError::from)?;
                    if let Some(meta) = version.files.get(&clean) {
                        let raw = blobs.get(&meta.hash)?.ok_or_else(|| {
                            RpcError::from(format!("living artifact blob missing for {clean}"))
                        })?;
                        files.insert(clean, Bytes(raw));
                    }
                }
                let state = if req.include_state {
                    Some(store::load_state(db, req.artifact)?.2)
                } else {
                    None
                };
                let diagnostics = if req.include_diagnostics {
                    store::load_diagnostics(db, req.artifact, target_ver)?
                } else {
                    vec![]
                };
                Ok(WorkerReadLivingArtifactReply {
                    summary,
                    version,
                    files,
                    state,
                    diagnostics,
                })
            })())
        })?
    })
}

pub fn mutate_state_for_worker(
    gateway: &Gateway,
    req: &WorkerMutateLivingArtifactStateRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<StateMutationOutcome> {
    gateway.with(|core| {
        authorize(core.view().index())?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::mutate_state(step, req.artifact, &req.mutation, Some(req.thread))
        })
    })
}

pub fn list_for_worker(
    gateway: &Gateway,
    req: &WorkerListLivingArtifactsRequest,
    authorize: impl FnOnce(&Index) -> Result<BTreeSet<LivingArtifactScope>>,
) -> Result<Vec<LivingArtifactSummary>> {
    gateway.with(|core| {
        let view = core.view();
        let allowed_scopes = authorize(view.index())?;
        let scoped = view
            .index()
            .living_artifacts
            .values()
            .filter(|item| allowed_scopes.contains(&item.scope));
        Ok(filter_summaries(
            scoped,
            req.scope,
            req.include_archived,
            req.query.as_deref(),
            req.limit,
        ))
    })
}

pub fn manage_for_worker(
    gateway: &Gateway,
    req: &WorkerManageLivingArtifactRequest,
    authorize: impl FnOnce(&Index) -> Result<()>,
) -> Result<LivingArtifactSummary> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let _gc = blobs.hold_gc();
    gateway.with(|core| {
        authorize(core.view().index())?;
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            store::manage(step, &blobs, req.artifact, &req.action, Some(req.thread))
        })
    })
}

pub fn gc_blobs(gateway: &Gateway) -> Result<usize> {
    let blobs = gateway.with(|core| core.view().mine::<State>().blobs().clone());
    let guard = blobs.lock_gc();
    let referenced = gateway.with(|core| core.view().read(store::referenced_blobs))?;
    Ok(blobs.gc_locked(&guard, &referenced)?)
}

fn filter_summaries<'a>(
    items: impl Iterator<Item = &'a LivingArtifactSummary>,
    scope: Option<LivingArtifactScope>,
    include_archived: bool,
    query: Option<&str>,
    limit: Option<usize>,
) -> Vec<LivingArtifactSummary> {
    let needle = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);
    let mut out: Vec<LivingArtifactSummary> = items
        .filter(|item| scope.is_none_or(|s| item.scope == s))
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
