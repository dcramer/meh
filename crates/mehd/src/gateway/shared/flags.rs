use crate::gateway::{
    Gateway, Keep, Result, Step, View, While,
    base::{
        Tx,
        stored_values::{self, ValueKind},
    },
};
use meh_daemon_common::packs::sum_of;
use meh_link::api::flags::Flag;
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Raised {
    pub about: String,
    pub goes_on: bool,
    pub is_read: bool,
    pub flag: Flag,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State(BTreeMap<String, Raised>);

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State(stored_values::load_all(tx, ValueKind::Raised)?))
}

pub fn raise(step: &mut Step, raised: Raised) -> Result<()> {
    let id = sum_of(&serde_json::to_vec(&raised).unwrap_or_default());
    stored_values::set(step.tx(), ValueKind::Raised, &id, Some(&raised))?;
    step.change(|state: &mut State| drop(state.0.insert(id, raised)));
    Ok(())
}

pub fn raise_now(gateway: &Gateway, raises: impl FnOnce(&Step) -> Option<Raised>) {
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            match raises(step) {
                Some(raised) => raise(step, raised),
                None => Ok(()),
            }
        })
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't note what isn't as it was approved");
    }
}

pub fn forget_places(step: &mut Step, device: DeviceId) -> Result<()> {
    let mut all = step.mine::<State>().0.clone();
    let its = all.iter_mut().filter(|(_, its)| its.flag.on == device);
    for (id, raised) in its {
        if raised.flag.forgets_places() {
            stored_values::set(step.tx(), ValueKind::Raised, id, Some(&*raised))?;
        }
    }
    step.change(|state: &mut State| state.0 = all);
    Ok(())
}

pub fn are_waiting(view: &View) -> bool {
    !view.mine::<State>().0.is_empty()
}

pub fn take(step: &mut Step) -> Result<Vec<Raised>> {
    let all = step.mine::<State>().0.clone();
    for id in all.keys() {
        stored_values::set(step.tx(), ValueKind::Raised, id, None::<&()>)?;
    }
    step.change(|state: &mut State| state.0.clear());
    Ok(all.into_values().collect())
}
