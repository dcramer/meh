use crate::gateway::{
    Gateway, GatewayError, Keep, Result, Step, While,
    components::{
        notifications::{self, ItsDevice},
        threads,
    },
    shared::access::Caller,
};
use meh_link::api::{News, ThreadCommand, order, read_with};
use meh_proto::id::{DeviceId, ThreadId};
use std::time::Duration;
use tokio::task::JoinSet;
use tracing::Instrument;

const HEARS_WITHIN: Duration = Duration::from_secs(2 * 60);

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
        let device = listed.worker;
        let its_device = match unread.is_none() || step.is_linked(device) {
            true => ItsDevice::Hears,
            false => ItsDevice::IsOff,
        };
        notifications::read(step, thread, its_device)?;
        if its_device == ItsDevice::IsOff {
            let mut listed = Box::new(listed.clone());
            (listed.summary.unread, listed.summary.unread_because) = (None, None);
            threads::put(step.tx(), thread, &listed)?;
            step.show(News::Thread { thread, listed });
        } else if unread.is_some() {
            unheard.push(Unheard {
                device,
                thread,
                upto,
            });
        }
    }
    Ok(unheard)
}

pub async fn hear(gateway: &Gateway, caller: &Caller, unheard: Vec<Unheard>) {
    let mut hearing = JoinSet::new();
    for its in unheard {
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let Unheard {
            device,
            thread,
            upto,
        } = its;
        let hears = async move {
            let command = ThreadCommand::Read { upto }.into();
            let read = order::Thread {
                thread,
                command,
                parcel: None,
            }
            .into();
            let asked = gateway.ask_device(&caller, device, None, read, HEARS_WITHIN);
            let _ = asked.await;
        };
        hearing.spawn(hears.in_current_span());
    }
    hearing.join_all().await;
}

pub async fn read_thread(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    upto: u64,
) -> Result<()> {
    let unheard = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let below = read_with(step.index(), thread).into_iter();
            let below = below.filter(|(id, _)| *id != thread);
            let all: Vec<_> = [(thread, upto)].into_iter().chain(below).collect();
            read(step, &all)
        })
    })?;
    hear(gateway, caller, unheard).await;
    Ok(())
}
