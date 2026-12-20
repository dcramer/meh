use super::State;
use crate::gateway::{
    Result, Step,
    base::{
        Tx,
        db::{keep, kept_or_dropped},
    },
};
use meh_link::answer::{Failure, FailureKind};
use meh_proto::id::{DeviceId, MessageId, ThreadId};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

const PLACED: &str = "placed";
const KNOWN_FOR_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Placed {
    on: DeviceId,
    at_ms: u64,
    #[serde(default)]
    is_deleted: bool,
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
            its => Ok(its.map(|its| its.on)),
        }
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
        placed: kept_or_dropped(tx, PLACED)?,
        ..Starts::default()
    })
}

fn put(step: &mut Step, thread: ThreadId, its: Placed) -> Result<()> {
    keep(step.tx(), PLACED, &thread, Some(&its))?;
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
        keep(step.tx(), PLACED, thread, None::<&Placed>)?;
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

pub fn goes_to(step: &mut Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    drop_old_ones(step)?;
    let (at_ms, is_deleted) = (step.now_ms(), false);
    let its = Placed {
        on,
        at_ms,
        is_deleted,
    };
    put(step, thread, its)
}

pub fn didnt_start(step: &mut Step, thread: ThreadId) -> Result<()> {
    drop_those(step, |id, its| *id == thread && !its.is_deleted)
}

pub fn is_deleted(step: &mut Step, thread: ThreadId, on: DeviceId) -> Result<()> {
    drop_old_ones(step)?;
    let (at_ms, is_deleted) = (step.now_ms(), true);
    let its = Placed {
        on,
        at_ms,
        is_deleted,
    };
    put(step, thread, its)
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    drop_those(step, |_, its| its.on == device && !its.is_deleted)
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    let placed = &step.mine::<State>().starts.placed;
    let its: Vec<_> = placed
        .iter()
        .filter(|(_, its)| its.on == old)
        .map(|(thread, its)| (*thread, Placed { on: new, ..*its }))
        .collect();
    for (thread, its) in its {
        put(step, thread, its)?;
    }
    Ok(())
}
