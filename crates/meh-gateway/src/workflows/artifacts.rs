pub mod snapshot;

use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Next},
    components::{artifacts, threads},
    now_ms,
    shared::{
        access::{Caller, RequestedBy},
        api::{Routes, asks},
    },
    workflows::threads::sending,
};
use meh_link::{
    api::{
        Index,
        artifacts::{
            ArtifactLocation, CreateArtifactReply, CreateArtifactRequest, DeleteArtifact,
            ReportArtifactDiagnostic, SendArtifactMessage, root_of, space_for_owner,
        },
        background_jobs::JobKind,
        gateway_rpc,
        worker_commands::{
            CreateArtifact as WorkerCreateArtifactCmd, DeleteArtifact as WorkerDeleteArtifactCmd,
        },
    },
    rpc::{RpcError, RpcErrorKind},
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

pub(crate) async fn delete_http(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteArtifact,
) -> Result<()> {
    let lock = gateway.with(|core| {
        core.view()
            .mine_mut::<artifacts::State>()
            .artifact_lock(asked.artifact)
    });
    let _alone = lock.lock().await;
    let owner_device = gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let name = artifacts::load_summary(step.tx(), asked.artifact)?.name;
            let owner = artifacts::delete(step, asked.artifact)?;
            step.log(format!("deleted artifact {name}"));
            Ok(owner)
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

async fn delete_there(gateway: &Gateway, owner: DeviceId, artifact: ArtifactId) -> Result<()> {
    let lock = gateway.with(|core| {
        core.view()
            .mine_mut::<artifacts::State>()
            .artifact_lock(artifact)
    });
    let _alone = lock.lock().await;
    let due = gateway.with(|core| core.view().read(|db| artifacts::deletions_on(db, owner)))?;
    if !due.contains(&artifact) {
        return Ok(());
    }
    let command = WorkerDeleteArtifactCmd { artifact };
    asks(gateway, RequestedBy(None), owner, command, DELETES_WITHIN).await?;
    gateway.with(|core| {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            artifacts::finish_deletion(step, artifact)
        })
    })
}

async fn reconcile(gateway: Gateway, owner: DeviceId) -> Did {
    let takes = |core: &mut Core| artifacts::takes_artifacts(&core.view(), owner).is_ok();
    let due = gateway.with(|core| core.view().read(|db| artifacts::deletions_on(db, owner)))?;
    let mut last_error = None;
    for artifact in due {
        if !gateway.with(takes) {
            return Ok(Next::Never);
        }
        let deleted = delete_there(&gateway, owner, artifact).await;
        last_error = deleted.err().or(last_error);
    }
    let outdated = gateway.with(|core| artifacts::owners_to_correct(&mut core.view(), owner));
    for (artifact, thread, generation) in outdated {
        if !gateway.with(takes) {
            return Ok(Next::Never);
        }
        let by = RequestedBy(None);
        let moved = artifacts::move_with_archived(&gateway, by, artifact, thread, generation);
        last_error = moved.await.err().or(last_error);
    }
    if !gateway.with(takes) {
        return Ok(Next::Never);
    }
    last_error.map_or(Ok(Next::Never), |error: GatewayError| Err(error.into()))
}

pub fn take_reports(
    core: &mut Core,
    worker: DeviceId,
    take: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    core.save(While::ItMoves, Keep::ForSure, take)?;
    let mut view = core.view();
    if !artifacts::owners_to_correct(&mut view, worker).is_empty() {
        reconcile_device(&mut view, worker);
    }
    Ok(())
}

pub async fn create(
    gateway: &Gateway,
    caller_worker: DeviceId,
    req: &CreateArtifactRequest,
    authorize: impl Fn(&Index) -> Result<()>,
) -> Result<CreateArtifactReply> {
    let _by = gateway.admits_worker(caller_worker)?;
    let same_key = req.idempotency_key.as_deref().map(|key| {
        gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<artifacts::State>()
                .create_lock(req.thread, key)
        })
    });
    let _one_at_a_time = match &same_key {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    let artifact = ArtifactId::made_at(now_ms());
    let lock = gateway.with(|core| {
        core.view()
            .mine_mut::<artifacts::State>()
            .artifact_lock(artifact)
    });
    let alone = lock.lock().await;
    let (owner_device, location, is_sandboxed) = gateway.with(|core| -> Result<_> {
        let view = core.view();
        let index = view.index();
        authorize(index)?;
        let owner = root_of(index, req.thread);
        let space = space_for_owner(index, owner);
        let owner_device = artifacts::owner_device_for_thread(index, owner).ok_or_else(|| {
            GatewayError::from(RpcError::from("artifact owner thread does not exist"))
        })?;
        artifacts::takes_artifacts(&view, owner_device)?;
        let is_sandboxed = index
            .threads
            .get(&req.thread)
            .is_some_and(|t| t.summary.is_sandboxed)
            || index
                .threads
                .get(&owner)
                .is_some_and(|t| t.summary.is_sandboxed);
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            artifacts::queue_deletion(step, artifact, owner_device)
        })?;
        Ok((
            owner_device,
            ArtifactLocation { owner, space },
            is_sandboxed,
        ))
    })?;

    let order = || {
        let create = WorkerCreateArtifactCmd {
            artifact,
            location,
            is_sandboxed,
            request: Box::new(req.clone()),
        };
        asks(
            gateway,
            caller_worker,
            owner_device,
            create,
            artifacts::ANSWERS_WITHIN,
        )
    };
    let created = async {
        let mut created = order().await?;
        let found = created.summary.id;
        let is_listed = gateway.with(|core| core.view().index().artifacts.contains_key(&found));
        if found != artifact && !is_listed {
            gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    artifacts::queue_deletion(step, found, owner_device)
                })
            })?;
            delete_there(gateway, owner_device, found).await?;
            created = order().await?;
        }
        let saved = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                match created.summary.id == artifact {
                    true => artifacts::list_created(step, created.summary.clone(), owner_device),
                    false => artifacts::load_summary(step.tx(), created.summary.id).map(Some),
                }
            })
        })?;
        let summary = saved.ok_or_else(|| -> GatewayError {
            RpcError::new(RpcErrorKind::Gone, "artifact owner thread was deleted").into()
        })?;
        Ok(CreateArtifactReply { summary, ..created })
    }
    .await;
    drop(alone);
    let is_new = matches!(&created, Ok(its) if its.summary.id == artifact);
    if !is_new {
        gateway.with(|core| reconcile_device(&mut core.view(), owner_device));
    }
    created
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
