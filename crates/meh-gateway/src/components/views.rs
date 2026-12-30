mod opened;
mod resources;
mod unread;

pub use opened::{note_opened, show};
pub use resources::{LOOKED_AT_AGAIN_AFTER, ResourceCache};
pub use unread::{
    PAGE_SEEN, PageIdentity, backoff_until, cancel_page_glances, clear_absent_glance,
    clear_pending_open_refresh, finish_opened, fit, has_pending_open_refresh, lacks_glance,
    mark_absent_if_current, opened_latest_to_save, page_generation, page_identity, plan_opened,
    prune_no_glance, record_glance, record_glance_failure, record_opened_glance, save_seen,
    show_unread, subscribe_glances_cancel, sync_accounts,
};
#[cfg(test)]
pub use unread::{glances_cancel_receivers, seen_latest};

use crate::{
    GatewayError, Result, Step, View,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
};
use meh_daemon_common::keyed_lock::KeyedLock;
use meh_extensions::Extension;
use meh_link::api::views::{Did, PageOf, mark_of};
use meh_proto::{
    extension::{ExtensionId, Package, PageId},
    folder::Watched,
    id::{ClickId, DeviceId, ThreadId},
    ui::PageKey,
};
use meh_telemetry::step;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    future::Future,
    sync::{Arc, Mutex, Weak},
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    task::JoinSet,
    time::Instant,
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
const MIN_RELOAD_INTERVAL_MS: u64 = 2_000;
const MAX_CACHED_WIDGET_EXTENSIONS: usize = 32;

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
    pub until: Option<Instant>,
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
struct WidgetCache {
    entries: HashMap<(String, String), std::result::Result<Arc<Extension>, String>>,
    order: VecDeque<(String, String)>,
}

impl WidgetCache {
    fn get(&self, key: &(String, String)) -> Option<std::result::Result<Arc<Extension>, String>> {
        self.entries.get(key).cloned()
    }

    fn insert(
        &mut self,
        key: (String, String),
        value: std::result::Result<Arc<Extension>, String>,
    ) {
        if let Some(existing) = self.entries.get_mut(&key) {
            *existing = value;
            return;
        }
        if self.entries.len() >= MAX_CACHED_WIDGET_EXTENSIONS
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }
}

#[derive(Clone)]
pub struct WidgetRuntime {
    pub turns: Turns,
    cache: Arc<Mutex<WidgetCache>>,
}

impl WidgetRuntime {
    pub fn load(
        &self,
        id: &str,
        mark: &str,
        package: &Package,
    ) -> std::result::Result<Arc<Extension>, String> {
        let key = (id.to_owned(), mark.to_owned());
        if let Some(cached) = self.cache.lock().unwrap().get(&key) {
            return cached;
        }
        let loaded = Extension::kept(id, package).map(Arc::new);
        self.cache.lock().unwrap().insert(key, loaded.clone());
        loaded
    }
}

pub struct State {
    pub turns: Turns,
    pub widget_turns: Turns,
    pub resources: ResourceCache,
    pub clicking: KeyedLock<ClickId>,
    widgets: Arc<Mutex<WidgetCache>>,
    receipts: BTreeMap<ClickId, Receipt>,
    watches: BTreeMap<(ThreadId, String), Weak<Watch>>,
    trials: BTreeMap<ThreadId, Trial>,
    actions: BTreeMap<(String, ThreadId), VecDeque<u64>>,
    page_reloads: HashMap<(String, Option<PageId>, PageOf), u64>,
    reads: u64,
    known: HashMap<String, Arc<RestsOn>>,
    oldest: VecDeque<String>,
    seen_latest: BTreeMap<PageKey, String>,
    glanced: BTreeMap<PageKey, unread::GlancedPage>,
    no_glance: BTreeSet<(String, Option<PageId>)>,
    page_generation: BTreeMap<PageKey, u64>,
    pending_open_refresh: BTreeMap<PageKey, u64>,
    glance_backoff: BTreeMap<PageKey, unread::GlanceBackoff>,
    unread_epoch: u64,
    account_sign_ins: BTreeMap<ExtensionId, unread::AccountFingerprint>,
    glances_cancel: watch::Sender<u64>,
}

impl Default for State {
    fn default() -> Self {
        let (glances_cancel, _) = watch::channel(0);
        Self {
            turns: Turns::default(),
            widget_turns: Turns::default(),
            resources: ResourceCache::default(),
            clicking: KeyedLock::default(),
            widgets: Arc::default(),
            receipts: BTreeMap::new(),
            watches: BTreeMap::new(),
            trials: BTreeMap::new(),
            actions: BTreeMap::new(),
            page_reloads: HashMap::new(),
            reads: 0,
            known: HashMap::new(),
            oldest: VecDeque::new(),
            seen_latest: BTreeMap::new(),
            glanced: BTreeMap::new(),
            no_glance: BTreeSet::new(),
            page_generation: BTreeMap::new(),
            pending_open_refresh: BTreeMap::new(),
            glance_backoff: BTreeMap::new(),
            unread_epoch: 0,
            account_sign_ins: BTreeMap::new(),
            glances_cancel,
        }
    }
}

