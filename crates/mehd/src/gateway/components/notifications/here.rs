use crate::gateway::{
    Result, Step, View,
    base::kept::{self, KeptKind},
};
use meh_link::api::{LastHere, News};
use meh_proto::id::{DeviceId, ThreadId};

const LAST: &str = "last";

pub(super) fn show(view: &mut View) {
    match view.read(|db| kept::kept::<String, LastHere>(db, KeptKind::LastHere)) {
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
    let was = index.last_here.map(|last| (last.device, last.thread));
    index.threads.contains_key(&thread) && was != Some((device, thread))
}

pub(super) fn keep(step: &mut Step, last_here: Option<LastHere>) -> Result<()> {
    kept::keep(step.tx(), KeptKind::LastHere, &LAST, last_here.as_ref())?;
    step.show(News::LastHere { last_here });
    Ok(())
}

pub(super) fn forget(step: &mut Step, is_gone: impl Fn(&LastHere) -> bool) -> Result<()> {
    match step.index().last_here.is_some_and(|last| is_gone(&last)) {
        true => keep(step, None),
        false => Ok(()),
    }
}
