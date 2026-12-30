use super::{State, last_active, see, set_push, set_rings};
use crate::{
    Gateway, Keep, Result, While, now_ms,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::notifications::{
    LastHere, RegisterPush, SayHere, SayWhatRings, SeeNotifications,
};

pub fn routes() -> Routes {
    Routes::default()
        .on(see_notifications)
        .on(say_here)
        .on(say_what_rings)
        .on(register_push)
}

pub async fn see_notifications(gateway: Gateway, _: Caller, _: SeeNotifications) -> Result<()> {
    gateway.with(|core| core.save(While::ItsTheGateway, Keep::Soon, see))
}

pub async fn say_here(gateway: Gateway, caller: Caller, asked: SayHere) -> Result<()> {
    let device = caller.device();
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().is_used(device, now_ms());
        let thread = asked.thread;
        let Some(thread) = thread.filter(|its| last_active::is_news(&view, device, *its)) else {
            return Ok(());
        };
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            let at_ms = step.now_ms();
            let last = LastHere {
                thread,
                device,
                at_ms,
            };
            last_active::keep(step, Some(last))
        })
    })
}

pub async fn say_what_rings(gateway: Gateway, caller: Caller, rings: SayWhatRings) -> Result<()> {
    let device = caller.device();
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            set_rings(step, device, Some(rings))
        })
    })
}

pub async fn register_push(gateway: Gateway, caller: Caller, asked: RegisterPush) -> Result<()> {
    let device = caller.device();
    let sandbox = asked.push.as_ref().map(|reg| reg.sandbox);
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            set_push(step, device, asked.push)
        })
    })?;
    tracing::info!(%device, ?sandbox, "updated phone push registration");
    Ok(())
}
