pub mod snapshot;

use crate::{
    Core, Gateway, GatewayError, Keep, Result, View, While,
    base::work::{Did, Next},
    components::{artifacts, threads},
    now_ms,
    shared::{
        access::{Caller, RequestedBy},
        api::{Reached, Routes},
    },
    workflows::threads::sending,
};
use meh_link::{
    api::{
        artifacts::{
            ArtifactEvent, DeleteArtifact, ReportArtifactDiagnostic, SendArtifactMessage,
            WorkerArtifactChange, WorkerArtifactEvent,
        },
        background_jobs::JobKind,
        gateway_rpc,
        worker_commands::DeleteArtifact as WorkerDeleteArtifactCmd,
    },
    rpc::RpcError,
};
use meh_proto::{
    artifact::{ArtifactMessageOrigin, MAX_ARTIFACT_MESSAGE_BYTES},
    content::Block,
    id::{ArtifactId, DeviceId},
};
use std::time::Duration;

const DELETES_WITHIN: Duration = Duration::from_secs(2 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(delete_http)
        .on(report_diagnostic_http)
        .on(send_message_http)
}

pub(crate) async fn delete_http(gateway: Gateway, _: Caller, asked: DeleteArtifact) -> Result<()> {
    let lock = gateway.with(|core| {
        core.view()
            .mine_mut::<artifacts::State>()
            .artifact_lock(asked.artifact)
    });
    let _alone = lock.lock().await;
    let owner_device = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            artifacts::delete(step, asked.artifact)
        })
    })?;
    if let Some(owner) = owner_device {
        gateway.with(|core| reconcile_device(&mut core.view(), owner));
    }
    Ok(())
}

pub fn reconcile_device(view: &mut View, owner: DeviceId) {
    threads::schedule_device_job_after_hello(view, JobKind::ArtifactDeletions, owner, reconcile);
}

fn is_deleted(core: &mut Core, owner: DeviceId, artifact: ArtifactId) -> Result<()> {
    core.save(
        While::ItMoves,
        Keep::ForSure,
        |step| match artifacts::deletions_on(step.tx(), owner)?.contains(&artifact) {
            true => artifacts::finish_deletion(step, artifact),
            false => Ok(()),
        },
    )
}

async fn reconcile(gateway: Gateway, owner: DeviceId) -> Did {
    let due = gateway.with(|core| core.view().read(|db| artifacts::deletions_on(db, owner)))?;
    let mut last_error = None;
    for artifact in due {
        let lock = gateway.with(|core| {
            core.view()
                .mine_mut::<artifacts::State>()
                .artifact_lock(artifact)
        });
        let _alone = lock.lock().await;
        let is_due =
            gateway.with(|core| core.view().read(|db| artifacts::deletions_on(db, owner)))?;
        if !is_due.contains(&artifact) {
            continue;
        }
        let supported = gateway.with(|core| {
            core.view()
                .index()
                .workers
                .get(&owner)
                .is_some_and(|w| w.artifacts.is_supported)
        });
        if !supported {
            return Ok(Next::Never);
        }
        let command = WorkerDeleteArtifactCmd { artifact }.into();
        let what = gateway_rpc::Worker { command }.into();
        match gateway.reaches(None, owner, what, DELETES_WITHIN).await {
            Reached::Not | Reached::Lost => return Ok(Next::Never),
            Reached::Answered(Ok(_)) => gateway.with(|core| is_deleted(core, owner, artifact))?,
            Reached::Answered(Err(error)) => last_error = Some(error),
        }
    }
    let outdated = gateway.with(|core| artifacts::owners_to_correct(core.view().index(), owner));
    for (artifact, thread, generation) in outdated {
        if !gateway.with(|core| core.view().has_said_hello(owner)) {
            return Ok(Next::Never);
        }
        let by = RequestedBy(None);
        let moved = artifacts::move_with_archived(&gateway, by, artifact, thread, generation);
        last_error = moved.await.err().or(last_error);
    }
    last_error.map_or(Ok(Next::Never), |error: GatewayError| Err(error.into()))
}

