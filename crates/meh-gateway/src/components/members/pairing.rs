use super::{State, join_requests};
use crate::{
    GatewayError, Result, Step, View,
    shared::{
        access::{is_in, may_answer, not_known},
        devices::another_name,
    },
};
use meh_daemon_common::random_token::random_token;
use meh_link::{
    api::{
        Hidden, Index, Scope, WorkerInfo,
        members::{FinishPairing, NewCode, PairingFinished, PairingStarted, StartPairing},
    },
    pairing::{
        Attempt, CODE_LIFETIME_MS, Code, DeviceKind, Introduction, Offer, PairError, Welcome,
    },
    shared,
    trust_alert::TrustAlert,
};
use meh_proto::id::DeviceId;
use std::collections::HashMap;

struct Open {
    offer: Offer,
    by: Option<DeviceId>,
    only: Option<DeviceKind>,
    typed_for: Option<DeviceId>,
}

#[derive(Default)]
pub struct Codes {
    open: Option<Open>,
    attempts: HashMap<String, Attempt>,
}

impl Codes {
    fn opens(&mut self, open: Open) {
        self.open = Some(open);
        self.attempts.clear();
    }

    pub fn is_typed_for(&self, device: DeviceId) -> bool {
        let typed_for = self.open.as_ref().and_then(|open| open.typed_for);
        typed_for == Some(device)
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

pub struct Tried {
    attempt: Attempt,
    by: Option<DeviceId>,
    only: Option<DeviceKind>,
}

fn what_counts<'a>(view: &'a mut View) -> Result<&'a mut Codes> {
    view.still_works()?;
    let open = view.mine::<State>().codes.open.as_ref();
    let by = open.ok_or(PairError::Expired)?.by;
    let still_may = |by| {
        let state = &view.index().state;
        is_in(state, by) && view.beyond_doubt(by).is_ok() && view.device_may(by, Scope::Admin)
    };
    if by.is_some_and(|by| !still_may(by)) {
        return Err(PairError::Expired.into());
    }
    Ok(&mut view.mine_mut::<State>().codes)
}

pub fn start(view: &mut View, asked: &StartPairing, now_ms: u64) -> Result<PairingStarted> {
    let codes = what_counts(view)?;
    let open = codes.open.as_mut().ok_or(PairError::Expired)?;
    let (attempt, message) = open.offer.answer(&asked.message, asked.own_code, now_ms)?;
    let pairing = random_token();
    codes.attempts.insert(pairing.clone(), attempt);
    Ok(PairingStarted { pairing, message })
}

pub fn tried(view: &mut View, pairing: &str) -> Result<Tried> {
    let codes = what_counts(view)?;
    let attempt = codes.attempts.remove(pairing).ok_or(PairError::Expired)?;
    let open = codes.open.as_ref().ok_or(PairError::Expired)?;
    Ok(Tried {
        attempt,
        by: open.by,
        only: open.only,
    })
}

pub fn finish(step: &mut Step, tried: Tried, asked: FinishPairing) -> Result<PairingFinished> {
    let Tried { attempt, by, only } = tried;
    let device = asked.introduction;
    let another = another_name(step.settings(), &device);
    let ours = step.access().identity();
    let welcome = Welcome {
        gateway: ours.gateway,
        key: ours.key,
        name: ours.name.clone(),
        you_are: another.clone(),
    };
    if device.kind == DeviceKind::Unknown {
        return Err(not_known());
    }
    let confirmation = attempt.accept(ours.certificate, &device, &asked.confirmation, &welcome)?;
    if let Some(name) = already_there(step.index(), asked.machine.as_deref()) {
        return Err(GatewayError::SetUpAlready(name));
    }
    if only.is_some_and(|only| only != device.kind) {
        let why = "that code is for a different kind of device. Get a new one from the app";
        return Err(GatewayError::Worker(why.into()));
    }
    let may_answer = may_answer(step.settings());
    let is_asked_about = match by {
        Some(by) => !may_answer.contains(&by),
        None => !may_answer.is_empty(),
    };
    step.log(format!(
        "paired the {} {}",
        kind_of(device.kind),
        device.name
    ));
    let (id, now_ms) = (device.id, step.now_ms());
    let name = another.unwrap_or_else(|| device.name.clone());
    step.edit(|state| {
        if state.devices.contains_key(&id) {
            return Err(GatewayError::Removed);
        }
        state.add_device(Introduction { name, ..device });
        if let Some(its) = state.devices.get_mut(&id).filter(|_| is_asked_about) {
            its.concerns.insert(TrustAlert::Joined, now_ms);
        }
        Ok(())
    })?;
    if is_asked_about {
        let concern = TrustAlert::Joined.name();
        tracing::warn!(device = %id, concern, "a device needs a look");
    }
    step.change(|its: &mut State| its.codes.close());
    join_requests::remove(step, id);
    Ok(PairingFinished {
        welcome,
        confirmation,
    })
}

pub fn make(
    view: &mut View,
    by: Option<DeviceId>,
    only: Option<DeviceKind>,
    now_ms: u64,
) -> NewCode {
    let code = Code::generate();
    let shown = Hidden(code.reveal().to_owned());
    let codes = &mut view.mine_mut::<State>().codes;
    codes.opens(Open {
        offer: Offer::new(code, now_ms),
        by,
        only,
        typed_for: None,
    });
    NewCode {
        code: shown,
        expires_ms: now_ms + CODE_LIFETIME_MS,
        addresses: addresses_of(&view.index().state, view.own()),
    }
}

pub fn takes(view: &mut View, by: DeviceId, code: Code, device: Option<DeviceId>, now_ms: u64) {
    let codes = &mut view.mine_mut::<State>().codes;
    codes.opens(Open {
        offer: Offer::from_device(code, now_ms),
        by: Some(by),
        only: None,
        typed_for: device,
    });
}

pub fn offers(view: &mut View, code: Code, now_ms: u64) {
    let codes = &mut view.mine_mut::<State>().codes;
    codes.opens(Open {
        offer: Offer::new(code, now_ms),
        by: None,
        only: None,
        typed_for: None,
    });
}

fn addresses_of(settings: &shared::State, own: DeviceId) -> Vec<String> {
    let its = settings.devices.get(&own);
    let reached = its.and_then(|device| device.gateway.as_ref());
    reached.map_or_else(Vec::new, |at| at.addresses.clone())
}

fn kind_of(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "device",
        DeviceKind::App => "app",
        DeviceKind::Phone => "phone",
        DeviceKind::Script => "script",
        DeviceKind::Unknown => "device of an unknown kind",
    }
}

fn already_there(index: &Index, machine: Option<&str>) -> Option<String> {
    let machine = machine?;
    let same = |info: &WorkerInfo| info.online && info.machine.as_deref() == Some(machine);
    let (id, _) = index.workers.iter().find(|(_, info)| same(info))?;
    let device = index.state.devices.get(id)?;
    Some(device.name.clone())
}
