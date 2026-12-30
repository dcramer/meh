use super::{
    delivering,
    sending::{
        Passed, can_run_goal_command, check_artifact_start_capability, describes, long_enough_for,
        passes_if_its_there, passes_once_its_back,
    },
};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::Failed,
    components::{
        living_artifacts, permissions,
        threads::{self, NewQueuedMessage},
    },
    log_error, now_ms,
    shared::{
        access::Caller,
        api::{agent_is_on, isnt_expired, may_go_on},
    },
};
use meh_daemon_common::{blob_extraction::extract, thread_validation::validate_initial_message};
use meh_link::{
    api::{
        Commits, GatewayRequest, HeldMessage, Index, StartThread, Starting, WorkerInfo, agents,
        file_transfer::FileBundle, gateway_rpc, threads::StartedThread,
    },
    habitat::{HabitatKind, HabitatRequirement},
    placement::{self, PlacementError, PlacementErrorKind, PlacementRequest},
    rpc::{RpcError, RpcErrorKind, read},
    shared::Where,
};
use meh_proto::id::{DeviceId, MessageId, ThreadId};
use std::time::Duration;

const NOT_BELOW: &str = "a thread can only start below another one in its project";
const NOT_THERE_YET: &str = "the thread above it isn't there yet";

struct Goes {
    thread: ThreadId,
    device: DeviceId,
    is_new: bool,
    order: GatewayRequest,
    within: Duration,
}

pub fn is_below_another_project(index: &Index, start: &StartThread) -> bool {
    let above = start.parent.and_then(|parent| index.threads.get(&parent));
    above.is_some_and(|above| above.target != start.target)
}

fn placing(view: &View, start: &StartThread) -> Result<PlacementRequest> {
    Ok(PlacementRequest {
        target: start.target,
        habitat: wanted(view, start)?,
        is_below_another_project: is_below_another_project(view.index(), start),
    })
}

fn wanted(view: &View, start: &StartThread) -> Result<HabitatRequirement> {
    let (index, starts) = (view.index(), &view.mine::<threads::State>().starts);
    let its = |thread| {
        index
            .thread_habitat(thread)
            .or_else(|| starts.lives_in(thread))
    };
    if let Some(known) = its(start.id) {
        return Ok(HabitatRequirement::Exactly(known));
    }
    match start.parent {
        Some(_) if is_below_another_project(index, start) => Ok(HabitatRequirement::DEFAULT),
        Some(above) => {
            let its = its(above).map(HabitatRequirement::Exactly);
            its.ok_or_else(|| RpcError::from(NOT_THERE_YET).into())
        }
        None => Ok(start.habitat_requirement()),
    }
}

fn places(
    core: &mut Core,
    mut start: StartThread,
    from: Option<Commits>,
    parcel: Option<FileBundle>,
) -> Result<Goes> {
    let view = core.view();
    view.still_works()?;
    let index = view.index();
    let extension = match &start.on {
        Where::Tag { tag } => placement::wanted_by(tag, &index.state),
        Where::Anywhere | Where::Computer { .. } => None,
    };
    let listed = index.threads.get(&start.id);
    let known = match listed {
        Some(listed) => Some(listed.worker),
        None => {
            if let Some(parent) = start.parent {
                isnt_expired(&view, parent)?;
            }
            let starts = &view.mine::<threads::State>().starts;
            let above = start.parent.filter(|id| !index.threads.contains_key(id));
            above.map_or(Ok(None), |above| starts.placed_on(above))?;
            starts.placed_on(start.id)?
        }
    };
    let placing = placing(&view, &start)?;
    let habitat_on = |device| {
        placing
            .habitat
            .resolve_for(&index.state, start.target, device)
    };
    let is_person = start.sender.is_none() && start.artifact.is_none();
    let artifact_tainted = match start.artifact.as_ref() {
        Some(origin) => {
            let (summary, sandbox_tainted, _) =
                view.read(|db| Ok(living_artifacts::load_routing_meta(db, origin.artifact)))??;
            if summary.archived_at_ms.is_some() {
                return Err(RpcError::from("archived artifact cannot send messages").into());
            }
            sandbox_tainted
        }
        None => false,
    };
    let check_artifact_start = |device: DeviceId, habitat: HabitatKind| -> Result<()> {
        if artifact_tainted && habitat != HabitatKind::Sandbox {
            return Err(
                RpcError::from("a sandboxed artifact can only start a sandboxed thread").into(),
            );
        }
        check_artifact_start_capability(index, device, start.artifact.as_ref())?;
        Ok(())
    };
    let (device, habitat) = match known {
        Some(device) => {
            if listed.is_none() {
                agent_is_on(&view, Some(device), start.profile)?;
            }
            let habitat = habitat_on(device);
            can_run_goal_command(index, device, &start.content, is_person)?;
            check_artifact_start(device, habitat)?;
            (device, habitat)
        }
        None => {
            let device = picks(&view, &start).map_err(RpcError::from)?;
            let habitat = habitat_on(device);
            can_run_goal_command(index, device, &start.content, is_person)?;
            check_artifact_start(device, habitat)?;
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                if start.parent.is_some() {
                    permissions::set_subthread(step, start.id, true)?;
                }
                threads::goes_to(step, start.id, device, (start.parent, habitat))?;
                threads::start_goes(step, start.id, device, start.message)
            })?;
            (device, habitat)
        }
    };
    let mut view = core.view();
    view.mine_mut::<threads::State>().starts.begins(start.id);
    start.choice = agents::resolved(view.index(), device, start.profile, start.choice);
    start.on = Where::Computer { id: device };
    start.habitat = Some(habitat);
    Ok(Goes {
        thread: start.id,
        device,
        is_new: known.is_none(),
        within: long_enough_for(parcel.as_ref()),
        order: ordered(
            habitat,
            gateway_rpc::Start {
                start: Box::new(start),
                from,
                extension,
                parcel,
                in_another_project: placing.is_below_another_project,
                automation: None,
            },
        ),
    })
}

