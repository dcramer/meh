mod op;
mod signed;
#[cfg(test)]
mod tests;

use super::{
    Gateway, GatewayError, Keep, Result,
    components::{agents, extensions, members},
    save::{Step, While},
    shared::access::not_suspended,
};
use crate::now_ms;
use meh_link::{
    api::Scope,
    shared::{
        Refused, State,
        setting::{CantSet, Setting},
    },
};
use meh_proto::{hlc::Stamp, id::DeviceId};
use std::collections::BTreeMap;

pub use op::Op;
pub use signed::{Change, Signed, after};

const MAX_DRIFT_MS: u64 = 5 * 60 * 1000;

#[derive(Clone, Default)]
pub(super) struct Dates(BTreeMap<String, Stamp>);

impl Dates {
    fn is_newer(&mut self, slot: String, stamp: Stamp) -> bool {
        let is_newer = self.0.get(&slot).is_none_or(|known| *known < stamp);
        if is_newer {
            self.0.insert(slot, stamp);
        }
        is_newer
    }

    fn is_after(&self, op: &Op, stamp: Stamp) -> bool {
        self.0.get(&op.slot()).is_some_and(|known| *known > stamp)
    }
}

pub(super) fn newest(known: Option<Stamp>, state: &State) -> Option<Stamp> {
    let gone = state.extensions_gone.values().max().copied();
    let raised = state.devices.iter().filter_map(|(id, device)| {
        let suspended = device.suspended.iter().map(|it| it.since_ms);
        let ms = suspended.chain(device.concerns.values().copied()).max()?;
        let (count, device) = (0, *id);
        Some(Stamp { ms, count, device })
    });
    known.max(gone).max(raised.max())
}

fn put(step: &mut Step, dates: &mut Dates, Change { stamp, op }: Change) -> Result<()> {
    step.dated(stamp);
    let is_newer = dates.is_newer(op.slot(), stamp);
    let is_over = match &op {
        Op::Device { device } if step.settings().devices.contains_key(&device.id) => {
            return Err(Refused::Removed.into());
        }
        Op::Project { id, .. } => step.is_gone(*id),
        Op::Profile { id, .. } => step.is_gone(*id),
        Op::Connector { id, .. } => step.is_gone(*id),
        Op::DeviceSuspended {
            id,
            suspended: None,
        } => {
            let device = step.settings().devices.get(id);
            let its = device.and_then(|device| device.suspended);
            its.is_some_and(|its| its.since_ms > stamp.ms)
        }
        Op::DeviceConcern {
            id,
            concern,
            since_ms: None,
        } => {
            let device = step.settings().devices.get(id);
            let since_ms = device.and_then(|device| device.concerns.get(concern));
            since_ms.is_some_and(|since_ms| *since_ms > stamp.ms)
        }
        _ => went_with_its_extension(step.settings(), &op, stamp),
    };
    if is_over || !is_newer {
        return Ok(());
    }
    let before = step.settings().clone();
    let what = op.describe(&before);
    let stays = added_again_since(step, dates, &op, stamp)?;
    let profile = match &op {
        Op::Profile { id, .. } => Some(*id),
        _ => None,
    };
    let ops: Vec<_> = std::iter::once(op).chain(stays).collect();
    for package in ops.iter().filter_map(Op::package) {
        extensions::put_files(step, package)?;
    }
    step.edit(|state| {
        for op in ops {
            match op.apply(state, stamp.ms) {
                Ok(()) | Err(CantSet::Gone(_)) => {}
                Err(refused) => return Err(refused.into()),
            }
            if let Op::ExtensionKept { id, package: None } = op {
                state.extensions_gone.insert(id, stamp);
            }
        }
        Ok(())
    })?;
    if let Some(profile) = profile {
        agents::takes_the_key_that_works(step, stamp.device, profile)?;
    }
    if *step.settings() != before {
        step.log(what);
    }
    Ok(())
}

