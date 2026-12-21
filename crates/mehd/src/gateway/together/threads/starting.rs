use super::sending::{Passed, long_enough_for, may_get, passes_once_its_back};
use crate::{
    desk::extensions::wanted_by,
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, While, components::threads,
        shared::access::Caller,
    },
    log_error,
};
use meh_link::{
    answer::{Failure, FailureKind, read},
    api::{Commits, StartThread, agents, order, parcels::Parcel, threads::StartedThread},
    place,
    shared::Where,
};
use meh_proto::id::{DeviceId, ThreadId};

const NOT_BELOW: &str = "a thread can only start below another one in its project";

struct Placed {
    device: DeviceId,
    is_new: bool,
    extension: Option<String>,
}

fn places(core: &mut Core, start: &StartThread, parcel: Option<&Parcel>) -> Result<Placed> {
    let view = core.view();
    view.still_works()?;
    let index = view.index();
    let extension = match &start.on {
        Where::Tag { tag } => wanted_by(tag, &index.state),
        Where::Anywhere | Where::Computer { .. } => None,
    };
    let listed = index.threads.get(&start.id);
    let known = match listed {
        Some(listed) => Some(listed.worker),
        None => {
            let starts = &view.mine::<threads::State>().starts;
            let above = start.parent.filter(|id| !index.threads.contains_key(id));
            above.map_or(Ok(None), |above| starts.placed_on(above))?;
            starts.placed_on(start.id)?
        }
    };
    let device = match known {
        Some(device) => {
            may_get(index, device, parcel)?;
            device
        }
        None => {
            let picked = place::pick_or_wait_for_a_sign_in(
                index,
                start.project,
                start.profile,
                Some(&start.choice.model),
                &start.on,
            );
            let device = picked.map_err(Failure::from)?;
            may_get(index, device, parcel)?;
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                threads::goes_to(step, start.id, device, start.parent)
            })?;
            device
        }
    };
    let mut view = core.view();
    view.mine_mut::<threads::State>().starts.begins(start.id);
    Ok(Placed {
        device,
        is_new: known.is_none(),
        extension,
    })
}

fn ended(core: &mut Core, thread: ThreadId, placed: &Placed, passed: &Passed) {
    let mut view = core.view();
    let starts = &mut view.mine_mut::<threads::State>().starts;
    let is_the_last = starts.has_ended(thread);
    let didnt_start = match &passed.answer {
        Err(GatewayError::Worker(why)) if why.kind == FailureKind::Gone => {
            let noted = core.save(While::ItMoves, Keep::ForSure, |step| {
                threads::are_deleted(step, &[(thread, placed.device)])
            });
            log_error("couldn't note that a thread was deleted", noted);
            return;
        }
        Err(GatewayError::Worker(_)) => is_the_last,
        Err(_) => is_the_last && placed.is_new && !passed.may_have_arrived,
        Ok(_) => false,
    };
    if didnt_start {
        let noted = core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::didnt_start(step, thread)
        });
        log_error("couldn't note that a thread didn't start", noted);
    }
}

pub async fn starts(
    gateway: &Gateway,
    by: Option<&Caller>,
    mut start: StartThread,
    from: Option<Commits>,
    parcel: Option<Parcel>,
) -> Result<DeviceId> {
    let thread = start.id;
    let mut placed = gateway.with(|core| {
        let placed = places(core, &start, parcel.as_ref())?;
        let view = core.view();
        start.choice = agents::resolved(
            view.index(),
            placed.device,
            start.profile,
            start.choice.clone(),
        );
        Result::Ok(placed)
    })?;
    let device = placed.device;
    start.on = Where::Computer { id: device };
    let within = long_enough_for(parcel.as_ref());
    let order = order::Start {
        start: Box::new(start),
        from,
        extension: placed.extension.take(),
        parcel,
    };
    let passed = passes_once_its_back(
        gateway,
        by.map(Caller::device),
        device,
        order.into(),
        within,
        |_| true,
    )
    .await;
    gateway.with(|core| ended(core, thread, &placed, &passed));
    read::<order::Start>(passed.answer?)?;
    Ok(device)
}

pub async fn start_thread(
    gateway: Gateway,
    caller: Caller,
    start: StartThread,
) -> Result<StartedThread> {
    let (thread, start) = (
        start.id,
        StartThread {
            sender: None,
            ..start
        },
    );
    gateway.with(|core| {
        let view = core.view();
        let above = start.parent.map(|parent| view.index().threads.get(&parent));
        if above.is_some_and(|above| above.is_none_or(|above| above.project != start.project)) {
            return Err(Failure::from(NOT_BELOW).into());
        }
        core.act(&caller, Keep::Soon, |step| {
            step.log_anyway(format!("started thread {thread}"));
            Ok(())
        })
    })?;
    let device = starts(&gateway, Some(&caller), start, None, None).await?;
    let device = Some(device);
    Ok(StartedThread { thread, device })
}