fn ordered(habitat: HabitatKind, start: gateway_rpc::Start) -> GatewayRequest {
    match habitat {
        HabitatKind::Worktree => start.into(),
        HabitatKind::Sandbox | HabitatKind::Unknown => gateway_rpc::StartInSandbox { start }.into(),
    }
}

fn has_answered(core: &mut Core, placed: &Goes, passed: Passed) -> Result<DeviceId> {
    let Goes {
        thread,
        device,
        is_new,
        ..
    } = *placed;
    let mut view = core.view();
    let starts = &mut view.mine_mut::<threads::State>().starts;
    let is_the_last = starts.has_ended(thread);
    let (is_deleted, didnt_start) = match &passed.answer {
        Err(GatewayError::Worker(why)) if why.kind == RpcErrorKind::Gone => (true, false),
        Err(GatewayError::Worker(_)) => (false, is_the_last),
        Err(_) => (false, is_the_last && is_new && !passed.may_have_arrived),
        Ok(_) => (false, false),
    };
    if is_deleted {
        let noted = core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::are_deleted(step, [thread])
        });
        log_error("couldn't note that a thread was deleted", noted);
    }
    if didnt_start {
        let noted = core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::didnt_start(step, thread)
        });
        log_error("couldn't note that a thread didn't start", noted);
    }
    read::<gateway_rpc::Start>(passed.answer?)?;
    Ok(device)
}

pub async fn starts(
    gateway: &Gateway,
    by: Option<DeviceId>,
    start: StartThread,
    from: Option<Commits>,
    parcel: Option<FileBundle>,
) -> Result<DeviceId> {
    let goes = gateway.with(|core| places(core, start, from, parcel))?;
    let (device, order) = (goes.device, goes.order.clone());
    let passed = passes_once_its_back(gateway, by, device, order, goes.within).await;
    gateway.with(|core| has_answered(core, &goes, passed))
}

pub async fn start_thread(
    gateway: Gateway,
    caller: Caller,
    start: StartThread,
) -> Result<StartedThread> {
    let prompt_source = start.prompt_source.clone();
    let (target, artifact) = gateway.with(|core| -> Result<_> {
        let view = core.view();
        let target = view.index().state.resolve_target(start.target);
        let artifact = match start.artifact {
            Some(origin) => {
                let (summary, _, _) =
                    view.read(|db| Ok(living_artifacts::load_routing_meta(db, origin.artifact)))??;
                if summary.archived_at_ms.is_some() {
                    return Err(RpcError::from("archived artifact cannot send messages").into());
                }
                Some(meh_proto::living_artifact::ArtifactMessageOrigin {
                    artifact: origin.artifact,
                    name: summary.name,
                })
            }
            None => None,
        };
        Ok((target, artifact))
    })?;
    let is_person = artifact.is_none();
    let (thread, start) = (
        start.id,
        StartThread {
            target,
            sender: None,
            artifact,
            prompt_source: None,
            ..start
        },
    );
    validate_initial_message(&start.content, is_person).map_err(RpcError::from)?;
    gateway.with(|core| {
        let view = core.view();
        let above = start.parent.map(|parent| view.index().threads.get(&parent));
        if above.is_some_and(|above| above.is_none_or(|above| above.target != start.target)) {
            return Err(RpcError::from(NOT_BELOW).into());
        }
        core.act(&caller, Keep::Soon, |step| {
            step.log_anyway(format!("started thread {thread}"));
            Ok(())
        })
    })?;
    let device = starts_or_waits(&gateway, caller.device(), start).await?;
    if let Some((prompt_source, project)) = prompt_source.zip(target.project()) {
        let learned = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    state.remember_prompt_project(&prompt_source, project);
                    Ok(())
                })
            })
        });
        log_error("couldn't remember prompt project", learned);
    }
    Ok(StartedThread { thread, device })
}

