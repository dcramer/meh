use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        kept::{KeptKind, keep, kept},
    },
};
use meh_link::{
    answer::{Failure, FailureKind},
    habitat::HabitatKind,
};
use meh_proto::id::{DeviceId, MessageId, ThreadId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

const KNOWN_FOR_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Placed {
    on: Option<DeviceId>,
    at_ms: u64,
    #[serde(default)]
    is_deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    habitat: Option<HabitatKind>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Starts {
    placed: BTreeMap<ThreadId, Placed>,
    under_way: BTreeMap<ThreadId, usize>,
}

#[derive(Default)]
pub struct OneAtATime(BTreeMap<MessageId, Weak<Mutex<()>>>);

impl OneAtATime {
    pub fn of(&mut self, message: MessageId) -> Arc<Mutex<()>> {
        self.0.retain(|_, its| its.strong_count() > 0);
        let known = self.0.get(&message).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let its = Arc::default();
            self.0.insert(message, Arc::downgrade(&its));
            its
        })
    }
}

impl Starts {
    pub fn placed_on(&self, thread: ThreadId) -> Result<Option<DeviceId>> {
        match self.placed.get(&thread) {
            Some(Placed {
                is_deleted: true, ..
            }) => Err(Failure::new(FailureKind::Gone, "this thread was deleted").into()),
            its => Ok(its.and_then(|its| its.on)),
        }
    }

    pub fn lives_in(&self, thread: ThreadId) -> Option<HabitatKind> {
        self.placed.get(&thread)?.habitat
    }

    pub fn not_deleted(&self) -> impl Iterator<Item = (ThreadId, (DeviceId, Option<ThreadId>))> {
        let its = self.placed.iter().filter(|(_, its)| !its.is_deleted);
        its.filter_map(|(thread, its)| Some((*thread, (its.on?, its.parent))))
    }

    pub fn deleted(&self) -> impl Iterator<Item = ThreadId> {
        let its = self.placed.iter().filter(|(_, its)| its.is_deleted);
        its.map(|(thread, _)| *thread)
    }

    pub fn begins(&mut self, thread: ThreadId) {
        *self.under_way.entry(thread).or_default() += 1;
    }

    pub fn has_ended(&mut self, thread: ThreadId) -> bool {
        let left = self.under_way.remove(&thread).unwrap_or_default();
        if left > 1 {
            self.under_way.insert(thread, left - 1);
        }
        left <= 1
    }
}

pub fn load(tx: &Tx) -> Result<Starts> {
    Ok(Starts {
        placed: kept(tx, KeptKind::Placed)?,
        ..Starts::default()
    })
}

fn put(step: &mut Step, thread: ThreadId, its: Placed) -> Result<()> {
    keep(step.tx(), KeptKind::Placed, &thread, Some(&its))?;
    step.change(move |state: &mut State| {
        state.starts.placed.insert(thread, its);
    });
    Ok(())
}

fn drop_those(step: &mut Step, which: impl Fn(&ThreadId, &Placed) -> bool) -> Result<()> {
    let placed = &step.mine::<State>().starts.placed;
    let gone = placed.iter().filter(|(thread, its)| which(thread, its));
    let gone: Vec<_> = gone.map(|(thread, _)| *thread).collect();
    for thread in &gone {
        keep(step.tx(), KeptKind::Placed, thread, None::<&Placed>)?;
    }
    step.change(move |state: &mut State| {
        state
            .starts
            .placed
            .retain(|thread, _| !gone.contains(thread))
    });
    Ok(())
}

fn drop_old_ones(step: &mut Step) -> Result<()> {
    let now_ms = step.now_ms();
    drop_those(step, |_, its| {
        now_ms.saturating_sub(its.at_ms) > KNOWN_FOR_MS
    })
}

pub fn goes_to(
    step: &mut Step,
    thread: ThreadId,
    on: DeviceId,
    (parent, habitat): (Option<ThreadId>, HabitatKind),
) -> Result<()> {
    drop_old_ones(step)?;
    let (at_ms, is_deleted) = (step.now_ms(), false);
    let its = Placed {
        on: Some(on),
        at_ms,
        is_deleted,
        parent,
        habitat: Some(habitat),
    };
    put(step, thread, its)
}

pub fn didnt_start(step: &mut Step, thread: ThreadId) -> Result<()> {
    drop_those(step, |id, its| *id == thread && !its.is_deleted)
}

pub fn are_deleted(
    step: &mut Step,
    all: impl IntoIterator<Item = (ThreadId, Option<DeviceId>)>,
) -> Result<()> {
    drop_old_ones(step)?;
    let (at_ms, is_deleted) = (step.now_ms(), true);
    for (thread, on) in all {
        let its = Placed {
            on,
            at_ms,
            is_deleted,
            parent: None,
            habitat: None,
        };
        put(step, thread, its)?;
    }
    Ok(())
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    drop_those(step, |_, its| its.on == Some(device) && !its.is_deleted)
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let placed = &step.mine::<State>().starts.placed;
    let its: Vec<_> = placed
        .iter()
        .filter(|(_, its)| its.on == Some(old))
        .map(|(thread, its)| {
            let on = Some(new);
            (*thread, Placed { on, ..*its })
        })
        .collect();
    for (thread, its) in its {
        put(step, thread, its)?;
    }
    Ok(())
}
