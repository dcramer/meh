mod join_requests;
pub mod pairing;
mod questions;
mod requests;
mod signin_tokens;
mod signing_in;
#[cfg(test)]
mod tests;

use crate::{
    GatewayError, Result, Step, View,
    base::Tx,
    shared::{
        access::{Caller, may_answer, not_itself},
        devices::{is_on, is_the_same_computer, took_the_place_of},
        flags::{self, Raised},
    },
};
use meh_link::{
    api::{
        flags::{Evidence, Flag, Icon},
        members::ReplaceDevice,
    },
    shared::{Device, setting::CantSet},
    trust_alert::TrustAlert,
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub use join_requests::{
    expire as expire_join_requests, handle_wrong_code, mark_notified as mark_join_request_notified,
    unnotified as unnotified_join_requests,
};
pub use questions::questions;
pub use requests::routes;
#[cfg(test)]
pub use requests::{request_join, start_pairing};
pub use signin_tokens::RECEIPT_KEYS;

pub struct State {
    codes: pairing::Codes,
    join_requests: join_requests::JoinRequests,
    receipts: signin_tokens::Receipts,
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
        join_requests: join_requests::JoinRequests::default(),
        receipts: signin_tokens::Receipts::load(tx)?,
    })
}

fn is_over(step: &Step, device: DeviceId, before: &Device) -> Option<Raised> {
    if !before.concerns.contains_key(&TrustAlert::CopiedKey) {
        return None;
    }
    let evidence = || step.mine::<State>().receipts.signed_in_from(device);
    let (did, evidence) = match step.settings().devices.get(&device) {
        None => ("Removed", vec![]),
        Some(now) if now.concerns.contains_key(&TrustAlert::CopiedKey) => return None,
        Some(now) if now.suspended.is_some() => ("Blocked", evidence()),
        Some(_) => ("Ignored", evidence()),
    };
    Some(Raised {
        about: format!("key {device}"),
        goes_on: false,
        is_read: true,
        flag: Flag {
            title: format!("{}'s key was in two places", before.name),
            of: None,
            did: Some(did.to_owned()),
            icon: Icon::Key,
            on: device,
            thread: None,
            evidence,
            has_more: false,
        },
    })
}

pub fn copied_keys(view: &View) -> BTreeMap<DeviceId, Vec<Evidence>> {
    let receipts = &view.mine::<State>().receipts;
    let devices = view.index().state.devices.iter();
    let copied = devices.filter(|(_, its)| its.concerns.contains_key(&TrustAlert::CopiedKey));
    let each = copied.map(|(id, _)| (*id, receipts.signed_in_from(*id)));
    each.collect()
}

pub fn fit(step: &mut Step) -> Result<()> {
    let over = step.index().state.devices.iter();
    let over = over.filter_map(|(id, before)| is_over(step, *id, before));
    for raised in over.collect::<Vec<_>>() {
        flags::raise(step, raised)?;
    }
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
        signin_tokens::forget(step, *device)?;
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
    not_itself(caller.device(), device)?;
    if caller.device() != step.own() && !may_answer(step.settings()).contains(&caller.device()) {
        let why = "only a desktop app or phone with permission to change devices can answer that";
        return Err(GatewayError::Worker(why.into()));
    }
    Ok(())
}

pub fn may_turn_scope(step: &Step, caller: &Caller, device: DeviceId) -> Result<()> {
    step.access().not_the_gateway(device)?;
    not_itself(caller.device(), device)?;
    step.beyond_doubt(caller)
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
