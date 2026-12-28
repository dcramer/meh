pub mod auto_expire;

use super::says;
use crate::{
    Core, Gateway, Result, View,
    shared::{
        access::Caller,
        api::{isnt_expired, tells, where_it_runs},
    },
};
use meh_link::{
    api::{
        ThreadCommand, gateway_rpc,
        threads::{ExpireThreads, LeftAlone},
    },
    rpc::{RpcError, read},
};
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};

const AT_ONCE: usize = 8;
const EXPIRES_WITHIN: Duration = Duration::from_secs(20);
const IS_A_SPACE: &str = "a space doesn't expire";
pub const TOO_MANY: &str = "that's too many threads at once";
pub const MOVED: &str = "it runs on another device now";
pub const ARCHIVED_AGAIN: &str = "it was restored or archived again";

pub async fn expire_threads(
    gateway: Gateway,
    caller: Caller,
    asked: ExpireThreads,
) -> Result<LeftAlone> {
    if asked.archived_at_ms.len() > ExpireThreads::MOST_THREADS {
        return Err(RpcError::from(TOO_MANY).into());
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
    let is_there =
        |core: &mut Core| is_archived_there(&core.view(), thread, device, archived_at_ms);
    if !gateway.with(is_there)? {
        return Ok(());
    }
    let what = ThreadCommand::Expire { archived_at_ms };
    let what = gateway_rpc::Thread::new(thread, what).into();
    let told = tells(gateway, caller, device, what, EXPIRES_WITHIN).await?;
    has_expired(gateway, thread, device, told)
}

fn has_expired(gateway: &Gateway, thread: ThreadId, device: DeviceId, told: Value) -> Result<()> {
    let its = read::<ThreadCommand>(told)?;
    let expired_at_ms = its.and_then(|its| its.expired_at_ms);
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

fn is_archived_there(
    view: &View,
    thread: ThreadId,
    device: DeviceId,
    archived_at_ms: u64,
) -> Result<bool> {
    if where_it_runs(view, thread)? != device {
        return Err(RpcError::from(MOVED).into());
    }
    if isnt_expired(view, thread).is_err() {
        return Ok(false);
    }
    let listed = view.index().threads.get(&thread);
    if listed.is_some_and(|its| its.target.space().is_some()) {
        return Err(RpcError::from(IS_A_SPACE).into());
    }
    let summary = listed.map(|its| &its.summary);
    match summary.and_then(|its| its.archived.and(its.archived_at_ms)) {
        Some(at_ms) if at_ms == archived_at_ms => Ok(true),
        _ => Err(RpcError::from(ARCHIVED_AGAIN).into()),
    }
}