pub fn handle_worker_event(
    core: &mut Core,
    worker: DeviceId,
    event: WorkerArtifactEvent,
) -> Result<()> {
    let artifact = event.artifact;
    core.save(While::ItMoves, Keep::ForSure, |step| {
        let Ok((current, owner_device)) = artifacts::load_summary_with_device(step.tx(), artifact)
        else {
            return Ok(());
        };
        if owner_device != worker || event.ownership_generation < current.ownership_generation {
            return Ok(());
        }
        match event.change {
            WorkerArtifactChange::Deleted => {
                let _ = artifacts::delete(step, artifact);
                let _ = artifacts::finish_deletion(step, artifact);
            }
            WorkerArtifactChange::Created { summary }
            | WorkerArtifactChange::MetadataUpdated { summary } => {
                let Some(saved) = artifacts::update_existing_index(step, &summary, worker, None)?
                else {
                    return Ok(());
                };
                let own_gen = saved.ownership_generation;
                step.change(move |st: &mut artifacts::State| {
                    st.publish_sequenced(
                        artifact,
                        worker,
                        own_gen,
                        event.worker_generation,
                        event.seq,
                        vec![ArtifactEvent::VersionUpdated { summary: saved }],
                    );
                });
            }
            WorkerArtifactChange::VersionUpdated { summary, state } => {
                let Some(saved) = artifacts::update_existing_index(step, &summary, worker, None)?
                else {
                    return Ok(());
                };
                let own_gen = saved.ownership_generation;
                let mut out = vec![ArtifactEvent::VersionUpdated {
                    summary: saved.clone(),
                }];
                if let Some(state_val) = state {
                    out.push(ArtifactEvent::StateUpdated {
                        state_rev: saved.state_rev,
                        state_schema_version: saved.state_schema_version,
                        state: state_val,
                    });
                }
                step.change(move |st: &mut artifacts::State| {
                    st.publish_sequenced(
                        artifact,
                        worker,
                        own_gen,
                        event.worker_generation,
                        event.seq,
                        out,
                    );
                });
            }
            WorkerArtifactChange::StateUpdated { summary, state } => {
                let Some(saved) = artifacts::update_existing_index(step, &summary, worker, None)?
                else {
                    return Ok(());
                };
                let own_gen = saved.ownership_generation;
                let state_rev = saved.state_rev;
                let state_schema_version = saved.state_schema_version;
                step.change(move |st: &mut artifacts::State| {
                    st.publish_sequenced(
                        artifact,
                        worker,
                        own_gen,
                        event.worker_generation,
                        event.seq,
                        vec![ArtifactEvent::StateUpdated {
                            state_rev,
                            state_schema_version,
                            state,
                        }],
                    );
                });
            }
        }
        Ok(())
    })
}

async fn report_diagnostic_http(
    gateway: Gateway,
    _: Caller,
    asked: ReportArtifactDiagnostic,
) -> Result<()> {
    let forwarded = gateway.with(|core| -> Result<_> {
        let recorded = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            artifacts::report_diagnostic(
                step,
                asked.artifact,
                asked.version,
                &asked.message,
                asked.source.clone(),
                asked.line,
            )
        })?;
        let Some(recorded) = recorded else {
            return Ok(None);
        };
        let Some(thread) = recorded.target_thread else {
            return Ok(None);
        };
        let summary = recorded.summary;
        let diagnostic = recorded.diagnostic;
        let sandbox_tainted = recorded.sandbox_tainted;
        let mut view = core.view();
        let allow = view
            .mine_mut::<artifacts::State>()
            .should_forward_diagnostic(
                summary.id,
                diagnostic.version,
                &diagnostic.message,
                now_ms(),
            );
        if !allow {
            return Ok(None);
        }
        let Some(listed) = view.index().threads.get(&thread) else {
            return Ok(None);
        };
        if listed.summary.archived.is_some() {
            return Ok(None);
        }
        if sandbox_tainted && !listed.summary.is_sandboxed {
            return Ok(None);
        }
        let worker = listed.worker;
        let supported = view
            .index()
            .workers
            .get(&worker)
            .is_some_and(|w| w.threads.knows_artifact_diagnostics);
        if !supported {
            return Ok(None);
        }
        Ok(Some((
            worker,
            gateway_rpc::SurfaceArtifactDiagnostic {
                thread,
                artifact: summary.id,
                name: summary.name,
                version: diagnostic.version,
                diagnostic,
            },
        )))
    })?;

    if let Some((worker, rpc)) = forwarded {
        let told = gateway.ask_device(None, worker, None, rpc.into(), Duration::from_secs(5));
        let _ = told.await;
    }
    Ok(())
}

async fn send_message_http(gateway: Gateway, _: Caller, asked: SendArtifactMessage) -> Result<()> {
    if asked.text.trim().is_empty() {
        return Err(RpcError::from("artifact message cannot be empty").into());
    }
    if asked.text.len() > MAX_ARTIFACT_MESSAGE_BYTES {
        return Err(RpcError::from(format!(
            "artifact message exceeds maximum size of {MAX_ARTIFACT_MESSAGE_BYTES} bytes"
        ))
        .into());
    }
    let origin = gateway.with(|core| -> Result<ArtifactMessageOrigin> {
        let view = core.view();
        let (summary, sandbox_tainted, _) =
            view.read(|db| Ok(artifacts::load_routing_meta(db, asked.artifact)))??;
        if summary.archived_at_ms.is_some() {
            return Err(RpcError::from("archived artifact cannot send messages").into());
        }
        if sandbox_tainted {
            let target_sandboxed = view
                .index()
                .threads
                .get(&asked.thread)
                .is_some_and(|listed| listed.summary.is_sandboxed);
            if !target_sandboxed {
                return Err(RpcError::from(
                    "a sandboxed artifact can only send messages to a sandboxed thread",
                )
                .into());
            }
        }
        Ok(ArtifactMessageOrigin {
            artifact: asked.artifact,
            name: summary.name,
        })
    })?;

    sending::send_artifact_message(
        &gateway,
        asked.thread,
        asked.id,
        vec![Block::text(asked.text)],
        origin,
        asked.seen,
    )
    .await
}
