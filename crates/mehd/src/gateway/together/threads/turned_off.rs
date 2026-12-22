use super::{
    delivering::{delivers, starts_what_waits},
    sending::GIVES_UP_AFTER,
};
use crate::gateway::{
    Gateway, Result, View,
    base::work::Did,
    components::threads::{self, tells_each},
    shared::api::{agent_is_on, may_go_on},
};
use meh_link::{
    api::{Starting, ThreadCommand, order, work::Kind},
    shared::Where,
};
use meh_proto::{
    extension::API,
    id::{DeviceId, ThreadId},
};

pub fn may_start(view: &View, its: &Starting) -> Result<()> {
    let only = match its.start.on {
        Where::Computer { id } => Some(id),
        Where::Anywhere | Where::Tag { .. } => None,
    };
    agent_is_on(view, its.on.or(only), its.start.profile)
}

pub fn is_off(view: &View, thread: ThreadId) -> bool {
    match threads::starting(view, thread) {
        Some(its) => may_start(view, &its).is_err(),
        None => may_go_on(view, thread).is_err(),
    }
}

pub fn refuses_what_waits(view: &mut View) {
    starts_what_waits(view);
    let all = threads::with_held(view).into_iter();
    let off: Vec<_> = all.filter(|thread| is_off(view, *thread)).collect();
    for thread in off {
        delivers(view, thread);
    }
}

fn stops_it(view: &View, thread: ThreadId) -> Option<ThreadCommand> {
    let its = view.index().threads.get(&thread)?;
    may_go_on(view, thread).err()?;
    match its.status.is_busy() {
        true => Some(ThreadCommand::Interrupt),
        false => {
            let ends = its.status.ends_its_pause_by_itself();
            ends.then_some(ThreadCommand::DontResume { until_ms: None })
        }
    }
}

fn still_going(view: &View, on: DeviceId) -> Vec<(ThreadId, ())> {
    let threads = threads::threads_of(view.index(), on).into_iter();
    let going = threads.filter(|thread| stops_it(view, *thread).is_some());
    going.map(|thread| (thread, ())).collect()
}

pub fn stops_there(view: &mut View, on: DeviceId) {
    let stops_them_itself = view.links_as(on).knows_extensions >= API;
    if !stops_them_itself && !still_going(view, on).is_empty() {
        threads::hears_it(view, Kind::TurnedOff, on, stops_all);
    }
}

async fn stops_all(gateway: Gateway, on: DeviceId) -> Did {
    let (own, going) = gateway.with(|core| {
        let view = core.view();
        (view.own(), still_going(&view, on))
    });
    let order = |thread, (): &()| {
        let stops = gateway.with(|core| stops_it(&core.view(), thread));
        let order = stops.map(|command| order::Thread::new(thread, command).into());
        Ok(order.map(|order| (order, GIVES_UP_AFTER)))
    };
    tells_each(&gateway, (Some(own), on), going, order, |_, ()| Ok(())).await
}
