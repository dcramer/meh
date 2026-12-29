use super::{
    delivering::{delivers, starts_what_waits},
    sending::GIVES_UP_AFTER,
};
use crate::{
    Gateway, View,
    base::work::Did,
    components::threads::{self, dispatch_each},
    shared::api::may_go_on,
};
use meh_link::api::{ThreadCommand, background_jobs::JobKind, gateway_rpc};
use meh_proto::id::{DeviceId, ThreadId};

pub fn refuses_what_waits(view: &mut View) {
    starts_what_waits(view);
    let all = threads::threads_needing_delivery(view).into_iter();
    let off: Vec<_> = all
        .filter(|thread| may_go_on(view, *thread).is_err())
        .collect();
    for thread in off {
        delivers(view, thread);
    }
}

fn stops_it(view: &View, thread: ThreadId) -> Option<ThreadCommand> {
    let its = view.index().threads.get(&thread)?;
    may_go_on(view, thread).err()?;
    match its.status.is_busy() {
        true => Some(ThreadCommand::Stop),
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
    if !view.links_as(on).stops_agents_itself() && !still_going(view, on).is_empty() {
        threads::schedule_device_job_after_hello(view, JobKind::TurnedOff, on, stops_all);
    }
}

async fn stops_all(gateway: Gateway, on: DeviceId) -> Did {
    let (own, going) = gateway.with(|core| {
        let view = core.view();
        (view.own(), still_going(&view, on))
    });
    let order = |thread, (): &()| {
        let stops = gateway.with(|core| stops_it(&core.view(), thread));
        let order = stops.map(|command| gateway_rpc::Thread::new(thread, command).into());
        Ok(order.map(|order| (order, GIVES_UP_AFTER)))
    };
    dispatch_each(&gateway, (Some(own), on), going, order, |_, ()| Ok(())).await
}