async fn starts_or_waits(
    gateway: &Gateway,
    by: DeviceId,
    start: StartThread,
) -> Result<Option<DeviceId>> {
    let thread = start.id;
    let habitat = gateway.with(|core| {
        let view = core.view();
        if threads::is_starting(&view, thread) {
            return Ok(None);
        }
        let least = placement::surely_lives_in(view.index(), start.target, &start.on);
        Ok::<_, GatewayError>(Some(wanted(&view, &start)?.resolve(least)))
    })?;
    let Some(habitat) = habitat else {
        return Ok(None);
    };
    let start = StartThread {
        habitat: Some(habitat),
        ..start
    };
    let may_wait = start.may_wait && start.parent.is_none();
    let Some(message) = start.message.filter(|_| may_wait) else {
        return starts(gateway, Some(by), start, None, None).await.map(Some);
    };
    match starts(gateway, Some(by), start.clone(), None, None).await {
        Err(error) if comes_later(&error) => {
            let mut start = start;
            let mut content = std::mem::take(&mut start.content);
            describes(gateway, &mut content).await;
            let files = extract(&mut content, now_ms());
            let is_person = start.sender.is_none() && start.artifact.is_none();
            let written = NewQueuedMessage {
                by: is_person.then_some(by),
                from: None,
                artifact: start.artifact.clone(),
                asked_by: None,
                content,
                files,
                seen: Some(0),
                saw_earlier: true,
                reply_to: None,
            };
            gateway.with(|core| waits(core, start, message, written))?;
            Ok(None)
        }
        started => started.map(Some),
    }
}

fn comes_later(error: &GatewayError) -> bool {
    let is_none_there =
        |why: &RpcError| matches!(why.kind, RpcErrorKind::Unreachable | RpcErrorKind::TimedOut);
    error.is_off() || matches!(error, GatewayError::Worker(why) if is_none_there(why))
}

fn waits(
    core: &mut Core,
    start: StartThread,
    message: MessageId,
    written: NewQueuedMessage,
) -> Result<()> {
    let view = core.view();
    let thread = start.id;
    let is_there = view.index().threads.contains_key(&thread);
    if is_there || threads::is_starting(&view, thread) {
        return Ok(());
    }
    let on = view.mine::<threads::State>().starts.placed_on(thread)?;
    let starting = Starting {
        start,
        at_ms: now_ms(),
        on,
        sent: on.map(|_| message),
        has_begun: false,
    };
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        threads::holds_start(step, starting, message, written)
    })?;
    delivering::delivers(&mut core.view(), thread);
    Ok(())
}

fn picks(view: &View, start: &StartThread) -> std::result::Result<DeviceId, PlacementError> {
    let model = Some(&*start.choice.model);
    let placing = placing(view, start).map_err(|error| error.to_string())?;
    placement::pick_in_or_wait_for_a_sign_in(view.index(), placing, start.profile, model, &start.on)
}

fn could_be(start: &StartThread, id: DeviceId) -> bool {
    match start.on {
        Where::Computer { id: only } => id == only,
        Where::Tag { .. } | Where::Anywhere => true,
    }
}

fn waits_for_one_to_get_ready(view: &View, start: &StartThread) -> bool {
    let mut workers = view.index().workers.iter();
    workers.any(|(id, info)| info.online && info.is_getting_ready && could_be(start, *id))
}

