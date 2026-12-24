use crate::gateway::{
    Gateway, Result, View,
    components::threads,
    shared::{
        access::Caller,
        api::{isnt_expired, tells, where_it_runs},
    },
};
use meh_link::{
    answer::Failure,
    api::{
        ThreadCommand, order,
        threads::{ExpireThreads, NotExpired},
    },
};
use meh_proto::id::{DeviceId, ThreadId};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};

const AT_ONCE: usize = 8;
const EXPIRES_WITHIN: Duration = Duration::from_secs(20);
const TOO_MANY: &str = "that's too many threads at once";
const GOES_ON: &str = "something still waits to reach this thread";

pub async fn expire_threads(
    gateway: Gateway,
    caller: Caller,
    asked: ExpireThreads,
) -> Result<NotExpired> {
    if asked.archived_at_ms.len() > ExpireThreads::MOST_THREADS {
        return Err(Failure::from(TOO_MANY).into());
    }
    let room = Arc::new(Semaphore::new(AT_ONCE));
    let mut all = JoinSet::new();
    for (thread, archived_at_ms) in asked.archived_at_ms {
        let (gateway, caller, room) = (gateway.clone(), caller.clone(), room.clone());
        all.spawn(async move {
            let _room = room.acquire().await;
            let expired = expires(&gateway, &caller, thread, archived_at_ms).await;
            expired.err().map(|why| (thread, why.to_string()))
        });
    }
    let why = all.join_all().await.into_iter().flatten().collect();
    Ok(NotExpired { why })
}

async fn expires(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    archived_at_ms: u64,
) -> Result<()> {
    let Some(device) = gateway.with(|core| where_it_expires(&core.view(), thread))? else {
        return Ok(());
    };
    let what = ThreadCommand::Expire { archived_at_ms };
    let what = order::Thread::new(thread, what).into();
    tells(gateway, caller, device, what, EXPIRES_WITHIN).await?;
    Ok(())
}

fn where_it_expires(view: &View, thread: ThreadId) -> Result<Option<DeviceId>> {
    let device = where_it_runs(view, thread)?;
    if isnt_expired(view, thread).is_err() {
        return Ok(None);
    }
    let comes_back = threads::is_wanted(view, thread).is_some_and(|its| its.archived.is_none());
    let index = view.index();
    let hears_more =
        index.held_messages.contains_key(&thread) || index.held_answers.contains_key(&thread);
    match comes_back || hears_more {
        true => Err(Failure::from(GOES_ON).into()),
        false => Ok(Some(device)),
    }
}
