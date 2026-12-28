use super::{
    expiring::{ARCHIVED_AGAIN, MOVED, TOO_MANY},
    is_forgotten,
};
use crate::{
    Core, Gateway, Keep, Result, Step, View, While,
    components::{github, permissions, threads},
    shared::{
        access::Caller,
        api::{Words, where_it_runs, words},
    },
};
use meh_link::{
    api::{
        Index, Listed, ThreadCommand, ThreadNews, gateway_rpc,
        threads::{AsksAThread as _, DeleteThread, DeleteThreads, ExpireThreads, LeftAlone},
    },
    rpc::RpcError,
};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::{BTreeMap, BTreeSet};

const IS_A_SPACE: &str = "delete the space instead";
const OPEN_BELOW: &str = "one of its subthreads is still open";

pub fn went(view: &mut View, thread: ThreadId, before: &Listed) {
    threads::has_news(view, thread, ThreadNews::Gone);
    github::threads_changed(view, [(Some(&before.summary), None)]);
}

pub async fn delete_thread(gateway: Gateway, caller: Caller, asked: DeleteThread) -> Result<()> {
    let thread = asked.thread;
    gateway.with(|core| {
        let view = core.view();
        if let Some(its) = threads::starting(&view, thread) {
            let devices = core.act(&caller, Keep::ForSure, |step| {
                step.log_anyway(format!("took back new thread {thread}"));
                threads::forget_start(step, thread, its.on)
            })?;
            let mut view = core.view();
            for device in devices {
                threads::deletes_there(&mut view, device);
            }
            return Ok(());
        }
        let index = view.index();
        let what = gateway_rpc::Thread::new(thread, asked.command()).into();
        let words = words(index, where_it_runs(&view, thread)?, &what);
        isnt_a_space(index, thread).map_err(RpcError::from)?;
        let all = threads::with_all_below(&view, thread);
        goes(core, Some(&caller), &all, words)
    })
}

pub async fn delete_threads(
    gateway: Gateway,
    caller: Caller,
    asked: DeleteThreads,
) -> Result<LeftAlone> {
    if asked.archived_at_ms.len() > ExpireThreads::MOST_THREADS {
        return Err(RpcError::from(TOO_MANY).into());
    }
    gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let there = asked
            .archived_at_ms
            .keys()
            .filter(|id| index.threads.contains_key(id));
        let there: Vec<_> = there.copied().collect();
        let (mut goes_too, mut said) = (BTreeMap::new(), vec![]);
        let mut why = BTreeMap::new();
        for (thread, all) in threads::each_with_all_below(&view, there) {
            if let Err(stays) = is_as_seen(&view, thread, &all, &asked) {
                why.insert(thread, stays.to_owned());
                continue;
            }
            let what = gateway_rpc::Thread::new(thread, ThreadCommand::Delete).into();
            said.extend(words(index, where_it_runs(&view, thread)?, &what));
            goes_too.extend(all);
        }
        if !goes_too.is_empty() {
            let all: Vec<_> = goes_too.into_iter().collect();
            goes(core, Some(&caller), &all, said)?;
        }
        Ok(LeftAlone { why })
    })
}

fn isnt_a_space(index: &Index, thread: ThreadId) -> std::result::Result<(), &'static str> {
    let listed = index.threads.get(&thread);
    match listed.is_some_and(|listed| listed.target.space().is_some()) {
        true => Err(IS_A_SPACE),
        false => Ok(()),
    }
}

fn is_as_seen(
    view: &View,
    thread: ThreadId,
    all: &[(ThreadId, DeviceId)],
    asked: &DeleteThreads,
) -> std::result::Result<(), &'static str> {
    isnt_a_space(view.index(), thread)?;
    let threads = &view.index().threads;
    for (id, on) in all {
        let is_picked = asked.archived_at_ms.contains_key(id);
        if is_picked && *on != asked.device {
            return Err(MOVED);
        }
        let summary = threads.get(id).map(|its| &its.summary);
        let archived = summary.and_then(|its| its.archived.and(its.archived_at_ms));
        let seen = asked.archived_at_ms.get(id);
        match archived {
            None if *id != thread => return Err(OPEN_BELOW),
            now if seen.is_some() && now.as_ref() != seen => return Err(ARCHIVED_AGAIN),
            _ => {}
        }
    }
    Ok(())
}

pub fn goes(
    core: &mut Core,
    by: Option<&Caller>,
    all: &[(ThreadId, DeviceId)],
    words: impl IntoIterator<Item = Words>,
) -> Result<()> {
    delete_with(core, by, all, words, |_| Ok(()))
}

pub fn delete_with(
    core: &mut Core,
    by: Option<&Caller>,
    all: &[(ThreadId, DeviceId)],
    words: impl IntoIterator<Item = Words>,
    also: impl FnOnce(&mut Step) -> Result<()>,
) -> Result<()> {
    let view = core.view();
    let listed = all
        .iter()
        .filter_map(|(id, _)| view.index().threads.get_key_value(id));
    let listed: Vec<_> = listed.map(|(id, its)| (*id, its.clone())).collect();
    let delete = |step: &mut Step| {
        for (thread, _) in all {
            is_forgotten(step, *thread)?;
            permissions::set_subthread(step, *thread, false)?;
        }
        let devices = threads::delete(step, all)?;
        words.into_iter().for_each(|it| step.log_anyway(it.did));
        also(step)?;
        Ok(devices)
    };
    let devices: BTreeSet<_> = match by {
        Some(caller) => core.act(caller, Keep::ForSure, delete),
        None => core.save(While::ItsTheGateway, Keep::ForSure, delete),
    }?;
    let mut view = core.view();
    for (thread, before) in &listed {
        went(&mut view, *thread, before);
    }
    for device in devices {
        threads::deletes_there(&mut view, device);
    }
    Ok(())
}
