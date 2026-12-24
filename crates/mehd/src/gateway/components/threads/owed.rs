use crate::gateway::{
    Gateway, GatewayError, Result, View,
    base::work::{Did, Every, Job, Next},
    shared::api::Reached,
};
use meh_link::{
    answer::FailureKind,
    api::{
        What,
        work::{Key, Kind},
    },
};
use meh_proto::id::{DeviceId, ThreadId};
use std::time::Duration;

const LONGEST_RUN: Duration = Duration::from_secs(60 * 60);

pub fn hears_it<F>(
    view: &mut View,
    of: Kind,
    on: DeviceId,
    does: impl Fn(Gateway, DeviceId) -> F + Send + Sync + 'static,
) where
    F: Future<Output = Did> + Send + 'static,
{
    let key = Key::new(of, on.to_string());
    wakes(view, key, on, move |gateway| does(gateway, on));
}

pub fn wakes<F>(
    view: &mut View,
    key: Key,
    on: DeviceId,
    does: impl Fn(Gateway) -> F + Send + Sync + 'static,
) where
    F: Future<Output = Did> + Send + 'static,
{
    if view.has_said_hello(on) {
        runs(view, key, does);
    }
}

pub fn runs<F>(view: &mut View, key: Key, does: impl Fn(Gateway) -> F + Send + Sync + 'static)
where
    F: Future<Output = Did> + Send + 'static,
{
    let job = Job {
        key,
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: LONGEST_RUN,
        is_shown: false,
    };
    view.work(|work| {
        let key = job.key.clone();
        work.want(job, move |gateway, _| does(gateway));
        work.again(&key);
    });
}

pub async fn tells_each<T>(
    gateway: &Gateway,
    (by, on): (Option<DeviceId>, DeviceId),
    owed: Vec<(ThreadId, T)>,
    order: impl Fn(ThreadId, &T) -> Result<Option<(What, Duration)>>,
    did: impl Fn(ThreadId, &T) -> Result<()>,
) -> Did {
    let mut went_wrong = None;
    for (thread, its) in owed {
        let Some((what, within)) = order(thread, &its)? else {
            continue;
        };
        match gateway.reaches(by, on, what, within).await {
            Reached::Not | Reached::Lost => return Ok(Next::Never),
            Reached::Answered(Err(why)) if !leaves_nothing_to_do(&why) => {
                tracing::warn!("exception.message" = %why, "gen_ai.conversation.id" = %thread, "a device couldn't do yet what's owed to a thread");
                went_wrong = Some(why);
            }
            Reached::Answered(_) => did(thread, &its)?,
        }
    }
    went_wrong.map_or(Ok(Next::Never), |why| Err(why.into()))
}

fn leaves_nothing_to_do(why: &GatewayError) -> bool {
    let is_too_late = matches!(why, GatewayError::Worker(why) if matches!(why.kind, FailureKind::Taken | FailureKind::NoMessage | FailureKind::Expired));
    is_too_late || has_no_such_thread(why)
}

pub fn has_no_such_thread(why: &GatewayError) -> bool {
    match why {
        GatewayError::NoThread => true,
        GatewayError::Worker(why) => {
            matches!(why.kind, FailureKind::NoThread | FailureKind::Gone)
        }
        _ => false,
    }
}
