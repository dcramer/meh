use crate::{
    Result, Step, View,
    base::stored_values::{self, ValueKind},
};
use meh_link::api::{LastHere, News};
use meh_proto::id::{DeviceId, ThreadId};

const LAST: &str = "last";

pub(super) fn show(view: &mut View) {
    match view.read(|db| stored_values::load_all::<String, LastHere>(db, ValueKind::LastHere)) {
        Ok(kept) => {
            if let Some(last_here) = kept.get(LAST).copied() {
                let last_here = Some(last_here);
                view.show(News::LastHere { last_here });
            }
        }
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read which thread was used last");
        }
    }
}

pub(super) fn is_news(view: &View, device: DeviceId, thread: ThreadId) -> bool {
    let index = view.index();
    let Some(listed) = index.threads.get(&thread) else {
        return false;
    };
    let over_ms = listed.summary.archived.and(listed.summary.archived_at_ms);
    let was = index.last_here;
    let was = was.filter(|last| (last.device, last.thread) == (device, thread));
    was.is_none_or(|last| over_ms.is_some_and(|at_ms| at_ms >= last.at_ms))
}

pub(super) fn keep(step: &mut Step, last_here: Option<LastHere>) -> Result<()> {
    stored_values::set(step.tx(), ValueKind::LastHere, &LAST, last_here.as_ref())?;
    step.show(News::LastHere { last_here });
    Ok(())
}

pub(super) fn forget(step: &mut Step, is_gone: impl Fn(&LastHere) -> bool) -> Result<()> {
    match step.index().last_here.is_some_and(|last| is_gone(&last)) {
        true => keep(step, None),
        false => Ok(()),
    }
}
