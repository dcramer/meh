use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{notifications, threads},
    shared::access::Caller,
};
use meh_link::api::{
    ThreadCommand, gateway_rpc, panel_unseen::MarkPanelSeen, read_with, threads::ReadThread,
};
use meh_proto::id::{DeviceId, ThreadId};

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
        view.send(device, gateway_rpc::Thread::new(thread, command));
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

pub async fn see_in_panel(gateway: Gateway, _: Caller, asked: MarkPanelSeen) -> Result<()> {
    let MarkPanelSeen { thread, what } = asked;
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::is_seen(step, thread, &what)
        })
    })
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
