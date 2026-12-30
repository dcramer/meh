use crate::{
    Gateway, Keep, Result, While,
    components::living_artifacts,
    now_ms,
    shared::{access::Caller, api::Routes},
    workflows::threads::sending,
};
use meh_link::{
    api::{
        gateway_rpc,
        living_artifacts::{ReportLivingArtifactDiagnostic, SendArtifactMessage},
    },
    rpc::RpcError,
};
use meh_proto::{
    content::Block,
    living_artifact::{ArtifactMessageOrigin, MAX_ARTIFACT_MESSAGE_BYTES},
};
use std::time::Duration;

pub fn routes() -> Routes {
    Routes::default()
        .on(report_diagnostic_http)
        .on(send_message_http)
}

async fn report_diagnostic_http(
    gateway: Gateway,
    _: Caller,
    asked: ReportLivingArtifactDiagnostic,
) -> Result<()> {
    let forwarded = gateway.with(|core| -> Result<_> {
        let recorded = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            living_artifacts::report_diagnostic(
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
            .mine_mut::<living_artifacts::State>()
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
            view.read(|db| Ok(living_artifacts::load_routing_meta(db, asked.artifact)))??;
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
