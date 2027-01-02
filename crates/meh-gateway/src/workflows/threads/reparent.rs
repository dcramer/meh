use super::{
    archiving,
    changing::{isnt_decided_since, waits},
};
use crate::{
    Core, Gateway, Keep, Result, View, While,
    components::{
        automations, spaces,
        threads::{self, Changed, levels_above, levels_below},
    },
    log_error, now_ms,
    shared::{
        access::Caller,
        api::{isnt_expired, where_it_runs, words},
    },
};
use meh_link::{
    api::{
        Index, ThreadCommand, gateway_rpc,
        threads::{AdoptThread, DetachThread, MOST_LEVELS_BELOW},
    },
    placement,
    rpc::RpcError,
};
use meh_proto::{
    event::Sender,
    id::{DeviceId, ThreadId},
    thread::ThreadTarget,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum CantAdopt {
    #[error("that thread is archived. Send it a message first, which opens it again")]
    Archived,
    #[error("another thread coordinates that one already")]
    HasAParent,
    #[error("a thread can't adopt itself or one above it")]
    IsAbove,
    #[error("a space can't be adopted")]
    IsASpace,
    #[error("a thread can only adopt others in its project, or in one of the same group")]
    NotBeside,
    #[error("a thread in a sandbox can only adopt others in a sandbox of its project and device")]
    OutsideTheSandbox,
    #[error("that would nest threads too deep: at most {MOST_LEVELS_BELOW} below each other")]
    TooDeep,
    #[error("an unpromoted automation run can't be adopted until someone replies to or pins it")]
    UnpromotedAutomation,
    #[error("an unpromoted automation run can't coordinate threads")]
    UnpromotedCoordinator,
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

pub async fn move_below(gateway: Gateway, caller: Caller, asked: AdoptThread) -> Result<()> {
    let AdoptThread {
        thread,
        parent,
        was,
    } = asked;
    gateway.with(|core| {
        let view = core.view();
        where_it_runs(&view, thread)?;
        if view.index().threads[&thread].summary.parent == Some(parent) {
            return Ok(());
        }
        isnt_expired(&view, thread)?;
        isnt_expired(&view, parent)?;
        isnt_decided_since(&view, thread, "moved", |now| {
            was.is_some_and(|was| was != now.parent.into())
        })?;
        may_be_below(&view, parent, thread).map_err(RpcError::from)?;
        let title = Coordinator::find(view.index(), parent).map(|its| its.title.to_owned());
        let parent = Sender {
            thread: parent,
            title: title.unwrap_or_default(),
        };
        sets_parent(core, caller.device(), thread, Some(parent))
    })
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

pub fn promote_automation_if_needed(
    core: &mut Core,
    by: DeviceId,
    thread: ThreadId,
    restore_if_archived: bool,
) -> Result<()> {
    let Some(listed) = core.view().index().threads.get(&thread).cloned() else {
        return Ok(());
    };
    let Some(auto) = listed.automation else {
        return Ok(());
    };
    if auto.promoted {
        return Ok(());
    }
    let at_ms = now_ms();
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        automations::mark_run_promoted(step, thread, at_ms)?;
        threads::promote_automation(step, thread)?;
        Ok(())
    })?;
    crate::workflows::events::follow_threads(core)?;
    if restore_if_archived
        && listed.summary.archived.is_some()
        && archiving::stays_open_at_the_gateway(&core.view(), thread).is_none()
    {
        archiving::comes_back_for(core, thread, None, true)?;
    }
    if let meh_proto::thread::ThreadTarget::Space(space_id) = auto.owner {
        let view = core.view();
        let can_adopt = view
            .index()
            .spaces
            .get(&space_id)
            .filter(|sp| sp.has_begun && !sp.deleting)
            .filter(|sp| view.index().threads.contains_key(&sp.thread_id))
            .filter(|_| listed.summary.parent.is_none())
            .filter(|_| {
                where_it_runs(&view, thread).is_ok_and(|device| sets_parents(&view, device))
            })
            .map(|sp| Sender {
                thread: sp.thread_id,
                title: sp.name.clone(),
            });
        if let Some(coordinator) = can_adopt
            && let Err(error) = sets_parent(core, by, thread, Some(coordinator))
        {
            tracing::warn!(%thread, %space_id, "couldn't adopt promoted automation run under space: {error}");
        }
    }
    Ok(())
}

struct Coordinator<'a> {
    title: &'a str,
    target: ThreadTarget,
    device: DeviceId,
    is_sandboxed: bool,
    is_hidden_automation: bool,
}

impl<'a> Coordinator<'a> {
    fn find(index: &'a Index, thread: ThreadId) -> Option<Self> {
        if let Some(its) = index.threads.get(&thread) {
            return Some(Self {
                title: &its.summary.title,
                target: its.target,
                device: its.worker,
                is_sandboxed: its.summary.is_sandboxed,
                is_hidden_automation: its.is_hidden_automation(),
            });
        }
        let (space, its) = spaces::not_begun(index, thread)?;
        Some(Self {
            title: &its.name,
            target: space.into(),
            device: its.owner_device_id,
            is_sandboxed: false,
            is_hidden_automation: false,
        })
    }
}

fn may_adopt(
    view: &View,
    coordinator: ThreadId,
    thread: ThreadId,
) -> std::result::Result<(), CantAdopt> {
    may_be_below(view, coordinator, thread)?;
    let index = view.index();
    let parent = index
        .threads
        .get(&thread)
        .and_then(|its| its.summary.parent);
    match parent.is_some_and(|parent| Coordinator::find(index, parent).is_some()) {
        true => Err(CantAdopt::HasAParent),
        false => Ok(()),
    }
}

fn may_be_below(
    view: &View,
    coordinator: ThreadId,
    thread: ThreadId,
) -> std::result::Result<(), CantAdopt> {
    let index = view.index();
    let own = Coordinator::find(index, coordinator);
    let (Some(own), Some(its)) = (own, index.threads.get(&thread)) else {
        return Err(CantAdopt::NotBeside);
    };
    let is_in_its_project = own.target == its.target;
    let is_in_its_sandbox =
        its.summary.is_sandboxed && is_in_its_project && own.device == its.worker;
    let above = levels_above(view, coordinator);
    let refused = [
        (its.summary.archived.is_some(), CantAdopt::Archived),
        (its.is_hidden_automation(), CantAdopt::UnpromotedAutomation),
        (own.is_hidden_automation, CantAdopt::UnpromotedCoordinator),
        (
            coordinator == thread || above.contains(&thread),
            CantAdopt::IsAbove,
        ),
        (its.target.space().is_some(), CantAdopt::IsASpace),
        (
            !is_in_its_project && !placement::shares_a_group(&index.state, own.target, its.target),
            CantAdopt::NotBeside,
        ),
        (
            own.is_sandboxed && !is_in_its_sandbox,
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
