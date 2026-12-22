use super::State;
use crate::gateway::{Result, Step, View};
use meh_link::api::{
    News,
    members::{Knock, Knocked, Waiting},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const MOST: usize = 3;
const LONGEST_NAME: usize = 64;
const STAYS: Duration = Duration::from_secs(8);
const QUIET: Duration = Duration::from_secs(10 * 60);

struct AtTheDoor {
    is: Waiting,
    heard_ms: u64,
    rang: bool,
}

#[derive(Default)]
pub struct Knocks {
    all: Vec<AtTheDoor>,
    quiet_until_ms: u64,
}

impl Knocks {
    fn waiting(&self) -> Vec<Waiting> {
        self.all.iter().map(|it| it.is.clone()).collect()
    }

    fn at(&mut self, device: DeviceId) -> Option<&mut AtTheDoor> {
        self.all.iter_mut().find(|it| it.is.device == device)
    }

    fn forgets(&mut self, now_ms: u64) {
        let longest = STAYS.as_millis() as u64;
        self.all
            .retain(|it| now_ms.saturating_sub(it.heard_ms) <= longest);
    }
}

fn readable(name: &str) -> String {
    let name = name.chars().filter(|letter| !letter.is_control());
    let name: String = name.take(LONGEST_NAME).collect();
    match name.trim() {
        "" => "A device".to_owned(),
        name => name.to_owned(),
    }
}

fn change(view: &mut View, change: impl FnOnce(&mut Knocks)) {
    change(&mut view.mine_mut::<State>().knocks);
    let waiting = view.mine::<State>().knocks.waiting();
    if view.index().waiting != waiting {
        view.show(News::Waiting { waiting });
    }
}

pub fn knock(view: &mut View, asked: Knock, now_ms: u64) -> Result<Knocked> {
    view.still_works()?;
    let Knock { device, name } = asked;
    if now_ms < view.mine::<State>().knocks.quiet_until_ms {
        return Ok(Knocked::TurnedAway);
    }
    if view.index().state.devices.contains_key(&device) {
        return Ok(Knocked::Heard);
    }
    change(view, |knocks| {
        knocks.forgets(now_ms);
        if let Some(known) = knocks.at(device) {
            known.heard_ms = now_ms;
        } else if knocks.all.len() < MOST {
            knocks.all.push(AtTheDoor {
                is: Waiting {
                    device,
                    name: readable(&name),
                    since_ms: now_ms,
                    typed_wrong: 0,
                },
                heard_ms: now_ms,
                rang: false,
            });
        }
    });
    Ok(Knocked::Heard)
}

pub fn tick(view: &mut View, now_ms: u64) {
    change(view, |knocks| knocks.forgets(now_ms));
}

pub fn to_ring(view: &View) -> Vec<DeviceId> {
    let all = view.mine::<State>().knocks.all.iter();
    all.filter(|it| !it.rang).map(|it| it.is.device).collect()
}

pub fn has_rung(view: &mut View, device: DeviceId) {
    if let Some(known) = view.mine_mut::<State>().knocks.at(device) {
        known.rang = true;
    }
}

pub fn typed_wrong(view: &mut View, device: DeviceId) {
    if !view.mine::<State>().codes.is_typed_for(device) {
        return;
    }
    view.mine_mut::<State>().codes.close();
    change(view, |knocks| {
        if let Some(waits) = knocks.at(device) {
            waits.is.typed_wrong += 1;
        }
    });
}

pub fn let_in(step: &mut Step, device: DeviceId) {
    let mut waiting = step.index().waiting.clone();
    if !waiting.iter().any(|it| it.device == device) {
        return;
    }
    waiting.retain(|it| it.device != device);
    step.change(move |its: &mut State| its.knocks.all.retain(|it| it.is.device != device));
    step.show(News::Waiting { waiting });
}

pub fn turn_away(step: &mut Step, device: DeviceId) {
    let quiet_until_ms = step.now_ms() + QUIET.as_millis() as u64;
    let mut waiting = step.index().waiting.iter();
    if let Some(its) = waiting.find(|it| it.device == device) {
        step.log_anyway(format!("turned away {}", its.name));
        step.change(move |its: &mut State| its.knocks.quiet_until_ms = quiet_until_ms);
        let_in(step, device);
    }
}
