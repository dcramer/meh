#[cfg(test)]
mod tests;

use crate::GatewayError;
use meh_link::{
    api::background_jobs::{JobKey, JobKind, JobStatus},
    rpc::RpcError,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    task::AbortHandle,
};

const MOST_AT_ONCE: usize = 8;
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
const AT_MOST_AFTER_FAILURES: Duration = Duration::from_secs(60 * 60);
const AT_MOST_FOR_A_SIGN_IN: Duration = Duration::from_secs(10 * 60);
const AT_MOST_FOR_EVENTS: Duration = Duration::from_secs(10 * 60);
const LONGEST_REST: Duration = Duration::from_secs(60);
const PUT_OFF_AT_MOST: Duration = Duration::from_secs(24 * 60 * 60);
const MOST_IN_A_MINUTE: u32 = 600;
const STOPPED: &str = "the gateway stopped looking at that";

fn most(of: JobKind) -> Option<usize> {
    match of {
        JobKind::Skills
        | JobKind::ExtensionRepositories
        | JobKind::SignIns
        | JobKind::Programs
        | JobKind::ProviderModels
        | JobKind::ProviderCredit
        | JobKind::ProviderLimits
        | JobKind::Push
        | JobKind::Trails
        | JobKind::Automations
        | JobKind::EventPolls => Some(4),
        JobKind::Icons => Some(6),
        JobKind::ProjectIcons
        | JobKind::SkillPacks
        | JobKind::ExtensionUpdates
        | JobKind::PageGlances
        | JobKind::Models
        | JobKind::Unknown => Some(2),
        JobKind::AgentSkills
        | JobKind::FinishedSignIns
        | JobKind::EndingSignIns
        | JobKind::AgentSignIns
        | JobKind::TriedConnectors
        | JobKind::PullRequests
        | JobKind::Repositories
        | JobKind::ConnectorTools
        | JobKind::Builds
        | JobKind::Exports
        | JobKind::Deletions
        | JobKind::SpaceDeletions
        | JobKind::ArtifactDeletions
        | JobKind::HeldMessages
        | JobKind::Archiving
        | JobKind::Changes
        | JobKind::Tidying
        | JobKind::InstallCount
        | JobKind::ExpiringThreads
        | JobKind::TurnedOff
        | JobKind::Permissions
        | JobKind::EventDeliveries
        | JobKind::EventAutomations
        | JobKind::WebhookRelay
        | JobKind::PermissionOutcomes => None,
    }
}

fn has_its_own_pool(of: JobKind) -> bool {
    of == JobKind::EventPolls
}

