mod knocking;
pub mod pairing;
mod questions;
mod receipts;
mod requests;
mod signing_in;
#[cfg(test)]
mod tests;

use crate::gateway::{
    GatewayError, Result, Step,
    base::Tx,
    shared::{
        access::{Caller, not_itself},
        devices::{is_on, is_the_same_computer, took_the_place_of},
    },
};
use meh_link::{api::members::ReplaceDevice, shared::setting::CantSet};
use meh_proto::id::DeviceId;

pub use knocking::tick;
pub use questions::{may_answer, questions};
pub use receipts::RECEIPT_KEYS;
pub use requests::{finish_pairing, make_code, routes, start_pairing, type_code};
pub use signing_in::{make_challenge, sign_in};

pub struct State {
    codes: pairing::Codes,
    knocks: knocking::Knocks,
    receipts: receipts::Receipts,
}

impl State {
    pub fn odd_sign_ins(&self, device: DeviceId) -> u32 {
        self.receipts.odd_in_a_row(device)
    }
}

#[cfg(test)]
impl State {
    pub fn holds(&self) -> (bool, std::collections::BTreeMap<DeviceId, String>) {
        (self.codes.is_open(), self.receipts.held())
    }
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        codes: pairing::Codes::default(),
        knocks: knocking::Knocks::default(),
        receipts: receipts::Receipts::load(tx)?,
    })
}

pub fn fit(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state.devices, &step.settings().devices);
    let is_suspended = |id| now.get(id).map(|device| device.suspended.is_some());
    let changed = before.iter().map(|(id, device)| {
        let (was, is) = (device.suspended.is_some(), is_suspended(id));
        let starts_afresh = is.is_none() || (was && is == Some(false));
        let is_out = is.is_none() || (!was && is == Some(true));
        (*id, starts_afresh, is_out)
    });
    let changed: Vec<_> = changed.collect();
    for (device, ..) in changed.iter().filter(|(_, afresh, _)| *afresh) {
        receipts::forget(step, *device)?;
    }
    if changed.iter().any(|(.., is_out)| *is_out) {
        step.change(|its: &mut State| its.codes.close());
    }
    Ok(())
}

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
        (true, false) if took_the_place_of(step, device, old)? => return Ok(()),
        _ => return Err(CantSet::Gone("device").into()),
    }
    let name = |id| step.settings().device_name(id);
    if is_on(step.index(), old) || step.is_linked(old) {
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
