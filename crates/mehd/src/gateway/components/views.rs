mod opened;

pub use opened::{note_opened, show};

use crate::{
    gateway::{
        GatewayError, Result, Step, View,
        base::{
            Tx,
            kept::{KeptKind, keep, kept},
        },
    },
    one_at_a_time::OneAtATime,
};
use meh_link::api::views::{Did, mark_of};
use meh_proto::{
    extension::Package,
    folder::Watched,
    id::{ClickId, DeviceId, ThreadId},
};
use meh_telemetry::step;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    sync::{Arc, Mutex, Weak},
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    task::JoinSet,
};
use tracing::Instrument as _;

const WAITS_FOR_A_TURN: &str = "wait for a turn";
const AT_ONCE: usize = 4;
const LEFT_FOR_CLICKS: usize = 1;
const LOOKS_FOR_EACH: usize = 2;
const MOST_KNOWN: usize = 1024;
const MOST_TRIED: usize = 32;
const MOST_RECEIPTS: usize = 4096;
const KEPT_FOR_MS: u64 = 60 * 60 * 1000;
const MAX_ACTIONS: usize = 30;
const ACTIONS_WINDOW_MS: u64 = 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub given: String,
    pub seq: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestsOn {
    pub now: Now,
    pub watched: Vec<Watched>,
    pub tried_as: Option<Arc<str>>,
    pub threads: Option<Arc<[ThreadId]>>,
}

pub struct Watch {
    has_changed: watch::Receiver<bool>,
    _works: JoinSet<()>,
}

impl Watch {
    fn that(works: impl Future<Output = ()> + Send + 'static) -> Self {
        let (tells, has_changed) = watch::channel(false);
        let mut its = JoinSet::new();
        its.spawn(async move {
            works.await;
            tells.send_replace(true);
        });
        Self {
            has_changed,
            _works: its,
        }
    }

    pub fn has_changed(&self) -> bool {
        *self.has_changed.borrow()
    }