pub fn widget_runtime(view: &View) -> WidgetRuntime {
    let state = view.mine::<State>();
    WidgetRuntime {
        turns: state.widget_turns.clone(),
        cache: state.widgets.clone(),
    }
}

pub fn load(tx: &Tx) -> Result<State> {
    Ok(State {
        receipts: load_all(tx, ValueKind::Click)?,
        seen_latest: unread::load(tx)?,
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

pub fn allow_page_reload(
    view: &mut View,
    extension: &str,
    page: Option<PageId>,
    of: PageOf,
    now_ms: u64,
) -> Option<u64> {
    let reloads = &mut view.mine_mut::<State>().page_reloads;
    reloads.retain(|_, at| now_ms >= *at && now_ms - *at < MIN_RELOAD_INTERVAL_MS);
    let key = (extension.to_owned(), page, of);
    if reloads.contains_key(&key) || reloads.len() >= MOST_KNOWN {
        return None;
    }
    reloads.insert(key, now_ms);
    Some(now_ms)
}

pub fn revert_page_reload(
    view: &mut View,
    extension: &str,
    page: Option<PageId>,
    of: PageOf,
    admitted_ms: u64,
) {
    let reloads = &mut view.mine_mut::<State>().page_reloads;
    let key = (extension.to_owned(), page, of);
    if reloads.get(&key) == Some(&admitted_ms) {
        reloads.remove(&key);
    }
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
        set(step.tx(), ValueKind::Click, id, None::<&()>)?;
    }
    set(step.tx(), ValueKind::Click, &click, Some(&its))?;
    step.change(move |state: &mut State| {
        old.iter().for_each(|id| drop(state.receipts.remove(id)));
        state.receipts.insert(click, its);
    });
    Ok(())
}

pub fn forgets(step: &mut Step, click: ClickId) -> Result<()> {
    set(step.tx(), ValueKind::Click, &click, None::<&()>)?;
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
        set(step.tx(), ValueKind::Click, &click, Some(&its))?;
        step.change(move |state: &mut State| drop(state.receipts.insert(click, its)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Keep, While, now_ms, test_harness::Bench};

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

    #[test]
    fn page_reload_enforces_two_second_minimum_interval_per_page_and_scope() {
        let bench = Bench::new();
        let traces: PageId = "traces".parse().unwrap();
        let proj_a = meh_proto::id::ProjectId::made_at(1);
        let proj_b = meh_proto::id::ProjectId::made_at(2);
        let allow = |ext: &str, page: Option<PageId>, of: PageOf, at_ms: u64| {
            bench
                .gateway
                .with(|core| allow_page_reload(&mut core.view(), ext, page, of, at_ms))
        };

        assert_eq!(allow("sentry", None, PageOf::Account, 10_000), Some(10_000));
        assert_eq!(allow("sentry", None, PageOf::Account, 10_500), None);
        assert_eq!(allow("sentry", None, PageOf::Account, 11_999), None);
        assert_eq!(
            allow("sentry", Some(traces), PageOf::Account, 10_500),
            Some(10_500)
        );
        assert_eq!(
            allow("sentry", None, PageOf::Project { project: proj_a }, 10_500),
            Some(10_500)
        );
        assert_eq!(
            allow("sentry", None, PageOf::Project { project: proj_b }, 10_500),
            Some(10_500)
        );
        assert_eq!(allow("sentry", None, PageOf::Account, 12_000), Some(12_000));
        assert_eq!(allow("sentry", None, PageOf::Account, 13_999), None);
        assert_eq!(allow("sentry", None, PageOf::Account, 14_000), Some(14_000));

        bench.gateway.with(|core| {
            revert_page_reload(&mut core.view(), "sentry", None, PageOf::Account, 12_000);
        });
        assert_eq!(
            allow("sentry", None, PageOf::Account, 14_100),
            None,
            "reverting a stale admission timestamp must not clear a newer admission"
        );
        bench.gateway.with(|core| {
            revert_page_reload(&mut core.view(), "sentry", None, PageOf::Account, 14_000);
        });
        assert_eq!(
            allow("sentry", None, PageOf::Account, 14_100),
            Some(14_100),
            "reverting the matching admission timestamp allows an immediate retry"
        );
    }

    #[test]
    fn page_reload_evicts_only_the_oldest_entry_at_capacity() {
        let bench = Bench::new();
        let allow = |idx: usize, at_ms: u64| {
            let ext = format!("ext-{idx}");
            bench.gateway.with(|core| {
                allow_page_reload(&mut core.view(), &ext, None, PageOf::Account, at_ms)
            })
        };
        let base = 100_000;
        for idx in 0..MOST_KNOWN {
            assert_eq!(allow(idx, base + idx as u64), Some(base + idx as u64));
        }
        assert_eq!(
            allow(MOST_KNOWN, base + MOST_KNOWN as u64),
            None,
            "capacity must decline new reloads while all active cooldowns are still live"
        );
        assert_eq!(
            allow(0, base + MOST_KNOWN as u64),
            None,
            "oldest active entry must remain rate-limited until its 2s window expires"
        );
        assert_eq!(
            allow(MOST_KNOWN, base + MIN_RELOAD_INTERVAL_MS),
            Some(base + MIN_RELOAD_INTERVAL_MS),
            "once the oldest cooldown expires, capacity frees up for new admissions"
        );
    }
}
