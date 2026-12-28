use super::changing::{isnt_decided_since, waits};
use crate::{
    Core, Gateway, Result, View,
    components::threads::{Changed, levels_above, levels_below},
    log_error, now_ms,
    shared::{
        access::Caller,
        api::{isnt_expired, where_it_runs, words},
    },
};
use meh_link::{
    api::{
        ThreadCommand, gateway_rpc,
        threads::{DetachThread, MOST_LEVELS_BELOW},
    },
    placement,
    rpc::RpcError,
};
use meh_proto::{
    event::Sender,
    id::{DeviceId, ThreadId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum CantAdopt {
    #[error("that thread is archived. Send it a message first, which opens it again")]
    Archived,
    #[error("another thread coordinates that one already")]
    HasAParent,
    #[error("a thread can't adopt itself or one above it")]
    IsAbove,
    #[error("a chat can't be adopted")]
    IsAChat,
    #[error("a space can't be adopted")]
    IsASpace,
    #[error("a thread can only adopt others in its project, or in one of the same group")]
    NotBeside,
    #[error("a thread in a sandbox can only adopt others in a sandbox of its project and device")]
    OutsideTheSandbox,
    #[error("that would nest threads too deep: at most {MOST_LEVELS_BELOW} below each other")]
    TooDeep,
}

impl From<CantAdopt> for RpcError {
    fn from(why: CantAdopt) -> Self {
        Self::from(why.to_string())
    }
}

pub fn adopt_thread(
    core: &mut Core,
    by: DeviceId,
    thread: ThreadId,
    coordinator: Sender,
) -> Result<()> {
    let view = core.view();
    where_it_runs(&view, thread)?;
    if view.index().threads[&thread].summary.parent == Some(coordinator.thread) {
        return Ok(());
    }
    isnt_expired(&view, thread)?;
    may_adopt(&view, coordinator.thread, thread).map_err(RpcError::from)?;
    sets_parent(core, by, thread, Some(coordinator))
}

pub async fn detach_thread(gateway: Gateway, caller: Caller, asked: DetachThread) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        where_it_runs(&view, asked.thread)?;
        isnt_expired(&view, asked.thread)?;
        isnt_decided_since(&view, asked.thread, "adopted", |now| {
            let is_new = asked.was.is_some_and(|was| Some(was) != now.parent);
            is_new && now.parent.is_some()
        })?;
        sets_parent(core, caller.device(), asked.thread, None)
    })
}

pub fn detaches(core: &mut Core, by: DeviceId, thread: ThreadId) -> Result<()> {
    let view = core.view();
    let can = where_it_runs(&view, thread).is_ok_and(|device| sets_parents(&view, device));
    match can {
        true => sets_parent(core, by, thread, None),
        false => Ok(()),
    }
}

fn may_adopt(
    view: &View,
    coordinator: ThreadId,
    thread: ThreadId,
) -> std::result::Result<(), CantAdopt> {
    let index = view.index();
    let (Some(own), Some(its)) = (index.threads.get(&coordinator), index.threads.get(&thread))
    else {
        return Err(CantAdopt::NotBeside);
    };
    let is_in_its_project = own.target == its.target;
    let is_in_its_sandbox =
        its.summary.is_sandboxed && is_in_its_project && own.worker == its.worker;
    let above = levels_above(view, coordinator);
    let has_a_parent = its.summary.parent;
    let refused = [
        (its.summary.archived.is_some(), CantAdopt::Archived),
        (
            coordinator == thread || above.contains(&thread),
            CantAdopt::IsAbove,
        ),
        (
            has_a_parent.is_some_and(|parent| index.threads.contains_key(&parent)),
            CantAdopt::HasAParent,
        ),
        (index.state.is_for_chats(its.target), CantAdopt::IsAChat),
        (its.target.space().is_some(), CantAdopt::IsASpace),
        (
            !is_in_its_project && !placement::is_beside(&index.state, own.target, its.target),
            CantAdopt::NotBeside,
        ),
        (
            own.summary.is_sandboxed && !is_in_its_sandbox,
            CantAdopt::OutsideTheSandbox,
        ),
        (
            above.len() + 1 + levels_below(view, thread) > MOST_LEVELS_BELOW,
            CantAdopt::TooDeep,
        ),
    ];
    let why = refused.into_iter().find(|(is_so, _)| *is_so);
    why.map_or(Ok(()), |(_, why)| Err(why))
}

fn sets_parent(
    core: &mut Core,
    by: DeviceId,
    thread: ThreadId,
    parent: Option<Sender>,
) -> Result<()> {
    let view = core.view();
    let device = where_it_runs(&view, thread)?;
    if !sets_parents(&view, device) {
        let name = view.index().state.device_name(device);
        let why = format!("update meh on {name} first: it can't move a thread yet");
        return Err(RpcError::from(why).into());
    }
    let to = ThreadCommand::SetParent { parent };
    let what = gateway_rpc::Thread::new(thread, to.clone()).into();
    let did = words(view.index(), device, &what).map(|words| words.did);
    let at_ms = now_ms();
    waits(core, thread, Changed { to, at_ms })?;
    let noted = core.note(by, did.as_slice());
    log_error("couldn't write the audit log", noted);
    Ok(())
}

fn sets_parents(view: &View, device: DeviceId) -> bool {
    let info = view.index().workers.get(&device);
    info.is_some_and(|info| info.threads.sets_parents)
}
