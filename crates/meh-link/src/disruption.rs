use crate::{
    api::{Index, Listed, settings::Change},
    placement::why_off,
    shared::setting::Setting as _,
};
use meh_proto::formatting;

pub fn would_stop(index: &Index, change: &Change, now: u64) -> usize {
    if !index.threads.values().any(|its| its.status.is_busy()) {
        return 0;
    }
    let mut after = index.clone();
    if change.apply(&mut after.state, now).is_err() {
        return 0;
    }
    let is_off = |index, its: &Listed| why_off(index, Some(its.worker), its.summary.profile);
    let working = index.threads.values().filter(|its| its.status.is_busy());
    let stops = working.filter(|its| is_off(index, its).is_none() && is_off(&after, its).is_some());
    stops.count()
}

pub fn what_turning_off_stops(index: &Index, change: &Change, now: u64) -> Option<String> {
    let stops = would_stop(index, change, now);
    let threads = formatting::count(stops as u64, "working thread");
    let once = match change {
        Change::RemoveExtension { .. } => "you add it back",
        _ => "it's on again",
    };
    (stops > 0)
        .then(|| format!("{threads} will stop. Nothing is lost, and you can go on once {once}."))
}
