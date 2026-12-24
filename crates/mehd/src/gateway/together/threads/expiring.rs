pub mod by_itself;

use super::says;
use crate::gateway::{
    Gateway, Result, View,
    components::threads,
    shared::{
        access::Caller,
        api::{isnt_expired, tells, where_it_runs},
    },
};
use meh_link::{
    answer::{Failure, read},
    api::{
        ThreadCommand, order,
        threads::{ExpireThreads, LeftAlone},
    },
};
use meh_proto::id::{DeviceId, ThreadId};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};

const AT_ONCE: usize = 8;
const EXPIRES_WITHIN: Duration = Duration::from_secs(20);
pub const TOO_MANY: &str = "that's too many threads at once";
pub const MOVED: &str = "it runs on another device now";
pub const GOES_ON: &str = "something still waits to reach this thread";

pub async fn expire_threads(
    gateway: Gateway,
    caller: Caller,
    asked: ExpireThreads,
) -> Result<LeftAlone> {
    if asked.archived_at_ms.len() > ExpireThreads::MOST_THREADS {
        return Err(Failure::from(TOO_MANY).into());
    }
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let mut all = JoinSet::new();
    for (thread, archived_at_ms) in asked.archived_at_ms {
        let (gateway, caller, room) = (gateway.clone(), caller.clone(), room.clone());
        all.spawn(async move {
            let _room = room.acquire().await;
            let expired = expires(&gateway, &caller, thread, asked.device, archived_at_ms).await;
            expired.err().map(|why| (thread, why.to_string()))
        });
    }
    let why = all.join_all().await.into_iter().flatten().collect();
    Ok(LeftAlone { why })
}

async fn expires(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    device: DeviceId,
    archived_at_ms: u64,
) -> Result<()> {
    if gateway.with(|core| has_expired_there(&core.view(), thread, device))? {
        return Ok(());
    }
    let what = ThreadCommand::Expire { archived_at_ms };
    let what = order::Thread::new(thread, what).into();
    let told = tells(gateway, caller, device, what, EXPIRES_WITHIN).await?;
    let its = read::<ThreadCommand>(told)?;
    let expired_at_ms = its.and_then(|its| its.expired_at_ms);
    has_expired(gateway, thread, device, expired_at_ms)
}

fn has_expired(
    gateway: &Gateway,
    thread: ThreadId,
    device: DeviceId,
    expired_at_ms: Option<u64>,
) -> Result<()> {
    gateway.with(|core| {
        let listed = core.view().index().threads.get(&thread).cloned();
        match listed.filter(|its| its.worker == device && !its.summary.has_expired()) {
            Some(mut its) => {
                its.summary.expired_at_ms = expired_at_ms;
                says(core, thread, its)
            }
            None => Ok(()),
        }
    })
}

fn has_expired_there(view: &View, thread: ThreadId, device: DeviceId) -> Result<bool> {
    if where_it_runs(view, thread)? != device {
        return Err(Failure::from(MOVED).into());
    }
    if isnt_expired(view, thread).is_err() {
        return Ok(true);
    }
    match goes_on(view, thread) {
        true => Err(Failure::from(GOES_ON).into()),
        false => Ok(false),
    }
}

pub fn goes_on(view: &View, thread: ThreadId) -> bool {
    let index = view.index();
    let comes_back = threads::is_wanted(view, thread).is_some_and(|its| its.archived.is_none());
    comes_back
        || index.held_messages.contains_key(&thread)
        || index.held_answers.contains_key(&thread)
}
