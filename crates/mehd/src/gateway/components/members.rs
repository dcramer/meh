mod requests;
#[cfg(test)]
mod tests;

use crate::gateway::{
    Result, Step,
    shared::access::{Caller, not_itself},
};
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
