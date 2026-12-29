use crate::{
    Gateway, GatewayError, Result, View,
    base::work::{Did, Every, Job, Next},
    shared::api::Reached,
};
use meh_link::{
    api::{
        GatewayRequest,
        background_jobs::{JobKey, JobKind},
    },
    rpc::RpcErrorKind,
};
use meh_proto::id::{DeviceId, ThreadId};
use std::time::Duration;

const MAX_JOB_DURATION: Duration = Duration::from_secs(60 * 60);

pub fn schedule_device_job_after_hello<F>(
    view: &mut View,
    kind: JobKind,
    device: DeviceId,
    run: impl Fn(Gateway, DeviceId) -> F + Send + Sync + 'static,
) where
    F: Future<Output = Did> + Send + 'static,
{
    let key = JobKey::new(kind, device.to_string());
    schedule_job_after_hello(view, key, device, move |gateway| run(gateway, device));
}

pub fn schedule_job_after_hello<F>(
    view: &mut View,
    key: JobKey,
    device: DeviceId,
    run: impl Fn(Gateway) -> F + Send + Sync + 'static,
) where
    F: Future<Output = Did> + Send + 'static,
{
    if view.has_said_hello(device) {
        schedule_job(view, key, run);
    }
}

pub fn schedule_job<F>(
    view: &mut View,
    key: JobKey,
    run: impl Fn(Gateway) -> F + Send + Sync + 'static,
) where
    F: Future<Output = Did> + Send + 'static,
{
    let job = Job {
        key,
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: MAX_JOB_DURATION,
        is_shown: false,
    };
    view.work(|work| {
        let key = job.key.clone();
        work.want(job, move |gateway, _| run(gateway));
        work.again(&key);
    });
}

pub async fn dispatch_each<T>(
    gateway: &Gateway,
    (caller, device): (Option<DeviceId>, DeviceId),
    items: Vec<(ThreadId, T)>,
    build_command: impl Fn(ThreadId, &T) -> Result<Option<(GatewayRequest, Duration)>>,
    on_settled: impl Fn(ThreadId, &T) -> Result<()>,
) -> Did {
    let mut last_error = None;
    for (thread, item) in items {
        let Some((command, timeout)) = build_command(thread, &item)? else {
            continue;
        };
        match gateway.reaches(caller, device, command, timeout).await {
            Reached::Not | Reached::Lost => return Ok(Next::Never),
            Reached::Answered(Err(error)) if !settles_command(&error) => {
                tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "a device couldn't do yet what's owed to a thread");
                last_error = Some(error);
            }
            Reached::Answered(_) => on_settled(thread, &item)?,
        }
    }
    last_error.map_or(Ok(Next::Never), |error| Err(error.into()))
}

fn settles_command(error: &GatewayError) -> bool {
    let is_too_late = matches!(error, GatewayError::Worker(error) if matches!(error.kind, RpcErrorKind::Taken | RpcErrorKind::NoMessage | RpcErrorKind::Expired));
    is_too_late || is_thread_missing(error)
}

pub fn is_thread_missing(error: &GatewayError) -> bool {
    match error {
        GatewayError::NoThread => true,
        GatewayError::Worker(error) => {
            matches!(error.kind, RpcErrorKind::NoThread | RpcErrorKind::Gone)
        }
        _ => false,
    }
}
