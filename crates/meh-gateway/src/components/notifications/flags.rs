use super::{HOUR_MS, State, store, update_log::logs_at};
use crate::{
    Result, Step,
    base::stored_values::{self, ValueKind},
    shared::{
        flags::{self, Raised},
        skills_found::flag_of,
    },
};
use meh_link::api::{News, flags::FlagEntry, mismatches::NumberedMismatch};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};

const JOINS_WITHIN_MS: u64 = HOUR_MS;
const MOST_AT_ONCE: usize = 100;
pub(super) const MOST_OF_EACH: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Flagged {
    pub(super) is: FlagEntry,
    pub(super) by: DeviceId,
    began_ms: u64,
}

fn enter(step: &Step, by: DeviceId, raised: Raised) -> Result<()> {
    let about = store::flag_about(&raised.about);
    let at_ms = logs_at(step);
    let last = store::last_about::<Flagged>(step.tx(), &about)?;
    let last = last.filter(|last| {
        raised.goes_on
            && last.is.flag.did == raised.flag.did
            && last.began_ms + JOINS_WITHIN_MS > at_ms
    });
    let (id, times, began_ms) = match last {
        Some(last) => (last.is.id, last.is.times + 1, last.began_ms),
        None => (format!("{about} {at_ms}"), 1, at_ms),
    };
    let is = FlagEntry {
        id,
        at_ms,
        read_ms: raised.is_read.then_some(at_ms),
        times,
        flag: raised.flag,
    };
    Ok(store::flag(
        step.tx(),
        &about,
        &Flagged { is, by, began_ms },
    )?)
}

fn show_unread(step: &mut Step) -> Result<()> {
    let unread = store::unread_flags(step.tx())?;
    if unread != step.index().notifications.flags {
        step.show(News::Flags { unread });
    }
    Ok(())
}

pub fn has_flags(step: &mut Step, by: DeviceId, all: Vec<Raised>) -> Result<()> {
    if all.is_empty() {
        return Ok(());
    }
    for raised in all {
        enter(step, by, raised)?;
    }
    store::drop_most_flags(step.tx(), MOST_OF_EACH)?;
    show_unread(step)?;
    let at_ms = logs_at(step);
    step.show(News::UpdatesFinished { at_ms });
    Ok(())
}

pub fn found_on(step: &mut Step, device: DeviceId, all: Vec<NumberedMismatch>) -> Result<()> {
    let taken = &step.mine::<State>().flagged_through;
    let taken = taken.get(&device).copied().unwrap_or_default();
    let new = all.into_iter().filter(|its| its.number > taken);
    let new: Vec<_> = new.take(MOST_AT_ONCE).collect();
    let Some(through) = new.iter().map(|its| its.number).max() else {
        return Ok(());
    };
    stored_values::set(
        step.tx(),
        ValueKind::FlaggedThrough,
        &device,
        Some(&through),
    )?;
    step.change(move |state: &mut State| {
        state.flagged_through.insert(device, through);
    });
    let flags = new
        .into_iter()
        .filter_map(|its| flag_of(step, device, its.what));
    let flags = flags.collect();
    has_flags(step, device, flags)
}

pub fn read(step: &mut Step, ids: &[String], upto_ms: Option<u64>) -> Result<()> {
    let at_ms = step.now_ms();
    let mut is_news = false;
    for id in ids {
        let Some(mut flagged) = store::one_flag(step.tx(), id)? else {
            continue;
        };
        let was_seen = upto_ms.is_none_or(|upto| flagged.is.at_ms <= upto);
        if was_seen && flagged.is.read_ms.is_none() {
            flagged.is.read_ms = Some(at_ms);
            store::flag_again(step.tx(), &flagged)?;
            is_news = true;
        }
    }
    if is_news {
        show_unread(step)?;
        let at_ms = logs_at(step);
        step.show(News::UpdatesFinished { at_ms });
    }
    Ok(())
}

pub(super) fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    stored_values::set(step.tx(), ValueKind::FlaggedThrough, &device, None::<&u64>)?;
    step.change(move |state: &mut State| {
        state.flagged_through.remove(&device);
    });
    flags::forget_places(step, device)?;
    let mut are_gone = false;
    for mut flagged in store::flags_on(step.tx(), device)? {
        if flagged.is.flag.forgets_places() {
            store::flag_again(step.tx(), &flagged)?;
            are_gone = true;
        }
    }
    if are_gone {
        let at_ms = logs_at(step);
        step.show(News::UpdatesFinished { at_ms });
    }
    Ok(())
}
