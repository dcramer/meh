use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::{
            Tx,
            kept::{self, KeptKind},
        },
    },
    packs::sum_of,
};
use meh_link::api::mismatches::Mismatch;
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundHere {
    pub on: DeviceId,
    pub what: Mismatch,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State(BTreeMap<String, FoundHere>);

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State(kept::kept(tx, KeptKind::Mismatch)?))
}

pub fn found(gateway: &Gateway, what: Mismatch) {
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let on = step.own();
            let found = FoundHere { on, what };
            let id = sum_of(&serde_json::to_vec(&found).unwrap_or_default());
            kept::keep(step.tx(), KeptKind::Mismatch, &id, Some(&found))?;
            step.change(|state: &mut State| drop(state.0.insert(id, found)));
            Ok(())
        })
    });
    if let Err(error) = saved {
        meh_telemetry::report!(error, "couldn't note that a saved copy isn't what it was");
    }
}

pub fn are_waiting(view: &View) -> bool {
    !view.mine::<State>().0.is_empty()
}

pub fn take(step: &mut Step) -> Result<Vec<FoundHere>> {
    let all = step.mine::<State>().0.clone();
    for id in all.keys() {
        kept::keep(step.tx(), KeptKind::Mismatch, id, None::<&()>)?;
    }
    step.change(|state: &mut State| state.0.clear());
    Ok(all.into_values().collect())
}
