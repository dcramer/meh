use crate::gateway::{
    Gateway, GatewayError, Keep, Result, View,
    components::{github, notifications, threads},
    shared::{
        access::Caller,
        api::{Reached, tells, where_it_runs, words},
    },
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        Listed, ThreadCommand, ThreadNews, What, family, order,
        threads::{DeleteThread, RestoreThread},
    },
};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use std::time::Duration;

const WITHIN: Duration = Duration::from_secs(2 * 60);

fn tells_it(thread: ThreadId, command: ThreadCommand) -> What {
    order::Thread::new(thread, command).into()
}

pub fn has_to_go(view: &mut View, on: DeviceId, thread: ThreadId) {
    view.send(on, tells_it(thread, ThreadCommand::Delete));
}

pub fn went(view: &mut View, thread: ThreadId, before: &Listed) {
    threads::has_news(view, thread, ThreadNews::Gone);
    github::thread_changed(view, Some(&before.summary), None);
}

async fn refuses(
    gateway: &Gateway,
    by: &Caller,
    on: DeviceId,
    thread: ThreadId,
) -> Option<Failure> {
    let what = tells_it(thread, ThreadCommand::Delete);
    match gateway.reaches(Some(by), on, what, WITHIN).await {
        Reached::Answered(Err(GatewayError::Worker(why))) if why.kind != FailureKind::NoThread => {
            Some(why)
        }
        Reached::Answered(_) | Reached::Lost | Reached::Not => None,
    }
}

pub async fn delete_thread(gateway: Gateway, caller: Caller, asked: DeleteThread) -> Result<()> {
    let thread = asked.thread;
    let (words, its, below) = gateway.with(|core| {
        let view = core.view();
        view.still_works()?;
        let index = view.index();
        let its = index.threads.get(&thread).ok_or(GatewayError::NoThread)?;
        let words = words(index, its.worker, &tells_it(thread, ThreadCommand::Delete));
        let below = family(&index.threads, thread).into_iter();
        let below = below.map(|id| (id, index.threads[&id].clone()));
        Result::Ok((words, its.clone(), below.collect::<Vec<_>>()))
    })?;
    if let Some(why) = refuses(&gateway, &caller, its.worker, thread).await {
        return Err(why.into());
    }
    let mut gone = vec![(thread, its)];
    for (thread, its) in below {
        match refuses(&gateway, &caller, its.worker, thread).await {
            None => gone.push((thread, its)),
            Some(why) => {
                tracing::warn!("exception.message" = %why, "gen_ai.conversation.id" = %thread, "a subthread didn't follow its parent");
            }
        }
    }
    gateway.with(|core| {
        let elsewhere = core.act(&caller, Keep::ForSure, |step| {
            let mut elsewhere = vec![];
            for (thread, its) in &gone {
                notifications::forget(step, *thread)?;
                let copies = threads::delete(step, *thread, its.worker)?.into_iter();
                elsewhere.extend(copies.map(|on| (on, *thread)));
            }
            words.into_iter().for_each(|it| step.log_anyway(it.did));
            Ok(elsewhere)
        })?;
        let mut view = core.view();
        for (thread, before) in &gone {
            went(&mut view, *thread, before);
        }
        for (on, thread) in elsewhere {
            has_to_go(&mut view, on, thread);
        }
        Ok(())
    })
}

pub async fn restore_thread(gateway: Gateway, caller: Caller, asked: RestoreThread) -> Result<()> {
    let thread = asked.thread;
    let (device, below) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let threads = &view.index().threads;
        let below = family(threads, thread).into_iter();
        let below = below.map(|id| (id, &threads[&id]));
        let along = below.filter(|(_, its)| its.summary.archived == Some(Archived::WithParent));
        let along: Vec<_> = along.map(|(id, its)| (id, its.worker)).collect();
        Result::Ok((device, along))
    })?;
    let restores = |device, thread| {
        let what = tells_it(thread, ThreadCommand::Restore);
        tells(&gateway, &caller, device, what, WITHIN)
    };
    restores(device, thread).await?;
    for (thread, device) in below {
        if let Err(error) = restores(device, thread).await {
            tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "a subthread didn't follow its parent");
        }
    }
    Ok(())
}