    pub async fn ends(&self) {
        let _ = self.has_changed.clone().wait_for(|has| *has).await;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub by: DeviceId,
    pub on: String,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did: Option<Did>,
}

#[derive(Clone)]
pub struct Turns {
    all: Arc<Semaphore>,
    looks: Arc<Semaphore>,
    each: Arc<Mutex<BTreeMap<String, Weak<Semaphore>>>>,
}

impl Default for Turns {
    fn default() -> Self {
        Self {
            all: Arc::new(Semaphore::new(AT_ONCE)),
            looks: Arc::new(Semaphore::new(AT_ONCE - LEFT_FOR_CLICKS)),
            each: Arc::default(),
        }
    }
}

pub struct Turn {
    _its: OwnedSemaphorePermit,
    _as_a_look: Option<[OwnedSemaphorePermit; 2]>,
}

impl Turns {
    fn of(&self, extension: &str) -> Arc<Semaphore> {
        let mut each = self.each.lock().unwrap();
        each.retain(|_, its| its.strong_count() > 0);
        let known = each.get(extension).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let its = Arc::new(Semaphore::new(LOOKS_FOR_EACH));
            each.insert(extension.to_owned(), Arc::downgrade(&its));
            its
        })
    }

    pub async fn for_a_look(self, extension: &str) -> Option<Turn> {
        let waits = async {
            let as_its = self.of(extension).acquire_owned().await.ok()?;
            let as_a_look = self.looks.acquire_owned().await.ok()?;
            Some(Turn {
                _its: self.all.acquire_owned().await.ok()?,
                _as_a_look: Some([as_its, as_a_look]),
            })
        };
        waits.instrument(step(WAITS_FOR_A_TURN)).await
    }

    pub async fn for_a_click(self) -> Option<Turn> {
        let waits = self.all.acquire_owned();
        Some(Turn {
            _its: waits.instrument(step(WAITS_FOR_A_TURN)).await.ok()?,
            _as_a_look: None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trial {
    pub extension: String,
    pub manifest: Arc<str>,
    pub folder: String,
    pub since: u64,
    pub read: u64,
    pub now: Option<String>,
    pub fails: bool,
    pub good: Option<Package>,
    pub kept: KeptInTrial,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptInTrial {
    pub note: Option<Value>,
    pub choice: Option<Value>,
}

#[derive(Default)]
pub struct State {
    pub turns: Turns,
    pub clicking: OneAtATime<ClickId>,
    receipts: BTreeMap<ClickId, Receipt>,
    watches: BTreeMap<(ThreadId, String), Weak<Watch>>,
    trials: BTreeMap<ThreadId, Trial>,
    actions: BTreeMap<(String, ThreadId), VecDeque<u64>>,
    reads: u64,
    known: HashMap<String, Arc<RestsOn>>,
    oldest: VecDeque<String>,
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        receipts: kept(tx, KeptKind::Click)?,
        ..State::default()
    })
}

impl State {
    fn knows(&mut self, as_of: &str, its: RestsOn) {
        if self.known.insert(as_of.to_owned(), its.into()).is_some() {
            return;
        }
        self.oldest.push_back(as_of.to_owned());
        if self.oldest.len() > MOST_KNOWN
            && let Some(oldest) = self.oldest.pop_front()
        {
            self.known.remove(&oldest);
        }
    }
}

pub fn knows(view: &mut View, as_of: &str, its: RestsOn) {
    view.mine_mut::<State>().knows(as_of, its);
}

pub fn trial(view: &View, thread: ThreadId) -> Option<Trial> {
    let its = view.mine::<State>().trials.get(&thread)?;
    let trying = view.index().threads.get(&thread)?.summary.trying.as_ref()?;
    let is_it = (&trying.folder, trying.since) == (&its.folder, its.since);
    is_it.then(|| its.clone())
}

pub fn begins_action(view: &mut View, (extension, thread): (&str, ThreadId), now_ms: u64) -> bool {
    let actions = &mut view.mine_mut::<State>().actions;
    actions.retain(|_, times| {
        times.retain(|at| at + ACTIONS_WINDOW_MS > now_ms);
        !times.is_empty()
    });
    let times = actions.entry((extension.to_owned(), thread)).or_default();
    let may_run = times.len() < MAX_ACTIONS;
    if may_run {
        times.push_back(now_ms);
    }
    may_run
}

pub fn begins_reading(view: &mut View) -> u64 {
    let mine = view.mine_mut::<State>();
    mine.reads += 1;
    mine.reads
}

pub fn tries(view: &mut View, thread: ThreadId, its: Trial) {
    let threads = &view.index().threads;
    let is_over = |id: &ThreadId| {
        let listed = threads.get(id);
        listed.is_none_or(|listed| listed.summary.trying.is_none())
    };
    let over: Vec<_> = {
        let all = view.mine::<State>().trials.keys();
        all.filter(|id| is_over(id)).copied().collect()
    };
    let trials = &mut view.mine_mut::<State>().trials;
    over.iter().for_each(|id| drop(trials.remove(id)));
    if trials.len() >= MOST_TRIED && !trials.contains_key(&thread) {
        trials.pop_first();
    }
    trials.insert(thread, its);
}

pub fn keeps_in_trial(view: &mut View, thread: ThreadId, change: impl FnOnce(&mut KeptInTrial)) {
    if let Some(trial) = view.mine_mut::<State>().trials.get_mut(&thread) {
        change(&mut trial.kept);
    }
}

pub fn rests_on(view: &View, as_of: &str) -> Option<Arc<RestsOn>> {
    view.mine::<State>().known.get(as_of).cloned()
}

pub fn watch<F>(
    view: &mut View,
    thread: ThreadId,
    watched: &[Watched],
    works: impl FnOnce() -> F,
) -> Arc<Watch>
where
    F: Future<Output = ()> + Send + 'static,
{
    let all = &mut view.mine_mut::<State>().watches;
    all.retain(|_, its| its.strong_count() > 0);
    let key = (thread, mark_of(&watched));
    let known = all.get(&key).and_then(Weak::upgrade);
    known.unwrap_or_else(|| {
        let its = Arc::new(Watch::that(works()));
        all.insert(key, Arc::downgrade(&its));
        its
    })
}

pub fn receipt(view: &View, click: ClickId) -> Option<Receipt> {
    view.mine::<State>().receipts.get(&click).cloned()
}

pub fn keeps(step: &mut Step, click: ClickId, its: Receipt) -> Result<()> {
    let now_ms = step.now_ms();
    let all = &step.mine::<State>().receipts;
    let is_old = |its: &Receipt| its.at_ms + KEPT_FOR_MS < now_ms;
    let old = all.iter().filter(|(_, its)| is_old(its));
    let old: Vec<_> = old.map(|(id, _)| *id).collect();
    if !all.contains_key(&click) && all.len() - old.len() >= MOST_RECEIPTS {
        return Err(GatewayError::Busy);
    }
    for id in &old {
        keep(step.tx(), KeptKind::Click, id, None::<&()>)?;
    }
    keep(step.tx(), KeptKind::Click, &click, Some(&its))?;
    step.change(move |state: &mut State| {
        old.iter().for_each(|id| drop(state.receipts.remove(id)));
        state.receipts.insert(click, its);
    });
    Ok(())
}

pub fn forgets(step: &mut Step, click: ClickId) -> Result<()> {
    keep(step.tx(), KeptKind::Click, &click, None::<&()>)?;
    step.change(move |state: &mut State| drop(state.receipts.remove(&click)));
    Ok(())
}

fn whose(step: &Step, device: DeviceId) -> Vec<(ClickId, Receipt)> {
    let all = step.mine::<State>().receipts.iter();
    let its = all.filter(|(_, its)| its.by == device);
    its.map(|(id, its)| (*id, its.clone())).collect()
}

pub fn forget_device(step: &mut Step, device: DeviceId) -> Result<()> {
    for (click, _) in whose(step, device) {
        forgets(step, click)?;
    }
    Ok(())
}

pub fn replace_device(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    for (click, its) in whose(step, old) {
        let its = Receipt { by: new, ..its };
        keep(step.tx(), KeptKind::Click, &click, Some(&its))?;
        step.change(move |state: &mut State| drop(state.receipts.insert(click, its)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{Keep, While, bench::Bench},
        now_ms,
    };

    fn receipt_at(at_ms: u64, by: DeviceId) -> Receipt {
        Receipt {
            by,
            on: "m".to_owned(),
            at_ms,
            did: Some(Did::DONE),
        }
    }

    #[test]
    fn receipts_are_kept_for_an_hour_and_a_new_click_never_pushes_one_out() {
        let bench = Bench::new();
        let (by, new) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let saves = |does: &dyn Fn(&mut Step) -> Result<()>| {
            let mut core = bench.gateway.core();
            core.save(While::ItsTheGateway, Keep::ForSure, |step| does(step))
        };
        let of = |click| bench.gateway.with(|core| receipt(&core.view(), click));
        let now = now_ms();
        let [old, one, more] = [1, 2, 3].map(ClickId::made_at);
        let long_ago = now - KEPT_FOR_MS - 1000;
        saves(&|step| keeps(step, old, receipt_at(long_ago, by))).unwrap();
        saves(&|step| {
            keeps(step, one, receipt_at(now, by))?;
            (2..MOST_RECEIPTS).try_for_each(|_| {
                let its = receipt_at(now, new);
                keeps(step, ClickId::made_at(4), its)
            })
        })
        .unwrap();
        assert_eq!(of(old), None);
        saves(&|step| keeps(step, more, receipt_at(now, by))).unwrap();
        let full = saves(&|step| keeps(step, ClickId::made_at(5), receipt_at(now, by)));
        assert!(matches!(full, Err(GatewayError::Busy)));
        saves(&|step| keeps(step, one, receipt_at(now, by))).unwrap();

        saves(&|step| replace_device(step, by, new)).unwrap();
        assert_eq!(of(one).unwrap().by, new);
        saves(&|step| forget_device(step, new)).unwrap();
        let after = bench.opened_again();
        for gateway in [&bench.gateway, &after] {
            gateway.with(|core| {
                let view = core.view();
                assert!(view.mine::<State>().receipts.is_empty());
            });
        }
    }

    #[test]
    fn an_extension_runs_thirty_actions_a_minute_in_one_place() {
        let bench = Bench::new();
        let [here, there] = [1, 2].map(ThreadId::made_at);
        let runs = |extension: &str, thread, at_ms| {
            let place = (extension, thread);
            bench
                .gateway
                .with(|core| begins_action(&mut core.view(), place, at_ms))
        };
        assert!((0..30).all(|at| runs("graph", here, 1000 + at)));
        assert!(!runs("graph", here, 60_999));
        assert!(runs("graph", there, 60_999) && runs("own:toy", here, 60_999));
        assert!(runs("graph", here, 61_000) && !runs("graph", here, 61_000));
        assert!(runs("graph", here, 61_001));
    }

    #[test]
    fn it_forgets_the_oldest_and_never_keeps_more() {
        let mut state = State::default();
        for at in 0..MOST_KNOWN + 2 {
            state.knows(&at.to_string(), RestsOn::default());
            state.knows(&at.to_string(), RestsOn::default());
        }
        assert_eq!(
            (state.known.len(), state.oldest.len()),
            (MOST_KNOWN, MOST_KNOWN)
        );
        assert!(!state.known.contains_key("1") && state.known.contains_key("2"));
    }
}
