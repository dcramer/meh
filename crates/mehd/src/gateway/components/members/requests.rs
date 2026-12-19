use super::{may_remove, may_settle, may_suspend, replace};
use crate::gateway::{
    Gateway, Keep, Result,
    shared::{access::Caller, api::Routes},
};
use meh_link::api::members::{
    Leave, RemoveDevice, ReplaceDevice, ResumeDevice, SettleQuestion, SuspendDevice,
};

pub fn routes() -> Routes {
    Routes::default()
        .on(suspend_device)
        .on(resume_device)
        .on(settle_question)
        .on(remove_device)
        .on(replace_device)
        .on(leave)
}

pub async fn suspend_device(gateway: Gateway, caller: Caller, asked: SuspendDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_suspend(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn resume_device(gateway: Gateway, caller: Caller, asked: ResumeDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_suspend(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn settle_question(
    gateway: Gateway,
    caller: Caller,
    asked: SettleQuestion,
) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_settle(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn remove_device(gateway: Gateway, caller: Caller, asked: RemoveDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_remove(step, &caller, asked.device)?;
            step.set(&asked)
        })
    })
}

pub async fn replace_device(gateway: Gateway, caller: Caller, asked: ReplaceDevice) -> Result<()> {
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            replace(step, &caller, &asked)
        })
    })
}

pub async fn leave(gateway: Gateway, caller: Caller, _: Leave) -> Result<()> {
    let device = caller.device();
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            may_remove(step, &caller, device)?;
            step.set(&RemoveDevice { device })
        })
    })
}
