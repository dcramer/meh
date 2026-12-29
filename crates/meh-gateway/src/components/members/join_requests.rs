use super::State;
use crate::{Result, Step, View};
use meh_link::api::{
    News,
    members::{Knock, Knocked, Waiting},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const MAX_PENDING: usize = 3;
const MAX_NAME_LEN: usize = 64;
const REQUEST_TTL: Duration = Duration::from_secs(8);
const REJECTION_COOLDOWN: Duration = Duration::from_secs(10 * 60);

struct PendingRequest {
    waiting: Waiting,
    last_seen_ms: u64,
    notified: bool,
}

#[derive(Default)]
pub struct JoinRequests {
    pending: Vec<PendingRequest>,
    cooldown_until_ms: u64,
}

impl JoinRequests {
    fn waiting(&self) -> Vec<Waiting> {
        self.pending
            .iter()
            .map(|entry| entry.waiting.clone())
            .collect()
    }

    fn find_mut(&mut self, device: DeviceId) -> Option<&mut PendingRequest> {
        self.pending
            .iter_mut()
            .find(|entry| entry.waiting.device == device)
    }

    fn expire(&mut self, now_ms: u64) {
        let ttl_ms = REQUEST_TTL.as_millis() as u64;
        self.pending
            .retain(|entry| now_ms.saturating_sub(entry.last_seen_ms) <= ttl_ms);
    }
}

fn sanitize_name(name: &str) -> String {
    let name = name.chars().filter(|ch| !ch.is_control());
    let name: String = name.take(MAX_NAME_LEN).collect();
    match name.trim() {
        "" => "A device".to_owned(),
        name => name.to_owned(),
    }
}

fn update(view: &mut View, apply: impl FnOnce(&mut JoinRequests)) {
    apply(&mut view.mine_mut::<State>().join_requests);
    let waiting = view.mine::<State>().join_requests.waiting();
    if view.index().waiting != waiting {
        view.show(News::Waiting { waiting });
    }
}

pub fn handle(view: &mut View, request: Knock, now_ms: u64) -> Result<Knocked> {
    view.still_works()?;
    let Knock { device, name } = request;
    if now_ms < view.mine::<State>().join_requests.cooldown_until_ms {
        return Ok(Knocked::TurnedAway);
    }
    if view.index().state.devices.contains_key(&device) {
        return Ok(Knocked::Heard);
    }
    update(view, |requests| {
        requests.expire(now_ms);
        if let Some(entry) = requests.find_mut(device) {
            entry.last_seen_ms = now_ms;
        } else if requests.pending.len() < MAX_PENDING {
            requests.pending.push(PendingRequest {
                waiting: Waiting {
                    device,
                    name: sanitize_name(&name),
                    since_ms: now_ms,
                    typed_wrong: 0,
                },
                last_seen_ms: now_ms,
                notified: false,
            });
        }
    });
    Ok(Knocked::Heard)
}

pub fn expire(view: &mut View, now_ms: u64) {
    update(view, |requests| requests.expire(now_ms));
}

pub fn unnotified(view: &View) -> Vec<DeviceId> {
    let pending = view.mine::<State>().join_requests.pending.iter();
    pending
        .filter(|entry| !entry.notified)
        .map(|entry| entry.waiting.device)
        .collect()
}

pub fn mark_notified(view: &mut View, device: DeviceId) {
    if let Some(entry) = view.mine_mut::<State>().join_requests.find_mut(device) {
        entry.notified = true;
    }
}

pub fn handle_wrong_code(view: &mut View, device: DeviceId) {
    if !view.mine::<State>().codes.is_typed_for(device) {
        return;
    }
    view.mine_mut::<State>().codes.close();
    update(view, |requests| {
        if let Some(entry) = requests.find_mut(device) {
            entry.waiting.typed_wrong += 1;
        }
    });
}

pub fn remove(step: &mut Step, device: DeviceId) {
    let mut waiting = step.index().waiting.clone();
    if !waiting.iter().any(|entry| entry.device == device) {
        return;
    }
    waiting.retain(|entry| entry.device != device);
    step.change(move |state: &mut State| {
        state
            .join_requests
            .pending
            .retain(|entry| entry.waiting.device != device)
    });
    step.show(News::Waiting { waiting });
}

pub fn reject(step: &mut Step, device: DeviceId) {
    let cooldown_until_ms = step.now_ms() + REJECTION_COOLDOWN.as_millis() as u64;
    let mut waiting = step.index().waiting.iter();
    if let Some(entry) = waiting.find(|entry| entry.device == device) {
        step.log_anyway(format!("turned away {}", entry.name));
        step.change(move |state: &mut State| {
            state.join_requests.cooldown_until_ms = cooldown_until_ms
        });
        remove(step, device);
    }
}