fn went_with_its_extension(state: &State, op: &Op, stamp: Stamp) -> bool {
    let extension = match op {
        Op::ExtensionKept { id, .. } => id,
        Op::ProjectChoice { by, .. } => by,
        _ => return false,
    };
    let gone = state.extensions_gone.get(extension);
    gone.is_some_and(|gone| *gone >= stamp)
}

fn added_again_since(step: &Step, dates: &Dates, op: &Op, removed: Stamp) -> Result<Vec<Op>> {
    let Op::ExtensionKept { id, package: None } = op else {
        return Ok(vec![]);
    };
    let settings = step.settings();
    let kept = settings.extensions.get(id);
    let package = kept.map(|kept| extensions::package(step, kept));
    let package = package.transpose()?.flatten();
    let package = package.map(|package| Op::ExtensionKept {
        id: id.clone(),
        package: Some(package),
    });
    let choices = settings.projects.iter().filter_map(|(project, its)| {
        Some(Op::ProjectChoice {
            id: *project,
            by: id.clone(),
            choice: Some(its.choices.get(id)?.clone()),
        })
    });
    let all = package.into_iter().chain(choices);
    Ok(all.filter(|op| dates.is_after(op, removed)).collect())
}

fn may_send(step: &Step, author: DeviceId, op: &Op) -> Result<()> {
    let leaves = matches!(op, Op::DeviceGone { id } if *id == author);
    let scope = if leaves { Scope::Member } else { Scope::Admin };
    not_suspended(step.settings(), author)?;
    let caller = step.access().may(step.settings(), author, &[scope])?;
    let why = match op {
        Op::Device { .. } => "a device can only be added with a code",
        Op::Gateway { .. } => "only the gateway says where it is",
        Op::DeviceConcern {
            since_ms: Some(_), ..
        } => "only the gateway raises questions about a device",
        Op::ProjectForChats { .. } => return Err(CantSet::is_for_chats().into()),
        Op::Project { id, .. }
        | Op::ProjectRemote { id, .. }
        | Op::ProjectServer { id, .. }
        | Op::ProjectLimits { id, .. }
            if step.settings().is_for_chats(*id) =>
        {
            return Err(CantSet::is_for_chats().into());
        }
        Op::DeviceGone { id } => return members::may_remove(step, &caller, *id),
        Op::DeviceConcern { id, .. } => return members::may_settle(step, &caller, *id),
        Op::DeviceSuspended { id, .. } => return members::may_suspend(step, &caller, *id),
        _ => return Ok(()),
    };
    Err(GatewayError::Worker(why.into()))
}

fn change(step: &mut Step, dates: &mut Dates, device: DeviceId, signed: &Signed) -> Result<()> {
    let change = signed.read()?;
    let author = change.stamp.device;
    may_send(step, author, &change.op)?;
    let its = step.settings().devices.get(&author);
    let its = its.filter(|_| author == device);
    signed.is_by(its.ok_or(Refused::NotAMember)?.key)?;
    let ahead_ms = change.stamp.ms.saturating_sub(now_ms());
    if ahead_ms > MAX_DRIFT_MS {
        return Err(Refused::TooFarAhead(ahead_ms).into());
    }
    put(step, dates, change)
}

impl Gateway {
    pub fn change(&self, device: DeviceId, changes: &[Signed]) -> Result<()> {
        let mut core = self.changing()?;
        let caller = core.may(device, Scope::Member)?;
        let mut dates = core.dates.clone();
        core.act(&caller, Keep::ForSure, |step| {
            let mut changes = changes.iter();
            changes.try_for_each(|signed| change(step, &mut dates, device, signed))
        })?;
        core.dates = dates;
        Ok(())
    }

    pub fn set(&self, op: Op) -> Result<()> {
        let mut core = self.core();
        let stamp = after(core.index.newest, self.0.own, now_ms());
        let mut dates = core.dates.clone();
        core.save(While::ItMoves, Keep::ForSure, |step| {
            put(step, &mut dates, Change { stamp, op })
        })?;
        core.dates = dates;
        Ok(())
    }
}