pub fn waits_for_a_check(view: &View, start: &StartThread) -> bool {
    let Ok(wanted) = wanted(view, start) else {
        return false;
    };
    let state = &view.index().state;
    let is_for_one =
        |id: &DeviceId| wanted.resolve_for(state, start.target, *id) == HabitatKind::Sandbox;
    let mut workers = view.index().workers.iter();
    let is_checking = |(id, info): (&DeviceId, &WorkerInfo)| {
        let checks_for_sandboxes = info.is_checking_for_sandboxes() && is_for_one(id);
        let is_unsure =
            checks_for_sandboxes || placement::waits_for_its_gpu(view.index(), start, *id);
        info.online && could_be(start, *id) && is_unsure
    };
    workers.any(is_checking)
        && matches!(picks(view, start), Err(why) if why.why == PlacementErrorKind::Offline)
}

pub fn can_start(view: &View, thread: ThreadId) -> bool {
    let its = threads::starting(view, thread);
    let its = its.filter(|_| threads::next_to_start(view, thread).is_some());
    its.is_some_and(|its| match its.on {
        _ if may_go_on(view, thread).is_err() => true,
        Some(on) => view.has_said_hello(on),
        None => match picks(view, &its.start) {
            Ok(on) => !view.index().workers[&on].is_getting_ready,
            Err(why) => {
                why.why != PlacementErrorKind::Offline
                    && !waits_for_one_to_get_ready(view, &its.start)
            }
        },
    })
}

struct Begins {
    first: HeldMessage,
    by: DeviceId,
    goes: Goes,
    was_tried: bool,
}

fn next_start(core: &mut Core, thread: ThreadId) -> std::result::Result<Option<Begins>, Failed> {
    let view = core.view();
    let its = threads::starting(&view, thread).filter(|_| can_start(&view, thread));
    let Some((its, first)) = its.zip(threads::next_to_start(&view, thread)) else {
        return Ok(None);
    };
    let Some(attached) = threads::load_attachments(&view, &first) else {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::mark_not_sent(step, &first, delivering::cant_be_read())
        })?;
        return Ok(None);
    };
    let (by, was_tried) = (first.by.unwrap_or(view.own()), its.on.is_some());
    let start = StartThread {
        content: delivering::whole(&first, &attached),
        artifact: first.artifact.clone(),
        message: Some(first.id),
        ..its.start
    };
    match places(core, start, None, None) {
        Ok(goes) => Ok(Some(Begins {
            first,
            by,
            goes,
            was_tried,
        })),
        Err(error) => {
            ended_with(core, thread, &first, was_tried, Err(error))?;
            Ok(None)
        }
    }
}

pub async fn starts_it(gateway: &Gateway, thread: ThreadId) -> std::result::Result<bool, Failed> {
    if let Some(begins) = gateway.with(|core| next_start(core, thread))? {
        let Begins {
            first,
            by,
            goes,
            was_tried,
        } = begins;
        let (device, order) = (goes.device, goes.order.clone());
        let passed = passes_if_its_there(gateway, Some(by), device, order, goes.within).await;
        gateway.with(|core| {
            let started = has_answered(core, &goes, passed);
            ended_with(core, thread, &first, was_tried, started)
        })?;
    }
    Ok(!gateway.with(|core| threads::is_starting(&core.view(), thread)))
}

fn ended_with(
    core: &mut Core,
    thread: ThreadId,
    first: &HeldMessage,
    was_tried: bool,
    started: Result<DeviceId>,
) -> std::result::Result<(), Failed> {
    let view = core.view();
    let is_placed = view.mine::<threads::State>().starts.placed_on(thread);
    let saves = |core: &mut Core, does: &mut dyn FnMut(&mut Step) -> Result<()>| {
        core.save(While::ItMoves, Keep::ForSure, |step| does(step))
    };
    match (started, is_placed) {
        (_, Err(_)) => {
            saves(core, &mut |step| threads::forget(step, thread))?;
            Ok(())
        }
        (Ok(_), _) => {
            saves(core, &mut |step| {
                threads::has_begun(step, thread)?;
                match !was_tried {
                    true => threads::settle_delivery(step, first),
                    false => Ok(()),
                }
            })?;
            Ok(())
        }
        (Err(error), is_placed) => {
            let never_went = matches!(is_placed, Ok(None));
            let why = delivering::for_good(&error).filter(|_| !error.is_off());
            saves(core, &mut |step| {
                if never_went {
                    threads::start_never_went(step, thread)?;
                }
                match why.clone() {
                    Some(why) => threads::mark_not_sent(step, first, why),
                    None => Ok(()),
                }
            })?;
            match why.is_some() || comes_later(&error) {
                true => Ok(()),
                false => Err(error.into()),
            }
        }
    }
}