fn longest_wait(of: JobKind) -> Duration {
    match of {
        JobKind::SignIns => AT_MOST_FOR_A_SIGN_IN,
        JobKind::EventPolls => AT_MOST_FOR_EVENTS,
        _ => AT_MOST_AFTER_FAILURES,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Every {
    pub open: Option<Duration>,
    pub closed: Option<Duration>,
}

impl Every {
    pub const ONLY_WHEN_ASKED: Self = Self {
        open: None,
        closed: None,
    };

    pub const fn always(every: Duration) -> Self {
        Self {
            open: Some(every),
            closed: Some(every),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub key: JobKey,
    pub every: Every,
    pub last_ms: Option<u64>,
    pub limit: Duration,
    pub is_shown: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Usual,
    UsualSince(u64),
    At(u64),
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    LessOften,
    NotBefore(u64),
    Next(Next),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub why: RpcError,
    pub then: Then,
}

impl From<RpcError> for Failed {
    fn from(why: RpcError) -> Self {
        Self {
            why,
            then: Then::LessOften,
        }
    }
}

impl From<GatewayError> for Failed {
    fn from(error: GatewayError) -> Self {
        RpcError::from(error).into()
    }
}

pub type Did = Result<Next, Failed>;

pub enum End {
    Did(Did),
    Stopped,
}

type Outcome = Result<(), RpcError>;
type Ends = watch::Sender<Option<Outcome>>;
type Running = Pin<Box<dyn Future<Output = Did> + Send>>;
type Does<G> = Arc<dyn Fn(G, String) -> Running + Send + Sync>;

pub struct Begun {
    pub key: JobKey,
    pub limit: Duration,
    pub runs: Running,
}

struct Run {
    since_ms: u64,
    is_by_hand: bool,
    is_asked: bool,
    is_a_job: bool,
    has_more: bool,
    ends: Ends,
    stops: Option<AbortHandle>,
}

struct Asked {
    since_ms: u64,
    ends: Ends,
}

struct Wanted<G> {
    every: Every,
    limit: Duration,
    is_shown: bool,
    does: Does<G>,
}

struct Slot<G> {
    wanted: Option<Wanted<G>>,
    once: Option<(Duration, Running)>,
    last_ms: Option<u64>,
    at_ms: Option<u64>,
    failures: u32,
    trouble: Option<String>,
    is_due: bool,
    asked: Option<Asked>,
    run: Option<Run>,
}

impl<G> Default for Slot<G> {
    fn default() -> Self {
        Self {
            wanted: None,
            once: None,
            last_ms: None,
            at_ms: None,
            failures: 0,
            trouble: None,
            is_due: false,
            asked: None,
            run: None,
        }
    }
}

impl<G> Slot<G> {
    fn due_ms(&self, is_open: bool, now_ms: u64) -> Option<u64> {
        let wanted = self.wanted.as_ref()?;
        if self.is_due {
            return Some(0);
        }
        let last = self.last_ms.filter(|last| *last <= now_ms);
        if let Some(at) = self.at_ms {
            return Some(last.map_or(0, |_| at));
        }
        let Every { open, closed } = wanted.every;
        let every = if is_open { open } else { closed }?;
        Some(last.map_or(0, |last| last + ms(every)))
    }

    fn doing(&self) -> Option<JobStatus> {
        self.wanted.as_ref().filter(|wanted| wanted.is_shown)?;
        let run = self.run.as_ref().map(|run| run.since_ms);
        let asked = self.asked.as_ref().map(|asked| asked.since_ms);
        Some(JobStatus {
            since_ms: run.or(asked),
            is_asked: self.asked.is_some() || self.run.as_ref().is_some_and(|run| run.is_asked),
            last_ms: self.last_ms,
            trouble: self.trouble.clone(),
            again_ms: self.at_ms.filter(|_| self.trouble.is_some()),
        })
    }

    fn is_put_off(&self) -> bool {
        self.failures > 0 && self.at_ms.is_some()
    }

    fn is_empty(&self) -> bool {
        self.wanted.is_none() && self.once.is_none() && self.run.is_none()
    }

    fn rest_after(&mut self, did: Did, is_by_hand: bool, longest: Duration, now_ms: u64) {
        self.last_ms = match did {
            Ok(Next::UsualSince(last_ms))
            | Err(Failed {
                then: Then::Next(Next::UsualSince(last_ms)),
                ..
            }) => Some(last_ms.min(now_ms)),
            _ => Some(now_ms),
        };
        let (next, why) = match did {
            Ok(next) => (next, None),
            Err(Failed { why, then }) => {
                let not_before = match then {
                    Then::Next(next) => Err(next),
                    Then::LessOften => Ok(0),
                    Then::NotBefore(at) => Ok(at.min(now_ms + ms(PUT_OFF_AT_MOST))),
                };
                match not_before {
                    Err(next) => (next, Some(why.words)),
                    Ok(not_before) => {
                        let planned = self.at_ms.filter(|_| is_by_hand);
                        let at = planned.unwrap_or_else(|| {
                            let times = 2_u32.saturating_pow(self.failures);
                            self.failures = self.failures.saturating_add(1);
                            now_ms + ms(AFTER_A_FAILURE.saturating_mul(times).min(longest))
                        });
                        (self.trouble, self.at_ms) = (Some(why.words), Some(at.max(not_before)));
                        return;
                    }
                }
            }
        };
        let at_ms = match next {
            Next::At(at) => Some(at),
            Next::Usual | Next::UsualSince(_) | Next::Never => None,
        };
        (self.trouble, self.failures, self.at_ms) = (why, 0, at_ms);
    }
}

fn ms(time: Duration) -> u64 {
    time.as_millis() as u64
}

pub struct Asking(watch::Receiver<Option<Outcome>>);

impl Asking {
    pub async fn ends(mut self) -> Outcome {
        let ended = self.0.wait_for(Option::is_some).await;
        let ended = ended.ok().and_then(|ended| ended.clone());
        ended.unwrap_or_else(|| Err(STOPPED.into()))
    }
}

pub struct Still {
    holds: Vec<Arc<()>>,
    waits_for: Vec<Asking>,
    wakes: Arc<Notify>,
}

impl Still {
    pub async fn stands(mut self) -> Self {
        self.waits().await;
        self
    }

    pub async fn waits(&mut self) {
        for running in std::mem::take(&mut self.waits_for) {
            let _ = running.ends().await;
        }
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        self.holds.clear();
        self.wakes.notify_one();
    }
}

#[derive(Default)]
struct ThisMinute {
    since_ms: u64,
    begun: BTreeMap<JobKey, u32>,
}

impl ThisMinute {
    fn is_at(&mut self, now_ms: u64) {
        let ends_ms = self.since_ms + ms(LONGEST_REST);
        if !(self.since_ms..ends_ms).contains(&now_ms) {
            (self.since_ms, self.begun) = (now_ms, BTreeMap::new());
        }
    }

    fn holds_back_until(&self) -> Option<u64> {
        let mut all = self.begun.values();
        let is_held = all.any(|times| *times > MOST_IN_A_MINUTE);
        is_held.then(|| self.since_ms + ms(LONGEST_REST))
    }

    fn may_begin(&mut self, key: &JobKey) -> bool {
        let times = self.begun.entry(key.clone()).or_default();
        if *times == MOST_IN_A_MINUTE {
            let what = format!("{:?}", key.of);
            meh_telemetry::report!(GoesRound, work.kind = what, "background work goes round");
        }
        *times = times.saturating_add(1);
        *times <= MOST_IN_A_MINUTE
    }
}

#[derive(Debug, thiserror::Error)]
#[error("it began too often without being asked")]
struct GoesRound;

pub struct Work<G> {
    slots: BTreeMap<JobKey, Slot<G>>,
    this_minute: ThisMinute,
    is_open: bool,
    held: Arc<()>,
    held_kinds: BTreeMap<JobKind, Arc<()>>,
    wakes: Arc<Notify>,
    changed: BTreeSet<JobKey>,
}

impl<G> Default for Work<G> {
    fn default() -> Self {
        Self {
            slots: BTreeMap::new(),
            this_minute: ThisMinute::default(),
            is_open: false,
            held: Arc::default(),
            held_kinds: BTreeMap::new(),
            wakes: Arc::default(),
            changed: BTreeSet::new(),
        }
    }
}

impl<G: Clone + 'static> Work<G> {
    pub fn want<F>(&mut self, job: Job, does: impl Fn(G, String) -> F + Send + Sync + 'static)
    where
        F: Future<Output = Did> + Send + 'static,
    {
        let Job {
            key,
            every,
            last_ms,
            limit,
            is_shown,
        } = job;
        let slot = self.slots.entry(key.clone()).or_default();
        if let Some(wanted) = &mut slot.wanted {
            wanted.every = every;
        } else {
            let does: Does<G> = Arc::new(move |on, which| Box::pin(does(on, which)));
            let wanted = Wanted {
                every,
                limit,
                is_shown,
                does,
            };
            *slot = Slot {
                wanted: Some(wanted),
                last_ms,
                is_due: slot.run.is_some(),
                run: slot.run.take(),
                ..Slot::default()
            };
        }
        self.news_of(key);
    }

    pub fn again(&mut self, key: &JobKey) {
        if let Some(slot) = self.slots.get_mut(key).filter(|it| it.wanted.is_some()) {
            slot.is_due = true;
            (slot.at_ms, slot.failures) = (None, 0);
            self.news_of(key.clone());
        }
    }

    pub fn there_is_more(&mut self, key: &JobKey) {
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        if let Some(run) = &mut slot.run {
            run.has_more = true;
        } else if !slot.is_put_off() {
            self.again(key);
        }
    }

    pub fn at(&mut self, key: &JobKey, at_ms: u64, now_ms: u64) {
        if let Some(slot) = self.slots.get_mut(key).filter(|it| it.wanted.is_some()) {
            (slot.at_ms, slot.last_ms) = (Some(at_ms), slot.last_ms.or(Some(now_ms)));
            (slot.is_due, slot.failures) = (slot.is_due && slot.run.is_some(), 0);
            self.news_of(key.clone());
        }
    }

    pub fn stop(&mut self, key: &JobKey) {
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        (slot.wanted, slot.once, slot.asked) = (None, None, None);
        if let Some(stops) = slot.run.as_ref().and_then(|run| run.stops.as_ref()) {
            stops.abort();
        }
        if slot.is_empty() {
            self.slots.remove(key);
        }
        self.news_of(key.clone());
    }

    pub fn keep_only(&mut self, of: JobKind, keys: &BTreeSet<JobKey>) {
        let its = self.slots.iter().filter(|(key, _)| key.of == of);
        let gone = its.filter(|(key, slot)| slot.wanted.is_some() && !keys.contains(key));
        for key in gone.map(|(key, _)| key.clone()).collect::<Vec<_>>() {
            self.stop(&key);
        }
    }

    pub fn joins(&self, key: &JobKey) -> Option<Asking> {
        let slot = self.slots.get(key)?;
        let run = slot.run.as_ref().map(|run| &run.ends);
        let ends = run.or(slot.asked.as_ref().map(|asked| &asked.ends))?;
        Some(Asking(ends.subscribe()))
    }

    pub fn rests_because(&self, key: &JobKey) -> Option<&str> {
        let slot = self.slots.get(key)?;
        let rests = slot.run.is_none() && slot.asked.is_none() && !slot.is_due;
        slot.trouble.as_deref().filter(|_| rests)
    }

    fn runs_again(&self, key: &JobKey) -> bool {
        let slot = self.slots.get(key);
        slot.is_some_and(|slot| slot.wanted.is_some() && slot.run.is_some() && slot.is_due)
    }

    pub fn asked_ms(&self, key: &JobKey) -> Option<u64> {
        let run = self.slots.get(key)?.run.as_ref()?;
        run.is_asked.then_some(run.since_ms)
    }

    pub fn is_asked_for(&self, key: &JobKey) -> bool {
        let run = self.slots.get(key).and_then(|slot| slot.run.as_ref());
        run.is_some_and(|run| run.is_asked)
    }

    #[must_use = "it goes on by itself, and ends() waits for it"]
    pub fn now(&mut self, key: &JobKey, now_ms: u64) -> Asking {
        if let Some(asking) = self.joins(key).filter(|_| !self.runs_again(key)) {
            if let Some(run) = self.slots.get_mut(key).and_then(|slot| slot.run.as_mut()) {
                run.is_asked = true;
                self.news_of(key.clone());
            }
            return asking;
        }
        let asked = self.slots.get(key).and_then(|slot| slot.asked.as_ref());
        if let Some(asked) = asked {
            return Asking(asked.ends.subscribe());
        }
        let (ends, asking) = watch::channel(None);
        if let Some(slot) = self.slots.get_mut(key) {
            slot.asked = Some(Asked {
                since_ms: now_ms,
                ends,
            });
            self.news_of(key.clone());
        }
        Asking(asking)
    }

    pub fn now_if_due(&mut self, key: &JobKey, now_ms: u64) -> Option<Asking> {
        let slot = self.slots.get(key)?;
        let is_held = self.is_held(key.of);
        let is_due = slot
            .due_ms(self.is_open, now_ms)
            .is_some_and(|at| at <= now_ms);
        let begins = slot.run.is_some() || slot.asked.is_some() || (is_due && !is_held);
        begins.then(|| self.now(key, now_ms))
    }

    pub fn now_unless_it_just_failed(
        &mut self,
        key: &JobKey,
        rest: Duration,
        now_ms: u64,
    ) -> Option<Asking> {
        let slot = self.slots.get(key)?;
        let failed_ms = slot.last_ms.filter(|_| slot.trouble.is_some());
        let mut rests = failed_ms.into_iter().map(|at| at..at + ms(rest));
        match self.is_held(key.of) || rests.any(|rests| rests.contains(&now_ms)) {
            true => self.now_if_due(key, now_ms),
            false => Some(self.now(key, now_ms)),
        }
    }

    #[must_use = "it goes on by itself, and ends() waits for it"]
    pub fn once<E: Into<Failed>>(
        &mut self,
        key: JobKey,
        limit: Duration,
        ask: impl Future<Output = Result<(), E>> + Send + 'static,
        now_ms: u64,
    ) -> Asking {
        if let Some(asking) = self.joins(&key) {
            return asking;
        }
        let slot = self.slots.entry(key.clone()).or_default();
        let ask = async { ask.await.map(|()| Next::Never).map_err(Into::into) };
        slot.once = Some((limit, Box::pin(ask)));
        self.now(&key, now_ms)
    }

    pub fn apps_are_open(&mut self, are: bool) {
        self.is_open = are;
        self.wakes.notify_one();
    }

    pub fn abort_kind(&mut self, of: JobKind) {
        for (key, slot) in &mut self.slots {
            if key.of != of {
                continue;
            }
            if let Some(stops) = slot.run.as_ref().and_then(|run| run.stops.as_ref()) {
                stops.abort();
            }
        }
    }

    pub fn hold_still(&mut self, but_finish: &[JobKind]) -> Still {
        let mut waits_for = vec![];
        for (key, slot) in &self.slots {
            let Some(run) = &slot.run else { continue };
            match &run.stops {
                Some(stops) if !but_finish.contains(&key.of) => stops.abort(),
                _ => waits_for.push(Asking(run.ends.subscribe())),
            }
        }
        Still {
            holds: vec![self.held.clone()],
            waits_for,
            wakes: self.wakes.clone(),
        }
    }

    pub fn one_running(&self, kinds: &[JobKind]) -> Option<Asking> {
        let mut all = self.slots.iter().filter(|(key, _)| kinds.contains(&key.of));
        let run = all.find_map(|(_, slot)| slot.run.as_ref())?;
        Some(Asking(run.ends.subscribe()))
    }

    pub fn hold(&mut self, kinds: &[JobKind]) -> Still {
        let holds = kinds
            .iter()
            .map(|of| self.held_kinds.entry(*of).or_default().clone());
        Still {
            holds: holds.collect(),
            waits_for: vec![],
            wakes: self.wakes.clone(),
        }
    }

    pub fn is_held(&self, of: JobKind) -> bool {
        let held = self.held_kinds.get(&of).into_iter().chain([&self.held]);
        held.into_iter().any(|held| Arc::strong_count(held) > 1)
    }

    pub fn wakes(&self) -> Arc<Notify> {
        self.wakes.clone()
    }

    pub fn begin(&mut self, on: &G, now_ms: u64) -> Vec<Begun> {
        if Arc::strong_count(&self.held) > 1 {
            return vec![];
        }
        self.this_minute.is_at(now_ms);
        let mut running: BTreeMap<JobKind, usize> = BTreeMap::new();
        let mut due = vec![];
        for (key, slot) in &self.slots {
            if slot.run.is_some() {
                *running.entry(key.of).or_default() += 1;
                continue;
            }
            let at = slot.due_ms(self.is_open, now_ms);
            let at = at.filter(|at| *at <= now_ms);
            let goes_on_anyway = slot.asked.is_some() && slot.once.is_none();
            let is_due = slot.asked.is_some() || at.is_some();
            if is_due && (goes_on_anyway || !self.is_held(key.of)) {
                due.push((slot.asked.is_none(), at, key.clone()));
            }
        }
        due.sort();
        let mut begun = vec![];
        for (_, at, key) in due {
            let slot = self.slots.get_mut(&key).expect("it's due");
            let is_by_hand = slot.asked.is_some() && slot.wanted.is_some();
            if let Some(most) = most(key.of) {
                let shares_room = !has_its_own_pool(key.of);
                let most = if is_by_hand && shares_room {
                    MOST_AT_ONCE
                } else {
                    most
                };
                let taken = |of: &JobKind| running.get(of).copied().unwrap_or_default();
                let all: usize = running
                    .keys()
                    .filter(|of| self::most(**of).is_some() && !has_its_own_pool(**of))
                    .map(taken)
                    .sum();
                if taken(&key.of) >= most || (shares_room && all >= MOST_AT_ONCE) {
                    continue;
                }
            }
            if slot.asked.is_none() && !self.this_minute.may_begin(&key) {
                continue;
            }
            let (limit, runs) = match (slot.once.take(), &slot.wanted) {
                (Some(once), _) => once,
                (None, Some(wanted)) => {
                    let runs = (wanted.does)(on.clone(), key.which.clone());
                    (wanted.limit, runs)
                }
                (None, None) => continue,
            };
            *running.entry(key.of).or_default() += 1;
            slot.begins(now_ms, at.is_some());
            self.changed.insert(key.clone());
            begun.push(Begun { key, limit, runs });
        }
        begun
    }

    pub fn began(&mut self, key: &JobKey, stops: AbortHandle) {
        let run = self.slots.get_mut(key).and_then(|slot| slot.run.as_mut());
        if let Some(run) = run {
            run.stops = Some(stops);
        }
    }

    pub fn ended(&mut self, key: &JobKey, end: End, now_ms: u64) {
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        let Some(run) = slot.run.take() else { return };
        let outcome = match &end {
            End::Did(Ok(_)) => Ok(()),
            End::Did(Err(failed)) => Err(failed.why.clone()),
            End::Stopped => Err(STOPPED.into()),
        };
        match end {
            _ if slot.wanted.is_none() || !run.is_a_job => {}
            End::Stopped => slot.is_due = true,
            End::Did(did) => {
                let isnt_again = match &did {
                    Ok(next) => *next == Next::Never,
                    Err(failed) => failed.then == Then::Next(Next::Never),
                };
                let has_more = run.has_more && !(isnt_again && did.is_err());
                let goes_on = slot.is_due || has_more || slot.asked.is_some();
                let is_over = isnt_again && !goes_on;
                slot.rest_after(did, run.is_by_hand, longest_wait(key.of), now_ms);
                slot.is_due |= has_more && !slot.is_put_off();
                if is_over {
                    slot.wanted = None;
                }
            }
        }
        run.ends.send_replace(Some(outcome));
        if slot.is_empty() {
            self.slots.remove(key);
        }
        self.news_of(key.clone());
    }

    pub fn rests(&self, now_ms: u64) -> Option<Duration> {
        let idle = self.slots.values().filter(|slot| slot.run.is_none());
        let due = idle.filter_map(|slot| slot.due_ms(self.is_open, now_ms));
        let due = due.chain(self.this_minute.holds_back_until());
        let next = due.filter(|at| *at > now_ms).min()?;
        Some(Duration::from_millis(next - now_ms).min(LONGEST_REST))
    }

    pub fn news(&mut self) -> Vec<(JobKey, Option<JobStatus>)> {
        let changed = std::mem::take(&mut self.changed);
        let doing = |key: JobKey| {
            let doing = self.slots.get(&key).and_then(Slot::doing);
            (key, doing)
        };
        changed.into_iter().map(doing).collect()
    }

    fn news_of(&mut self, key: JobKey) {
        self.changed.insert(key);
        self.wakes.notify_one();
    }
}

impl<G> Slot<G> {
    fn begins(&mut self, now_ms: u64, is_due: bool) {
        self.is_due = false;
        let asked = self.asked.take();
        self.run = Some(Run {
            since_ms: asked.as_ref().map_or(now_ms, |asked| asked.since_ms),
            is_by_hand: asked.is_some() && !is_due,
            is_asked: asked.is_some(),
            is_a_job: self.wanted.is_some(),
            has_more: false,
            ends: asked.map_or_else(|| watch::Sender::new(None), |asked| asked.ends),
            stops: None,
        });
    }
}
