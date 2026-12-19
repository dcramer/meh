mod requests;
#[cfg(test)]
mod tests;

use crate::gateway::{
    GatewayError, Result, Step,
    shared::{
        access::{Caller, not_itself},
        devices::is_the_same_computer,
    },
};
use meh_link::{api::members::ReplaceDevice, shared::setting::CantSet};
use meh_proto::id::DeviceId;

pub use requests::routes;

pub fn may_suspend(step: &Step, caller: &Caller, device: DeviceId) -> Result<()> {
    step.access().not_the_gateway(device)?;
    not_itself(caller.device(), device)?;
    step.beyond_doubt(caller)
}

pub fn may_settle(step: &Step, caller: &Caller, device: DeviceId) -> Result<()> {
    step.beyond_doubt(caller)?;
    not_itself(caller.device(), device)
}

pub fn may_remove(step: &Step, caller: &Caller, device: DeviceId) -> Result<()> {
    step.access().not_the_gateway(device)?;
    match caller.device() == device {
        true => Ok(()),
        false => step.beyond_doubt(caller),
    }
}

pub fn replace(step: &mut Step, caller: &Caller, asked: &ReplaceDevice) -> Result<()> {
    let ReplaceDevice { device, old } = *asked;
    step.access().not_the_gateway(old)?;
    step.beyond_doubt(caller)?;
    let devices = &step.settings().devices;
    let is_there = |id| devices.contains_key(id);
    match (is_there(&device), is_there(&old)) {
        (true, true) => {}
        (true, false) if step.is_gone(old) => return Ok(()),
        _ => return Err(CantSet::Gone("device").into()),
    }
    let name = |id| step.settings().device_name(id);
    let is_on = step.index().workers.get(&old).is_some_and(|its| its.online);
    if is_on || step.is_linked(old) {
        let why = format!("{} is online, so nothing can take its place", name(old));
        return Err(GatewayError::Worker(why.into()));
    }
    if !is_the_same_computer(step.index(), device, old) {
        let (device, old) = (name(device), name(old));
        let why = format!(
            "{device} isn't the same computer as {old}. If you don't use {old} any more, remove it"
        );
        return Err(GatewayError::Worker(why.into()));
    }
    step.replace(asked)
}
