use crate::gateway::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{notifications, threads},
    shared::{
        access::Caller,
        api::{tells, where_it_runs},
    },
};
use meh_link::api::{
    ThreadCommand, order, read_with,
    threads::{AsksAThread as _, MarkUnread, ReadThread},
};
use meh_proto::id::{DeviceId, ThreadId};
use std::time::Duration;

const MARKS_WITHIN: Duration = Duration::from_secs(2 * 60);

pub struct Unheard {
    device: DeviceId,
    thread: ThreadId,
    upto: u64,
}

pub fn read(step: &mut Step, upto: &[(ThreadId, u64)]) -> Result<Vec<Unheard>> {
    let mut unheard = vec![];
    for (thread, upto) in upto.iter().copied() {
        let listed = step.index().threads.get(&thread);
        let listed = listed.ok_or(GatewayError::NoThread)?;
        let unread = listed.summary.unread;
        if unread.is_some_and(|unread| unread > upto) {
            continue;
        }
        notifications::read(step, thread)?;
        if unread.is_some() {
            threads::is_read(step, thread, upto)?;
            unheard.push(Unheard {
                device: listed.worker,
                thread,
                upto,
            });
        }
    }
    Ok(unheard)
}

pub fn hear(view: &mut View, unheard: Vec<Unheard>) {
    for Unheard {
        device,
        thread,
        upto,
    } in unheard
    {
        let command = ThreadCommand::Read { upto };
        view.send(device, order::Thread::new(thread, command));
    }
}

pub fn hears_what_it_missed(view: &mut View, device: DeviceId) {
    let owed = threads::owed_reads(view, device).into_iter();
    let unheard = owed.map(|(thread, upto)| Unheard {
        device,
        thread,
        upto,
    });
    let unheard = unheard.collect();
    hear(view, unheard);
}

pub async fn read_thread(gateway: Gateway, _: Caller, asked: ReadThread) -> Result<()> {
    let ReadThread { thread, upto } = asked;
    gateway.with(|core| {
        let unheard = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let below = read_with(step.index(), thread).into_iter();
            let below = below.filter(|(id, _)| *id != thread);
            let all: Vec<_> = [(thread, upto)].into_iter().chain(below).collect();
            read(step, &all)
        })?;
        hear(&mut core.view(), unheard);
        Ok(())
    })
}

pub async fn mark_unread(gateway: Gateway, caller: Caller, asked: MarkUnread) -> Result<()> {
    let thread = asked.thread;
    let device = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let is_archived = view.index().threads[&thread].summary.archived.is_some();
        if !is_archived && !view.is_linked(device) {
            let name = view.index().state.device_name(device);
            return Err(GatewayError::Offline(name));
        }
        let is_done = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::owes_no_read(step, thread)?;
            notifications::put_back(step, thread)
        })?;
        Result::Ok((!is_done).then_some(device))
    })?;
    let Some(device) = device else { return Ok(()) };
    let command = asked.command();
    let what = order::Thread::new(thread, command).into();
    let told = tells(&gateway, &caller, device, what, MARKS_WITHIN);
    told.await.map(drop)
}
