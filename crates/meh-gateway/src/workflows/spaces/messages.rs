use super::reachable;
use crate::{
    Gateway, GatewayError, Keep, Result, While,
    components::spaces,
    log_error,
    shared::access::Caller,
    workflows::threads::{GIVES_UP_AFTER, Sent, check_reply, passes_once_its_back, send_or_queue},
};
use meh_daemon_common::thread_validation::validate_initial_message;
use meh_link::{
    api::{
        agents,
        spaces::{SendToSpace, SentToSpace, StartSpace},
    },
    placement,
    rpc::{RpcError, read},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeSet;

const NEEDS_A_PROFILE: &str = "pick a profile and a model for the first message";

fn begins(core: &mut crate::Core, asked: &SendToSpace) -> Result<(DeviceId, StartSpace)> {
    let view = core.view();
    let its = reachable(&view, asked.space)?;
    let index = view.index();
    let profile = asked.profile.ok_or(NEEDS_A_PROFILE);
    let choice = asked.choice.clone().ok_or(NEEDS_A_PROFILE);
    let (profile, choice) = (
        profile.map_err(RpcError::from)?,
        choice.map_err(RpcError::from)?,
    );
    validate_initial_message(&asked.content, true).map_err(RpcError::from)?;
    let can = placement::can_start_space(index, asked.space, profile, &choice.model);
    can.map_err(RpcError::from)?;
    let mut reply_to = asked.reply_to.clone();
    check_reply(index, its.owner_device_id, &mut reply_to)?;
    let start = StartSpace {
        space: asked.space,
        thread: its.thread_id,
        message: asked.id,
        profile,
        choice: agents::resolved(index, its.owner_device_id, profile, choice),
        content: asked.content.clone(),
        inputs: spaces::inputs(&view, asked.space, &its)?,
        reply_to,
    };
    Ok((its.owner_device_id, start))
}

fn started(view: &crate::View, asked: &SendToSpace) -> Result<Option<ThreadId>> {
    let its = spaces::find_editable(view, asked.space)?;
    if view.index().threads.contains_key(&its.thread_id) {
        return Ok(Some(its.thread_id));
    }
    Ok(None)
}

async fn delivers(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    asked: SendToSpace,
) -> Result<SentToSpace> {
    let sent = Sent {
        id: asked.id,
        content: asked.content,
        from: None,
        artifact: None,
        asked_by: None,
        seen: asked.seen,
        reply_to: asked.reply_to,
    };
    send_or_queue(gateway, Some(caller), thread, sent, None).await?;
    Ok(SentToSpace { thread })
}

pub(super) async fn send_to_space(
    gateway: Gateway,
    caller: Caller,
    asked: SendToSpace,
) -> Result<SentToSpace> {
    let lock = gateway.with(|core| spaces::lock(&mut core.view(), asked.space));
    let alone = lock.lock().await;
    if let Some(thread) = gateway.with(|core| started(&core.view(), &asked))? {
        drop(alone);
        return delivers(&gateway, &caller, thread, asked).await;
    }
    let (owner, start) = gateway.with(|core| {
        let begins = begins(core, &asked)?;
        let name = core.view().index().spaces[&asked.space].name.clone();
        core.act(&caller, Keep::Soon, |step| {
            step.log_anyway(format!("wrote in the space {name}"));
            Ok(())
        })?;
        Ok::<_, GatewayError>(begins)
    })?;
    let by = Some(caller.device());
    let passed = passes_once_its_back(&gateway, by, owner, start.into(), GIVES_UP_AFTER).await;
    let thread = read::<StartSpace>(passed.answer?)?;
    let noted = gateway.with(|core| {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            spaces::mark_begun(step, &BTreeSet::from([thread]))
        })
    });
    log_error("couldn't note that a space has begun", noted);
    Ok(SentToSpace { thread })
}
