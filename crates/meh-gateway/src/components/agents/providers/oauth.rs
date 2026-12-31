mod browser;

use super::{
    super::{
        State as Agents,
        profiles::{self, name_for, was_removed},
    },
    LONGEST, NewKey, add_if, guarded, lists, now_lists, provider_of, takes,
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::{
        secrets::{EndingId, Given, Secret, SecretId, Secrets},
        work::{Did, Every, Failed, Job, Next},
    },
    log_error, now_ms,
    shared::{
        access::Caller,
        account::{changed_meanwhile, refused, whole},
        signing_in::{NOT_OPEN, form},
    },
};
use browser::{Answered, Attempt, Exchanged};
use meh_daemon_common::secrets::{is_provider_session, mark_of};
use meh_link::{
    api::{
        Hidden, News, Scope,
        background_jobs::{JobKey, JobKind},
        provider_keys::{
            EndProviderSignIn, FinishProviderSignIn, ProviderSignIn, ProviderSignInIs,
            ProviderSignInStarted, StartProviderSignIn,
        },
    },
    rpc::RpcError,
    scoped_http::ScopedHttpClient,
    shared::State as Settings,
};
use meh_proto::{
    extension::{
        ExtraParam, OAuthClient, OAuthGrant, OAuthStart, Provider, ProviderIdentity, ProviderOAuth,
        TokenBody,
    },
    id::{DeviceId, KeyId, ProfileId},
    profile::{Account, ProviderAccount},
};
use reqwest::{
    StatusCode,
    header::{ACCEPT, CONTENT_TYPE},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{sync::Notify, time::timeout};
use url::Url;

const MAX_RESPONSE: usize = 256 * 1024;
const MAX_LABEL: usize = 128;
const MAX_ID: usize = 512;
const MIN_DEVICE_EXPIRES_S: u64 = 60;
const MAX_EXPIRES_S: u64 = 30 * 24 * 60 * 60;
const DEFAULT_EXPIRES_S: u64 = 60 * 60;
const DEFAULT_DEVICE_EXPIRES_S: u64 = 10 * 60;
const MAX_DEVICE_EXPIRES_S: u64 = 60 * 60;
const BROWSER_EXPIRES_MS: u64 = 10 * 60 * 1000;
const DEFAULT_POLL_INTERVAL_S: u64 = 5;
const MAX_POLL_INTERVAL_S: u64 = 60;
const MAX_SLOW_DOWN_INTERVAL_S: u64 = 300;
const TERMINAL_TTL_MS: u64 = 30 * 1000;
const EARLY_REFRESH_COOLDOWN_MS: u64 = 30 * 1000;
const SAVES_AGAIN_AFTER: Duration = Duration::from_secs(60);
const REVOCATION_GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const JOB_LIMIT: Duration = Duration::from_secs(2 * 60);
const JOB_EVERY: Every = Every::always(Duration::from_secs(60 * 60));
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SOONEST_MS: u64 = 60 * 1000;

#[derive(Clone, Debug, Default)]
pub(in super::super) struct OAuthState {
    next_run: u64,
    runs: BTreeMap<u64, ActiveRun>,
    terminal_runs: BTreeMap<u64, u64>,
    unsaved: BTreeMap<KeyId, Unsaved>,
    refresh_gates: Arc<Mutex<BTreeMap<KeyId, Arc<tokio::sync::Mutex<RefreshGate>>>>>,
    refused_woken: Arc<Mutex<BTreeMap<KeyId, String>>>,
    in_flight_grants: Arc<Mutex<BTreeSet<EndingId>>>,
    in_flight_refreshes: Arc<(AtomicUsize, Notify)>,
}

impl OAuthState {
    pub(super) fn unsaved_keys(&self) -> impl Iterator<Item = &KeyId> {
        self.unsaved.keys()
    }
}

struct InFlightRefreshGuard {
    tracker: Arc<(AtomicUsize, Notify)>,
}

impl InFlightRefreshGuard {
    fn enter(tracker: Arc<(AtomicUsize, Notify)>) -> Self {
        tracker.0.fetch_add(1, Ordering::SeqCst);
        Self { tracker }
    }
}

impl Drop for InFlightRefreshGuard {
    fn drop(&mut self) {
        if self.tracker.0.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.tracker.1.notify_waiters();
        }
    }
}

impl PartialEq for OAuthState {
    fn eq(&self, other: &Self) -> bool {
        self.next_run == other.next_run && self.unsaved == other.unsaved
    }
}

#[derive(Clone, Debug)]
struct ActiveRun {
    caller: Caller,
    asked: StartProviderSignIn,
    provider: Provider,
    oauth: ProviderOAuth,
    provider_name: String,
    flow: Flow,
    expires_at_ms: u64,
    shown: ProviderSignIn,
}

#[derive(Clone, Debug)]
enum Flow {
    DeviceCode(DevicePoll),
    Browser(Attempt),
}

#[derive(Clone, Debug)]
struct DevicePoll {
    client_id: String,
    device_code: String,
    interval_s: u64,
    failures: u32,
}

#[derive(Clone, Debug, Default)]
struct RefreshGate {
    last_early_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Unsaved {
    was: Secret,
    is: Secret,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct ProviderSession {
    pub provider: String,
    #[serde(default)]
    pub device_authorization: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    #[serde(default)]
    pub body: TokenBody,
    pub identity: ProviderAccount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Tokens>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Tokens {
    pub access: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    pub ends_ms: u64,
    pub lasts_ms: u64,
}

impl ProviderSession {
    pub(super) fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub(super) fn kept(&self) -> String {
        serde_json::to_string(self).expect("a provider OAuth session is always valid JSON")
    }

    pub(super) fn access_at(&self, now: u64) -> Option<(&str, u64)> {
        let tokens = self.tokens.as_ref().filter(|t| t.ends_ms > now)?;
        Some((&tokens.access, tokens.ends_ms))
    }

    fn margin_ms(lasts_ms: u64) -> u64 {
        let third = lasts_ms / 3;
        let capped = (20 * 60 * 1000).min(third).max(SOONEST_MS);
        capped.min((lasts_ms / 2).max(1))
    }

    pub(super) fn needs_renewing(&self, now: u64) -> bool {
        let Some(tokens) = self.tokens.as_ref() else {
            return false;
        };
        if tokens.refresh.is_none() {
            return false;
        }
        let margin = Self::margin_ms(tokens.lasts_ms);
        tokens.ends_ms <= now.saturating_add(margin)
    }

    pub(super) fn is_expired_at(&self, now: u64) -> bool {
        self.access_at(now).is_none()
    }

    pub(super) fn next_ms(&self, now: u64) -> Option<u64> {
        let tokens = self.tokens.as_ref()?;
        if tokens.refresh.is_none() {
            return (tokens.ends_ms > now).then_some(tokens.ends_ms);
        }
        let margin = Self::margin_ms(tokens.lasts_ms);
        Some(if self.needs_renewing(now) {
            let remaining = tokens.ends_ms.saturating_sub(now);
            if remaining == 0 {
                now + SOONEST_MS
            } else {
                now + SOONEST_MS.min(remaining).max(remaining / 2)
            }
        } else {
            tokens.ends_ms.saturating_sub(margin)
        })
    }

    pub(super) fn end(&mut self) {
        self.tokens = None;
    }
}

fn secret_id(key: KeyId) -> SecretId {
    SecretId::ProviderSession { key }
}

fn refresh_job_key(key: KeyId) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider/{key}"))
}

fn flow_job_key(run: u64) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider-flow/{run}"))
}

fn flow_gc_job_key(run: u64) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider-flow-gc/{run}"))
}

pub(super) fn held(
    state: &Agents,
    secrets: &Secrets,
    key: KeyId,
) -> Option<(Secret, ProviderSession)> {
    let kept = secrets.get(&secret_id(key))?;
    let unsaved = state.provider_oauth.unsaved.get(&key);
    let newer = unsaved.filter(|it| it.was == *kept).map(|it| &it.is);
    let newest = newer.unwrap_or(kept);
    Some((kept.clone(), ProviderSession::read(newest.reveal())?))
}

pub(super) fn current_access(view: &View, key: KeyId) -> Option<(String, u64)> {
    let (_, session) = held(view.mine(), view.secrets(), key)?;
    let (access, ends_ms) = session.access_at(now_ms())?;
    Some((access.to_owned(), ends_ms))
}

pub fn token_to_lend(state: &Agents, secrets: &Secrets, key: KeyId) -> Option<(String, u64)> {
    let (_, session) = held(state, secrets, key)?;
    let (access, ends_ms) = session.access_at(now_ms())?;
    Some((access.to_owned(), ends_ms))
}

pub(super) fn secret_matches(step: &mut Step, key: KeyId, secret: &str) -> bool {
    let kept = step.secrets().get(&secret_id(key)).cloned();
    let Some(kept) = kept else {
        return false;
    };
    let unsaved = step.mine::<Agents>().provider_oauth.unsaved.get(&key);
    let newer = unsaved.filter(|it| it.was == kept).map(|it| &it.is);
    let newest = newer.unwrap_or(&kept);
    ProviderSession::read(newest.reveal())
        .and_then(|session| session.tokens)
        .is_some_and(|tokens| tokens.access == secret)
}

pub(super) fn is_oauth_key(settings: &Settings, key: KeyId) -> bool {
    settings
        .paid_with(key)
        .any(|(_, profile)| profile.account.is_oauth_provider())
}

pub(super) fn sync_expired(view: &mut View) {
    let now = now_ms();
    let state = view.mine::<Agents>();
    let secrets = view.secrets();
    let settings = &view.index().state;
    let expired: BTreeSet<KeyId> = settings
        .keys
        .keys()
        .copied()
        .filter(|key| is_oauth_key(settings, *key))
        .filter(|key| match held(state, secrets, *key) {
            Some((_, session)) => session.is_expired_at(now),
            None => true,
        })
        .collect();
    if view.index().oauth_expired != expired {
        view.show(News::OAuthExpired { keys: expired });
    }
}

pub(in super::super) fn follow(view: &mut View) {
    sync_expired(view);
    want_flows(view);
    want_refreshes(view);
    want_revocations(view);
}

fn want_flows(view: &mut View) {
    let runs: Vec<u64> = view
        .mine::<Agents>()
        .provider_oauth
        .runs
        .keys()
        .copied()
        .collect();
    let terminal: Vec<(u64, u64)> = view
        .mine::<Agents>()
        .provider_oauth
        .terminal_runs
        .iter()
        .map(|(run, at)| (*run, *at))
        .collect();
    let now = now_ms();
    view.work(|work| {
        for run in runs {
            let job = Job {
                key: flow_job_key(run),
                every: JOB_EVERY,
                last_ms: None,
                limit: JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, goes_on_with_flow);
        }
        for (run, at) in terminal {
            let job = Job {
                key: flow_gc_job_key(run),
                every: JOB_EVERY,
                last_ms: None,
                limit: JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, cleans_terminal_flow);
            work.at(&flow_gc_job_key(run), at, now);
        }
    });
}

async fn cleans_terminal_flow(gateway: Gateway, which: String) -> Did {
    let Some(run_str) = which.strip_prefix("provider-flow-gc/") else {
        return Ok(Next::Never);
    };
    let Ok(run) = run_str.parse::<u64>() else {
        return Ok(Next::Never);
    };
    gateway.with(|core| {
        let mut view = core.view();
        let removed = view
            .mine_mut::<Agents>()
            .provider_oauth
            .terminal_runs
            .remove(&run);
        if removed.is_some() {
            view.show(News::ProviderSignIn { run, is: None });
        }
    });
    Ok(Next::Never)
}

fn reschedule_refresh(view: &mut View, key: KeyId) {
    let now = now_ms();
    let next = held(view.mine(), view.secrets(), key).and_then(|(_, session)| session.next_ms(now));
    if let Some(at) = next {
        let job = Job {
            key: refresh_job_key(key),
            every: JOB_EVERY,
            last_ms: None,
            limit: JOB_LIMIT,
            is_shown: false,
        };
        view.work(|work| {
            work.want(job, looks_after_refresh);
            work.at(&refresh_job_key(key), at, now);
        });
    }
}

fn worker_refused_oauth_key(view: &View, key: KeyId) -> bool {
    let index = view.index();
    let profiles: BTreeSet<ProfileId> = index.state.paid_with(key).map(|(id, _)| *id).collect();
    if profiles.is_empty() {
        return false;
    }
    index.workers.iter().any(|(device, info)| {
        index.device(*device).is_online()
            && info.agents.refused.iter().any(|id| profiles.contains(id))
    })
}

fn want_refreshes(view: &mut View) {
    let now = now_ms();
    let state = view.mine::<Agents>();
    let mut keys: BTreeSet<KeyId> = view
        .secrets()
        .provider_sessions()
        .filter(|key| {
            held(state, view.secrets(), *key)
                .is_some_and(|(_, session)| session.next_ms(now).is_some())
        })
        .chain(state.provider_oauth.unsaved.keys().copied())
        .collect();
    let mut wake_now = Vec::new();
    for key in view.secrets().provider_sessions().collect::<Vec<_>>() {
        if worker_refused_oauth_key(view, key)
            && let Some((_, session)) = held(view.mine(), view.secrets(), key)
            && let Some((access, _)) = session.access_at(now)
            && session
                .tokens
                .as_ref()
                .and_then(|t| t.refresh.as_deref())
                .is_some_and(|r| !r.is_empty())
        {
            let mark = mark_of(access);
            let mut woken = view
                .mine::<Agents>()
                .provider_oauth
                .refused_woken
                .lock()
                .unwrap();
            if woken.get(&key).map(String::as_str) != Some(mark.as_str()) {
                woken.insert(key, mark);
                keys.insert(key);
                wake_now.push(key);
            }
        }
    }
    view.work(|work| {
        for key in keys {
            let job = Job {
                key: refresh_job_key(key),
                every: JOB_EVERY,
                last_ms: None,
                limit: JOB_LIMIT,
                is_shown: false,
            };
            work.want(job, looks_after_refresh);
        }
        for key in wake_now {
            let _ = work.now(&refresh_job_key(key), now);
        }
    });
}

fn want_revocations(view: &mut View) {
    let jobs: Vec<_> = view
        .secrets()
        .to_end()
        .iter()
        .filter(|(_, its)| is_provider_session(&its.name))
        .map(|(id, _)| Job {
            key: JobKey::new(JobKind::EndingSignIns, id.to_string()),
            every: JOB_EVERY,
            last_ms: None,
            limit: JOB_LIMIT,
            is_shown: false,
        })
        .collect();
    view.work(|work| {
        jobs.into_iter()
            .for_each(|job| work.want(job, ends_revocation))
    });
}

pub(in super::super) fn forget_devices(step: &mut Step, devices: &[DeviceId]) {
    let to_cancel: Vec<u64> = step
        .mine::<Agents>()
        .provider_oauth
        .runs
        .iter()
        .filter(|(_, run)| devices.contains(&run.caller.device()))
        .map(|(id, _)| *id)
        .collect();
    if to_cancel.is_empty() {
        return;
    }
    for run in &to_cancel {
        step.show(News::ProviderSignIn {
            run: *run,
            is: None,
        });
    }
    step.change(move |state: &mut Agents| {
        for run in to_cancel {
            state.provider_oauth.runs.remove(&run);
        }
    });
}

pub(super) fn forget_keys(step: &mut Step, gone: &[KeyId]) {
    if gone.is_empty() {
        return;
    }
    let unsaved_to_end: Vec<(KeyId, String)> = gone
        .iter()
        .filter_map(|key| {
            let unsaved = step.mine::<Agents>().provider_oauth.unsaved.get(key)?;
            let id = secret_id(*key);
            let stored = step.secrets().get(&id).map(|s| s.reveal());
            (stored != Some(unsaved.is.reveal())).then(|| (*key, unsaved.is.reveal().to_owned()))
        })
        .collect();
    for (key, value) in unsaved_to_end {
        step.secrets().must_end(&secret_id(key), value);
    }
    let gone = gone.to_vec();
    step.change(move |state: &mut Agents| {
        state
            .provider_oauth
            .unsaved
            .retain(|key, _| !gone.contains(key));
        if let Ok(mut gates) = state.provider_oauth.refresh_gates.lock() {
            gates.retain(|key, _| !gone.contains(key));
        }
        if let Ok(mut woken) = state.provider_oauth.refused_woken.lock() {
            woken.retain(|key, _| !gone.contains(key));
        }
    });
}

pub(in super::super) async fn wait_in_flight(gateway: &Gateway) {
    let tracker = gateway.with(|core| {
        let view = core.view();
        view.mine::<Agents>()
            .provider_oauth
            .in_flight_refreshes
            .clone()
    });
    while tracker.0.load(Ordering::SeqCst) > 0 {
        let notified = tracker.1.notified();
        if tracker.0.load(Ordering::SeqCst) == 0 {
            break;
        }
        notified.await;
    }
}

pub fn keep_unsaved(gateway: &Gateway) -> Result<()> {
    let keys: Vec<KeyId> = gateway.with(|core| {
        let view = core.view();
        view.mine::<Agents>()
            .provider_oauth
            .unsaved
            .keys()
            .copied()
            .collect()
    });
    let mut first_err = None;
    for key in keys {
        if let Err(err) = save_unsaved(gateway, key)
            && first_err.is_none()
        {
            first_err = Some(err);
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

pub async fn renew_now(gateway: &Gateway) {
    let keys: Vec<KeyId> = gateway.with(|core| {
        let mut view = core.view();
        want_refreshes(&mut view);
        view.secrets().provider_sessions().collect()
    });
    for key in keys {
        let _ = refresh_single_flight(gateway.clone(), key, None).await;
    }
}

fn gate_for(gateway: &Gateway, key: KeyId) -> Arc<tokio::sync::Mutex<RefreshGate>> {
    gateway.with(|core| {
        let view = core.view();
        let gates = &view.mine::<Agents>().provider_oauth.refresh_gates;
        gates
            .lock()
            .unwrap()
            .entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(RefreshGate::default())))
            .clone()
    })
}

async fn looks_after_refresh(gateway: Gateway, which: String) -> Did {
    let Some(key_str) = which.strip_prefix("provider/") else {
        return Ok(Next::Never);
    };
    let Ok(key) = key_str.parse::<KeyId>() else {
        return Ok(Next::Never);
    };
    let saved = save_unsaved(&gateway, key);
    let (needs, refused_mark) = gateway.with(|core| {
        let view = core.view();
        let now = now_ms();
        let Some((_, session)) = held(view.mine(), view.secrets(), key) else {
            return (false, None);
        };
        let needs = session.needs_renewing(now);
        let refused_mark = if !needs && worker_refused_oauth_key(&view, key) {
            session.access_at(now).map(|(access, _)| mark_of(access))
        } else {
            None
        };
        (needs, refused_mark)
    });
    if needs {
        refresh_single_flight(gateway.clone(), key, None).await?;
    } else if let Some(mark) = refused_mark {
        if let Err(err) = refresh_single_flight(gateway.clone(), key, Some(&mark)).await {
            let is_still_active = gateway.with(|core| {
                let mut view = core.view();
                if let Ok(mut woken) = view.mine::<Agents>().provider_oauth.refused_woken.lock() {
                    woken.remove(&key);
                }
                sync_expired(&mut view);
                held(view.mine(), view.secrets(), key)
                    .is_some_and(|(_, session)| session.access_at(now_ms()).is_some())
            });
            if is_still_active {
                return Ok(Next::At(now_ms().saturating_add(EARLY_REFRESH_COOLDOWN_MS)));
            }
            return Err(err.into());
        }
    } else {
        saved?;
        gateway.with(|core| {
            let mut view = core.view();
            sync_expired(&mut view);
        });
    }
    Ok(gateway.with(|core| {
        let view = core.view();
        let next = held(view.mine(), view.secrets(), key)
            .and_then(|(_, session)| session.next_ms(now_ms()));
        next.map_or(Next::Never, Next::At)
    }))
}

pub(super) async fn refresh_single_flight(
    gateway: Gateway,
    key: KeyId,
    rejected_mark: Option<&str>,
) -> Result<String> {
    let tracker = gateway.with(|core| {
        let view = core.view();
        view.mine::<Agents>()
            .provider_oauth
            .in_flight_refreshes
            .clone()
    });
    let _in_flight = InFlightRefreshGuard::enter(tracker);
    let gate = gate_for(&gateway, key);
    let mut guard = gate.lock().await;
    let now = now_ms();
    let current = gateway.with(|core| {
        let view = core.view();
        let http = guarded(&view)?;
        let Some((was, session)) = held(view.mine(), view.secrets(), key) else {
            return Err(refused("that account is no longer signed in"));
        };
        Result::Ok((http, was, session))
    })?;
    let (http, was, mut session) = current;

    if let Some(mark) = rejected_mark
        && let Some((access, _)) = session.access_at(now)
        && mark_of(access) != mark
    {
        return Ok(access.to_owned());
    }
    if rejected_mark.is_none()
        && !session.needs_renewing(now)
        && let Some((access, _)) = session.access_at(now)
    {
        return Ok(access.to_owned());
    }
    if rejected_mark.is_some()
        && now.saturating_sub(guard.last_early_ms) < EARLY_REFRESH_COOLDOWN_MS
    {
        return Err(refused(
            "sign-in refresh is cooling down; try again shortly",
        ));
    }
    let Some(refresh_token) = session
        .tokens
        .as_ref()
        .and_then(|t| t.refresh.clone())
        .filter(|r| !r.is_empty())
    else {
        session.end();
        store_unsaved_and_save(&gateway, key, was, &session)?;
        return Err(refused("this account wants you to sign in again"));
    };
    if rejected_mark.is_some() {
        guard.last_early_ms = now;
    }

    match exchange_refresh(&http, &session, &refresh_token).await {
        Ok(granted) => {
            let new_access = granted.access_token.clone();
            let lasts_ms = clamp_expires_ms(granted.expires_in);
            let next_refresh = granted
                .refresh_token
                .filter(|r| !r.trim().is_empty())
                .or(Some(refresh_token));
            session.tokens = Some(Tokens {
                access: granted.access_token,
                refresh: next_refresh,
                ends_ms: now_ms().saturating_add(lasts_ms),
                lasts_ms,
            });
            store_unsaved_and_save(&gateway, key, was, &session)?;
            Ok(new_access)
        }
        Err(RefreshError::Over) => {
            session.end();
            let _ = store_unsaved_and_save(&gateway, key, was, &session);
            Err(refused("this account wants you to sign in again"))
        }
        Err(RefreshError::WrongClient(msg)) => {
            tracing::warn!(%msg, "provider OAuth client rejected during refresh");
            gateway.with(|core| {
                let mut view = core.view();
                sync_expired(&mut view);
            });
            Err(refused(msg))
        }
        Err(RefreshError::Transient(msg)) => {
            tracing::warn!(%msg, "couldn't renew a provider OAuth sign-in");
            gateway.with(|core| {
                let mut view = core.view();
                sync_expired(&mut view);
            });
            Err(refused(msg))
        }
    }
}

fn store_unsaved_and_save(
    gateway: &Gateway,
    key: KeyId,
    was: Secret,
    session: &ProviderSession,
) -> Result<()> {
    let is = Secret::new(session.kept());
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<Agents>()
            .provider_oauth
            .unsaved
            .insert(key, Unsaved { was, is });
    });
    save_unsaved(gateway, key)?;
    gateway.with(|core| {
        let mut view = core.view();
        sync_expired(&mut view);
        want_refreshes(&mut view);
        reschedule_refresh(&mut view, key);
    });
    Ok(())
}

fn save_unsaved(gateway: &Gateway, key: KeyId) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let unsaved = view
            .mine::<Agents>()
            .provider_oauth
            .unsaved
            .get(&key)
            .cloned();
        let Some(it) = unsaved else {
            return Ok(());
        };
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let id = secret_id(key);
            let secrets = step.secrets();
            match secrets.get(&id) {
                Some(held) if *held == it.was => {
                    secrets.renew(&id.to_string(), it.is.reveal().to_owned());
                }
                Some(_) | None => {
                    secrets.must_end(&id, it.is.reveal().to_owned());
                }
            }
            step.change(move |state: &mut Agents| {
                state.provider_oauth.unsaved.remove(&key);
            });
            Ok(())
        });
        if let Err(error) = &saved {
            meh_telemetry::report!(error, "couldn't save a provider OAuth sign-in");
            let now = now_ms();
            let soon = now + SAVES_AGAIN_AFTER.as_millis() as u64;
            core.view()
                .work(|work| work.at(&refresh_job_key(key), soon, now));
        }
        saved
    })
}

async fn ends_revocation(gateway: Gateway, which: String) -> Did {
    let found = gateway.with(|core| {
        let view = core.view();
        let id: EndingId = which.parse().ok()?;
        let its = view.secrets().to_end().get(&id)?.clone();
        if !is_provider_session(&its.name) {
            return None;
        }
        let in_flight = view
            .mine::<Agents>()
            .provider_oauth
            .in_flight_grants
            .lock()
            .unwrap()
            .contains(&id);
        if in_flight {
            return Some((id, its.since_ms, None, None, true));
        }
        let session = ProviderSession::read(its.value.reveal());
        let http = guarded(&view).ok()?;
        let still_active = session.as_ref().is_some_and(|ending| {
            let ending_refresh = ending.tokens.as_ref().and_then(|t| t.refresh.as_deref());
            let ending_access = ending.tokens.as_ref().map(|t| t.access.as_str());
            view.secrets().provider_sessions().any(|key| {
                held(view.mine(), view.secrets(), key).is_some_and(|(_, active)| {
                    let same_refresh = ending_refresh.is_some()
                        && active.tokens.as_ref().and_then(|t| t.refresh.as_deref())
                            == ending_refresh;
                    let same_access = ending_refresh.is_none()
                        && ending_access.is_some()
                        && active.tokens.as_ref().map(|t| t.access.as_str()) == ending_access;
                    same_refresh || same_access
                })
            })
        });
        Some((
            id,
            its.since_ms,
            session.filter(|_| !still_active),
            Some(http),
            false,
        ))
    });
    let Some((id, since_ms, session, http, defer)) = found else {
        return Ok(Next::Never);
    };
    if defer {
        return Ok(Next::At(now_ms().saturating_add(10_000)));
    }
    let Some(http) = http else {
        return Ok(Next::Never);
    };
    let too_old = now_ms().saturating_sub(since_ms) > REVOCATION_GIVES_UP_AFTER.as_millis() as u64;
    if let Some(session) = session.filter(|_| !too_old)
        && let Err(error) = revoke_session(&http, &session).await
    {
        tracing::warn!("exception.message" = %error, "couldn't end a provider OAuth sign-in");
        return Err(Failed::from(RpcError::from(error)));
    }
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().has_ended(id);
            Ok(())
        })
    })?;
    Ok(Next::Never)
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: StartProviderSignIn,
) -> Result<ProviderSignInStarted> {
    let (http, provider, oauth, provider_name) = gateway.with(|core| {
        let view = core.view();
        let settings = &view.index().state;
        let (provider, name) = provider_of(settings, &asked.provider)?;
        let oauth = provider
            .oauth
            .clone()
            .ok_or_else(|| refused(format!("{name} doesn't support browser sign-in")))?;
        if let Some(key) = asked.key {
            let Some((_, existing)) = settings.paid_with(key).next() else {
                return Err(was_removed());
            };
            if existing.account.provider() != Some(&*asked.provider) {
                return Err(refused("that profile belongs to another provider"));
            }
            let gets_a_key = matches!(oauth.grant, OAuthGrant::ApiKey { .. });
            match existing.account.is_oauth_provider() {
                true if gets_a_key => {
                    return Err(refused("this profile uses a sign-in, not an API key"));
                }
                false if !gets_a_key => {
                    return Err(refused("this profile uses an API key, not browser sign-in"));
                }
                _ => {}
            }
        }
        Result::Ok((guarded(&view)?, provider, oauth, name))
    })?;

    let Begun {
        flow,
        url,
        code,
        lasts_ms,
        first_after_ms,
    } = begin(&http, &oauth, asked.redirect.clone(), &provider_name).await?;
    let now = now_ms();
    let expires_at_ms = now.saturating_add(lasts_ms);

    let run = gateway.with(|core| {
        let mut view = core.view();
        let state = &mut view.mine_mut::<Agents>().provider_oauth;
        let run = now.max(state.next_run.saturating_add(1)).max(1);
        state.next_run = run;
        let shown = ProviderSignIn {
            run,
            provider: asked.provider.clone(),
            key: asked.key,
            url: url.clone(),
            code: code.clone(),
            expires_at_ms,
            is: ProviderSignInIs::Waiting,
        };
        let caller_device = caller.device();
        state.runs.insert(
            run,
            ActiveRun {
                caller,
                asked,
                provider,
                oauth,
                provider_name: provider_name.clone(),
                flow,
                expires_at_ms,
                shown: shown.clone(),
            },
        );
        view.show(News::ProviderSignIn {
            run,
            is: Some(shown),
        });
        want_flows(&mut view);
        let first_at = now.saturating_add(first_after_ms).min(expires_at_ms);
        view.work(|work| {
            work.at(&flow_job_key(run), first_at, now);
        });
        let noted = core.note(
            caller_device,
            &[format!("started signing in to {provider_name}")],
        );
        log_error("couldn't write the audit log", noted);
        run
    });

    Ok(ProviderSignInStarted {
        run,
        url,
        code,
        expires_at_ms,
    })
}

struct Begun {
    flow: Flow,
    url: String,
    code: String,
    lasts_ms: u64,
    first_after_ms: u64,
}

async fn begin(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    redirect: Option<String>,
    provider_name: &str,
) -> Result<Begun> {
    match (&oauth.start, &oauth.grant) {
        (
            OAuthStart::DeviceCode { url: at },
            OAuthGrant::Session {
                client: OAuthClient::Known(client_id),
                ..
            },
        ) => {
            let device = request_device_code(http, oauth, at, client_id).await?;
            let url = resolve_verification_url(at, &device)?;
            let expires_s = device
                .expires_in
                .unwrap_or(DEFAULT_DEVICE_EXPIRES_S)
                .clamp(MIN_DEVICE_EXPIRES_S, MAX_DEVICE_EXPIRES_S);
            let interval_s = device
                .interval
                .unwrap_or(DEFAULT_POLL_INTERVAL_S)
                .clamp(1, MAX_POLL_INTERVAL_S);
            Ok(Begun {
                flow: Flow::DeviceCode(DevicePoll {
                    client_id: client_id.clone(),
                    device_code: device.device_code,
                    interval_s,
                    failures: 0,
                }),
                url,
                code: device.user_code,
                lasts_ms: expires_s * 1000,
                first_after_ms: interval_s * 1000,
            })
        }
        (
            OAuthStart::Browser {
                url: at,
                redirect_param,
            },
            _,
        ) => {
            let at = (&**at, &**redirect_param);
            let (url, attempt) = browser::begin(http, oauth, at, redirect, provider_name).await?;
            Ok(Begun {
                flow: Flow::Browser(attempt),
                url,
                code: String::new(),
                lasts_ms: BROWSER_EXPIRES_MS,
                first_after_ms: BROWSER_EXPIRES_MS,
            })
        }
        (OAuthStart::DeviceCode { .. }, _) => Err(refused(format!(
            "{provider_name} can't sign in with a code"
        ))),
    }
}

pub async fn finish(
    gateway: Gateway,
    caller: Caller,
    FinishProviderSignIn {
        provider,
        run,
        back,
    }: FinishProviderSignIn,
) -> Result<()> {
    let ended = gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let state = &mut view.mine_mut::<Agents>().provider_oauth;
        if state.terminal_runs.contains_key(&run) {
            return Ok(None);
        }
        let is_its = |its: &&mut ActiveRun| {
            its.asked.provider == provider
                && its.caller.device() == caller.device()
                && its.expires_at_ms > now
        };
        let active = state.runs.get_mut(&run).filter(is_its);
        let active = active.ok_or_else(|| refused(NOT_OPEN))?;
        let Flow::Browser(attempt) = &mut active.flow else {
            return Err(refused(NOT_OPEN));
        };
        let name = &active.provider_name;
        match attempt.is_answered_by(&back)? {
            Answered::Again => Ok(None),
            Answered::Denied => Ok(Some(format!("Sign-in was denied in {name}."))),
            Answered::Failed => Ok(Some(format!("{name} couldn't sign you in. Start again."))),
            Answered::Code => {
                active.shown.is = ProviderSignInIs::Checking;
                let shown = active.shown.clone();
                view.show(News::ProviderSignIn {
                    run,
                    is: Some(shown),
                });
                view.work(|work| {
                    let _ = work.now(&flow_job_key(run), now);
                });
                Result::Ok(None)
            }
        }
    })?;
    if let Some(why) = ended {
        update_run_stage(&gateway, run, ProviderSignInIs::Failed { why });
    }
    Ok(())
}

pub async fn end(
    gateway: Gateway,
    _caller: Caller,
    EndProviderSignIn { provider, run }: EndProviderSignIn,
) -> Result<()> {
    gateway.with(|core| {
        let mut view = core.view();
        let removed_active = {
            let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
            let matches = runs
                .get(&run)
                .is_some_and(|its| its.asked.provider == provider);
            matches.then(|| runs.remove(&run)).flatten().is_some()
        };
        let removed_terminal = view
            .mine_mut::<Agents>()
            .provider_oauth
            .terminal_runs
            .remove(&run)
            .is_some();
        if removed_active || removed_terminal {
            view.show(News::ProviderSignIn { run, is: None });
            want_flows(&mut view);
        }
    });
    Ok(())
}

fn update_run_stage(gateway: &Gateway, run: u64, is: ProviderSignInIs) -> bool {
    gateway.with(|core| {
        let mut view = core.view();
        let shown = {
            let state = &mut view.mine_mut::<Agents>().provider_oauth;
            let Some(active) = state.runs.get_mut(&run) else {
                return false;
            };
            active.shown.is = is.clone();
            if is.is_over() {
                active.shown.url.clear();
                active.shown.code.clear();
            }
            let shown = active.shown.clone();
            if is.is_over() {
                state.runs.remove(&run);
                state
                    .terminal_runs
                    .insert(run, now_ms().saturating_add(TERMINAL_TTL_MS));
            }
            shown
        };
        view.show(News::ProviderSignIn {
            run,
            is: Some(shown),
        });
        if is.is_over() {
            want_flows(&mut view);
        }
        true
    })
}

async fn goes_on_with_flow(gateway: Gateway, which: String) -> Did {
    let Some(run_str) = which.strip_prefix("provider-flow/") else {
        return Ok(Next::Never);
    };
    let Ok(run) = run_str.parse::<u64>() else {
        return Ok(Next::Never);
    };
    let snapshot = gateway.with(|core| {
        let mut view = core.view();
        let http = guarded(&view).ok()?;
        let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
        let its = runs.get_mut(&run)?;
        let code = match &mut its.flow {
            Flow::Browser(attempt) => attempt.take_code(),
            Flow::DeviceCode(_) => None,
        };
        Some((http, its.clone(), code))
    });
    let Some((http, active, code)) = snapshot else {
        return Ok(Next::Never);
    };
    let is_answered = matches!(&active.flow, Flow::Browser(attempt) if attempt.is_answered());
    if now_ms() >= active.expires_at_ms && !is_answered {
        let why = match active.flow {
            Flow::DeviceCode(_) => "Sign-in code expired. Start again to get a new code.",
            Flow::Browser(_) => "That sign-in took too long. Start again.",
        };
        return fails(&gateway, run, why.into());
    }
    match (&active.flow, code) {
        (Flow::DeviceCode(poll), _) => polls_device_flow(&gateway, &http, run, &active, poll).await,
        (Flow::Browser(attempt), Some(code)) => {
            exchanges_code(&gateway, &http, run, &active, attempt, code).await
        }
        (Flow::Browser(_), None) if is_answered => fails(
            &gateway,
            run,
            "That sign-in was interrupted. Start again.".into(),
        ),
        (Flow::Browser(_), None) => Ok(Next::At(active.expires_at_ms)),
    }
}

fn fails(gateway: &Gateway, run: u64, why: String) -> Did {
    update_run_stage(gateway, run, ProviderSignInIs::Failed { why });
    Ok(Next::Never)
}

fn polls_again(gateway: &Gateway, run: u64, changes: impl FnOnce(&mut DevicePoll)) -> Did {
    let next_at = gateway.with(|core| {
        let mut view = core.view();
        let runs = &mut view.mine_mut::<Agents>().provider_oauth.runs;
        let its = runs.get_mut(&run)?;
        let Flow::DeviceCode(poll) = &mut its.flow else {
            return None;
        };
        changes(poll);
        let after = poll.interval_s * 1000;
        Some(now_ms().saturating_add(after).min(its.expires_at_ms))
    });
    Ok(next_at.map_or(Next::Never, Next::At))
}

async fn polls_device_flow(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    poll: &DevicePoll,
) -> Did {
    match poll_device_token(http, &active.oauth, poll).await {
        PollOutcome::Pending => polls_again(gateway, run, |poll| poll.failures = 0),
        PollOutcome::SlowDown => polls_again(gateway, run, |poll| {
            poll.failures = 0;
            poll.interval_s = (poll.interval_s + 5).min(MAX_SLOW_DOWN_INTERVAL_S);
        }),
        PollOutcome::Transient => polls_again(gateway, run, |poll| {
            poll.failures = poll.failures.saturating_add(1);
            poll.interval_s = (poll.interval_s.saturating_mul(1 << poll.failures.min(4)))
                .min(MAX_POLL_INTERVAL_S);
        }),
        PollOutcome::Denied => fails(
            gateway,
            run,
            format!("Sign-in was denied in {}.", active.provider_name),
        ),
        PollOutcome::Expired => fails(
            gateway,
            run,
            "Sign-in code expired. Start again to get a new code.".into(),
        ),
        PollOutcome::Failed(why) => fails(gateway, run, why),
        PollOutcome::Granted(token) => {
            keeps_session(gateway, http, run, active, &poll.client_id, token).await
        }
    }
}

async fn exchanges_code(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    attempt: &Attempt,
    code: String,
) -> Did {
    let name = &active.provider_name;
    match browser::exchange(http, &active.oauth, attempt, code, name).await {
        Ok(Exchanged::Session(token)) => {
            keeps_session(gateway, http, run, active, attempt.client_id(), token).await
        }
        Ok(Exchanged::ApiKey(secret)) => {
            let is = match keeps_key(gateway, run, active, secret).await {
                Ok((profile, key)) => ProviderSignInIs::Done { profile, key },
                Err(err) => ProviderSignInIs::Failed {
                    why: format!(
                        "{err}. {name} made a key that meh doesn't use. You can delete it there."
                    ),
                },
            };
            update_run_stage(gateway, run, is);
            Ok(Next::Never)
        }
        Err(why) => fails(gateway, run, why),
    }
}

async fn keeps_key(
    gateway: &Gateway,
    run: u64,
    active: &ActiveRun,
    secret: Hidden,
) -> Result<(ProfileId, KeyId)> {
    let asked = &active.asked;
    let id = match asked.key {
        Some(key) => gateway.with(|core| {
            let view = core.view();
            let its = view.index().state.paid_with(key).next();
            its.map(|(id, _)| *id).ok_or_else(was_removed)
        })?,
        None => asked.profile,
    };
    let new = NewKey {
        provider: asked.provider.clone(),
        secret,
        name: asked.name.clone(),
        agents: asked.agents.clone(),
    };
    let key = asked.key;
    let is_wanted = move |step: &mut Step| {
        if !step.mine::<Agents>().provider_oauth.runs.contains_key(&run) {
            return Err(refused("sign-in was cancelled"));
        }
        let its = step.settings().profiles.get(&id);
        match its.and_then(|its| its.account.provider_key()) == key
            && its.is_some() == key.is_some()
        {
            true => Ok(()),
            false => Err(changed_meanwhile()),
        }
    };
    let group = asked.group.clone();
    let caller = active.caller.clone();
    let id = add_if(gateway.clone(), caller, (id, group), new, is_wanted).await?;
    let key = gateway.with(|core| {
        let view = core.view();
        let its = view.index().state.profiles.get(&id);
        its.and_then(|its| its.account.provider_key())
    });
    Ok((id, key.ok_or_else(was_removed)?))
}

fn session_for(
    active: &ActiveRun,
    client_id: &str,
    identity: ProviderAccount,
    tokens: Tokens,
) -> ProviderSession {
    let device_authorization = match &active.oauth.start {
        OAuthStart::DeviceCode { url } => url.clone(),
        OAuthStart::Browser { .. } => String::new(),
    };
    let revocation_endpoint = match &active.oauth.grant {
        OAuthGrant::Session { revocation, .. } => revocation.clone(),
        OAuthGrant::ApiKey { .. } => None,
    };
    ProviderSession {
        provider: active.asked.provider.clone(),
        device_authorization,
        token_endpoint: active.oauth.token.clone(),
        revocation_endpoint,
        client_id: client_id.to_owned(),
        body: active.oauth.body,
        identity,
        tokens: Some(tokens),
    }
}

async fn keeps_session(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    client_id: &str,
    token: TokenReply,
) -> Did {
    let lasts_ms = clamp_expires_ms(token.expires_in);
    let tokens = Tokens {
        access: token.access_token,
        refresh: token.refresh_token.filter(|r| !r.trim().is_empty()),
        ends_ms: now_ms().saturating_add(lasts_ms),
        lasts_ms,
    };
    let nobody = ProviderAccount {
        subject: String::new(),
        account_id: None,
        label: None,
        workspace: None,
    };
    let session = session_for(active, client_id, nobody, tokens);
    let pending_end = save_pending_end(gateway, &session);

    if !update_run_stage(gateway, run, ProviderSignInIs::Checking) {
        release_pending_end(gateway, http, pending_end, &session).await;
        return Ok(Next::Never);
    }
    match complete_session(gateway, http, run, active, session.clone(), pending_end).await {
        Ok((profile, key)) => {
            if let Some(id) = pending_end {
                gateway.with(|core| {
                    let view = core.view();
                    view.mine::<Agents>()
                        .provider_oauth
                        .in_flight_grants
                        .lock()
                        .unwrap()
                        .remove(&id);
                });
            }
            update_run_stage(gateway, run, ProviderSignInIs::Done { profile, key });
            Ok(Next::Never)
        }
        Err(err) => {
            release_pending_end(gateway, http, pending_end, &session).await;
            fails(gateway, run, err.to_string())
        }
    }
}

fn save_pending_end(gateway: &Gateway, session: &ProviderSession) -> Option<EndingId> {
    let placeholder_id = SecretId::ProviderSession {
        key: KeyId::made_at(now_ms()),
    };
    let mut ending_id = None;
    let saved = gateway.with(|core| {
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let id = step.secrets().must_end_id(&placeholder_id, session.kept());
            ending_id = Some(id);
            Ok(())
        });
        if saved.is_ok()
            && let Some(id) = ending_id
        {
            let view = core.view();
            view.mine::<Agents>()
                .provider_oauth
                .in_flight_grants
                .lock()
                .unwrap()
                .insert(id);
        }
        saved
    });
    saved.ok().and(ending_id)
}

async fn release_pending_end(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    pending_end: Option<EndingId>,
    session: &ProviderSession,
) {
    if let Some(id) = pending_end {
        gateway.with(|core| {
            let mut view = core.view();
            view.mine::<Agents>()
                .provider_oauth
                .in_flight_grants
                .lock()
                .unwrap()
                .remove(&id);
            want_revocations(&mut view);
            let now = now_ms();
            let job_key = JobKey::new(JobKind::EndingSignIns, id.to_string());
            view.work(|work| {
                let _ = work.now(&job_key, now);
            });
        });
        return;
    }
    revoke_orphan(gateway, http, session).await;
}

async fn complete_session(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    run: u64,
    active: &ActiveRun,
    mut session: ProviderSession,
    pending_end: Option<EndingId>,
) -> Result<(ProfileId, KeyId)> {
    let name = &active.provider_name;
    let access = match &session.tokens {
        Some(tokens) => tokens.access.clone(),
        None => return Err(refused("provider returned invalid sign-in credentials")),
    };
    let identity = active.oauth.identity();
    let identity = identity.ok_or_else(|| refused("invalid identity endpoint"))?;
    session.identity = fetch_identity(http, identity, &access, name).await?;
    takes(http, &active.provider, name, &access)
        .await
        .map_err(|err| {
            let msg = err.to_string();
            if msg.contains("doesn't take that key") {
                refused(format!(
                    "{name} didn't accept this sign-in. Make sure your account has an active plan."
                ))
            } else {
                err
            }
        })?;
    let list = lists(http, &active.provider, name, &access).await.ok();
    let has_list = list.is_some();

    let caller = gateway.admits_again(&active.caller, &[Scope::Manage])?;
    let (profile, key) = gateway.with(|core| {
        let view = core.view();
        let still_active = view.mine::<Agents>().provider_oauth.runs.contains_key(&run);
        if !still_active {
            return Err(refused("sign-in was cancelled"));
        }
        let res = core.act(&caller, Keep::ForSure, |step| {
            let (current_provider, _) = provider_of(step.settings(), &active.asked.provider)?;
            if current_provider != active.provider {
                return Err(changed_meanwhile());
            }
            commit_session(step, &active.asked, &session, list, pending_end)
        })?;
        let mut view = core.view();
        if !has_list {
            view.work(|work| work.again(&super::job(res.1)));
        }
        super::limits::asks_again(&mut view, res.1);
        follow(&mut view);
        reschedule_refresh(&mut view, res.1);
        Result::Ok(res)
    })?;
    Ok((profile, key))
}

async fn revoke_orphan(gateway: &Gateway, http: &ScopedHttpClient, session: &ProviderSession) {
    let id = SecretId::ProviderSession {
        key: KeyId::made_at(now_ms()),
    };
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().must_end(&id, session.kept());
            Ok(())
        })
    });
    if saved.is_err()
        && let Err(error) = revoke_session(http, session).await
    {
        tracing::warn!(%error, "couldn't revoke an unused provider OAuth sign-in");
    }
}

fn session_has_different_credential(old: &ProviderSession, new: &ProviderSession) -> bool {
    let Some(old_tokens) = old.tokens.as_ref() else {
        return false;
    };
    let old_refresh = old_tokens.refresh.as_deref().filter(|r| !r.is_empty());
    let new_refresh = new
        .tokens
        .as_ref()
        .and_then(|t| t.refresh.as_deref())
        .filter(|r| !r.is_empty());
    if let Some(old_r) = old_refresh {
        return Some(old_r) != new_refresh;
    }
    let new_access = new.tokens.as_ref().map(|t| t.access.as_str());
    !old_tokens.access.is_empty() && Some(old_tokens.access.as_str()) != new_access
}

fn commit_session(
    step: &mut Step,
    asked: &StartProviderSignIn,
    session: &ProviderSession,
    list: Option<super::List>,
    pending_end: Option<EndingId>,
) -> Result<(ProfileId, KeyId)> {
    let extension = &asked.provider;
    let identity = &session.identity;

    if let Some(existing_key) = asked.key {
        let existing_profile = step
            .settings()
            .paid_with(existing_key)
            .next()
            .map(|(id, p)| (*id, p.clone()))
            .ok_or_else(was_removed)?;
        if existing_profile.1.account.provider() != Some(extension.as_str()) {
            return Err(refused("that profile belongs to another provider"));
        }
        let Some(prev_account) = existing_profile.1.account.provider_account() else {
            return Err(refused("this profile uses an API key, not browser sign-in"));
        };
        if prev_account.subject != identity.subject
            || prev_account.account_id != identity.account_id
        {
            return Err(profiles::is_another(
                &existing_profile.1,
                &Account::at_provider_oauth(extension, existing_key, identity.clone()),
            ));
        }
        let id = secret_id(existing_key);
        let stored_raw = step.secrets().get(&id).map(|kept| kept.reveal().to_owned());
        let unsaved_raw = step
            .mine::<Agents>()
            .provider_oauth
            .unsaved
            .get(&existing_key)
            .map(|u| u.is.reveal().to_owned());
        if let Some(old_raw) = stored_raw.as_deref()
            && let Some(old_session) = ProviderSession::read(old_raw)
            && session_has_different_credential(&old_session, session)
        {
            step.secrets().must_end(&id, old_raw.to_owned());
        }
        if let Some(unsaved_raw) = unsaved_raw
            && stored_raw.as_deref() != Some(unsaved_raw.as_str())
            && let Some(unsaved_session) = ProviderSession::read(&unsaved_raw)
            && session_has_different_credential(&unsaved_session, session)
        {
            step.secrets().must_end(&id, unsaved_raw);
        }
        let updated_account = Account::at_provider_oauth(extension, existing_key, identity.clone());
        step.edit(|state| {
            state.replace_key(existing_key, &updated_account);
            Ok(())
        })?;
        step.secrets()
            .set(&id, session.kept(), Some(Given::ByYou))?;
        if let Some(ending_id) = pending_end {
            step.secrets().has_ended(ending_id);
        }
        step.change(move |state: &mut Agents| {
            state.provider_oauth.unsaved.remove(&existing_key);
            state.credits.remove(&existing_key);
        });
        if list.is_some() {
            now_lists(step, existing_key, list)?;
        }
        let name = step.settings().key_name(existing_key);
        step.log(format!("signed in to {name} again"));
        return Ok((existing_profile.0, existing_key));
    }

    if step.is_gone(asked.profile) || step.settings().profiles.contains_key(&asked.profile) {
        return Err(changed_meanwhile());
    }
    let duplicate = step.settings().profiles.iter().find_map(|(_, p)| {
        let Account::Provider {
            key,
            provider,
            account: Some(existing),
            ..
        } = &p.account
        else {
            return None;
        };
        (provider == extension
            && existing.subject == identity.subject
            && existing.account_id == identity.account_id)
            .then_some(*key)
    });
    if let Some(existing_key) = duplicate {
        let name = step.settings().key_name(existing_key);
        return Err(refused(format!("you have this account already, as {name}")));
    }

    let settings = step.settings();
    let agents: Vec<_> = settings
        .agents()
        .filter(|agent| settings.may_use(*agent, extension))
        .filter(|agent| asked.agents.is_empty() || asked.agents.contains(agent))
        .collect();
    let Some(first) = agents.first() else {
        let name = settings.provider_name(extension);
        return Err(refused(format!("no agent can use {name} yet")));
    };
    let key = KeyId::made_at(step.now_ms());
    let account = Account::at_provider_oauth(extension, key, identity.clone());
    let called = asked
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    let name = called.unwrap_or_else(|| name_for(settings, *first, &account));
    let ids = std::iter::once(asked.profile)
        .chain(std::iter::repeat_with(|| ProfileId::made_at(now_ms())));
    let profile = |harness| meh_link::shared::Profile {
        name: name.clone(),
        harness,
        account: account.clone(),
        group: asked.group.clone(),
    };
    let all = ids.zip(agents.into_iter().map(profile)).collect();
    step.edit(|state| Ok(state.add_key(key, all)?))?;
    step.secrets()
        .set(&secret_id(key), session.kept(), Some(Given::ByYou))?;
    if let Some(ending_id) = pending_end {
        step.secrets().has_ended(ending_id);
    }
    now_lists(step, key, list)?;
    step.log(format!("added profile {name}"));
    Ok((asked.profile, key))
}

#[derive(Deserialize)]
struct DeviceReply {
    device_code: String,
    user_code: String,
    #[serde(default)]
    verification_uri: Option<String>,
    #[serde(default)]
    verification_uri_complete: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

enum PollOutcome {
    Granted(TokenReply),
    Pending,
    SlowDown,
    Denied,
    Expired,
    Transient,
    Failed(String),
}

enum RefreshError {
    Over,
    WrongClient(String),
    Transient(String),
}

fn clamp_expires_ms(expires_in: Option<u64>) -> u64 {
    let seconds = expires_in.unwrap_or(DEFAULT_EXPIRES_S).min(MAX_EXPIRES_S);
    seconds.saturating_mul(1000)
}

fn resolve_verification_url(device_authorization: &str, device: &DeviceReply) -> Result<String> {
    let base = Url::parse(device_authorization)
        .map_err(|_| refused("provider sign-in endpoint is invalid"))?;
    let raw = device
        .verification_uri_complete
        .as_deref()
        .or(device.verification_uri.as_deref())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| refused("provider didn't return a sign-in link"))?;
    let resolved = base
        .join(raw)
        .map_err(|_| refused("provider returned an invalid sign-in link"))?;
    if resolved.scheme() != "https"
        || resolved.origin() != base.origin()
        || !resolved.username().is_empty()
        || resolved.password().is_some()
    {
        return Err(refused("provider returned a sign-in link to another site"));
    }
    if let Some(plain) = device.verification_uri.as_deref() {
        let plain_resolved = base
            .join(plain)
            .map_err(|_| refused("provider returned an invalid sign-in link"))?;
        if plain_resolved.origin() != base.origin()
            || !plain_resolved.username().is_empty()
            || plain_resolved.password().is_some()
        {
            return Err(refused("provider returned a sign-in link to another site"));
        }
    }
    Ok(resolved.into())
}

async fn post_oauth(
    http: &ScopedHttpClient,
    url_str: &str,
    body_kind: TokenBody,
    fields: &Map<String, Value>,
) -> std::result::Result<(StatusCode, Value), String> {
    let url = Url::parse(url_str).map_err(|_| "invalid OAuth endpoint".to_owned())?;
    let host = url.host_str().unwrap_or("provider").to_owned();
    let req = http
        .client()
        .post(url.clone())
        .header(ACCEPT, "application/json");
    let req = match body_kind {
        TokenBody::Json => req
            .header(CONTENT_TYPE, "application/json")
            .body(Value::Object(fields.clone()).to_string()),
        TokenBody::Form => {
            let pairs: Vec<(String, String)> = fields
                .iter()
                .map(|(k, v)| {
                    let s = match v {
                        Value::String(s) => s.clone(),
                        Value::Bool(b) => b.to_string(),
                        other => other.to_string(),
                    };
                    (k.clone(), s)
                })
                .collect();
            let refs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            req.header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(form(&refs))
        }
    };
    let sent = timeout(LONGEST, req.send())
        .await
        .map_err(|_| format!("{host} took too long"))?
        .map_err(|err| {
            tracing::warn!("exception.message" = %err.without_url(), "provider OAuth request failed");
            format!("couldn't reach {host}")
        })?;
    let status = sent.status();
    if status.is_redirection() {
        return Err(format!("{host} tried to redirect an OAuth request"));
    }
    let mut room = MAX_RESPONSE;
    let bytes = whole(sent, &host, &mut room, MAX_RESPONSE)
        .await
        .map_err(|e| e.to_string())?;
    let json = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    Ok((status, json))
}

async fn request_device_code(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    at: &str,
    client_id: &str,
) -> Result<DeviceReply> {
    let mut fields = Map::new();
    fields.insert("client_id".into(), client_id.into());
    if let Some(scope) = oauth.scope() {
        fields.insert("scope".into(), Value::String(scope));
    }
    for (name, param) in &oauth.extra_params {
        let val = match param {
            ExtraParam::Bool(b) => Value::Bool(*b),
            ExtraParam::Text(s) => Value::String(s.clone()),
        };
        fields.insert(name.clone(), val);
    }
    let (status, json) = post_oauth(http, at, oauth.body, &fields)
        .await
        .map_err(refused)?;
    if !status.is_success() {
        return Err(refused(format!(
            "couldn't start sign-in (HTTP {})",
            status.as_u16()
        )));
    }
    let reply: DeviceReply = serde_json::from_value(json)
        .map_err(|_| refused("provider returned an invalid device sign-in response"))?;
    if reply.device_code.trim().is_empty() || reply.user_code.trim().is_empty() {
        return Err(refused("provider returned an empty device sign-in code"));
    }
    Ok(reply)
}

async fn poll_device_token(
    http: &ScopedHttpClient,
    oauth: &ProviderOAuth,
    poll: &DevicePoll,
) -> PollOutcome {
    let mut fields = Map::new();
    fields.insert("client_id".into(), Value::String(poll.client_id.clone()));
    fields.insert("grant_type".into(), Value::String(DEVICE_GRANT.into()));
    fields.insert(
        "device_code".into(),
        Value::String(poll.device_code.clone()),
    );
    let (status, json) = match post_oauth(http, &oauth.token, oauth.body, &fields).await {
        Ok(res) => res,
        Err(_) => return PollOutcome::Transient,
    };
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return PollOutcome::Transient;
    }
    if let Some(error) = json.get("error").and_then(Value::as_str) {
        return match error {
            "authorization_pending" => PollOutcome::Pending,
            "slow_down" => PollOutcome::SlowDown,
            "access_denied" => PollOutcome::Denied,
            "expired_token" => PollOutcome::Expired,
            other => PollOutcome::Failed(format!("sign-in failed ({other})")),
        };
    }
    if !status.is_success() {
        return PollOutcome::Failed(format!("sign-in failed (HTTP {})", status.as_u16()));
    }
    match serde_json::from_value::<TokenReply>(json) {
        Ok(token) if !token.access_token.trim().is_empty() => PollOutcome::Granted(token),
        _ => PollOutcome::Failed("provider returned invalid sign-in credentials".into()),
    }
}

async fn exchange_refresh(
    http: &ScopedHttpClient,
    session: &ProviderSession,
    refresh_token: &str,
) -> std::result::Result<TokenReply, RefreshError> {
    let mut fields = Map::new();
    fields.insert("client_id".into(), Value::String(session.client_id.clone()));
    fields.insert("grant_type".into(), Value::String("refresh_token".into()));
    fields.insert(
        "refresh_token".into(),
        Value::String(refresh_token.to_owned()),
    );
    let (status, json) = post_oauth(http, &session.token_endpoint, session.body, &fields)
        .await
        .map_err(RefreshError::Transient)?;
    if let Some(error) = json.get("error").and_then(Value::as_str) {
        return match error {
            "invalid_grant"
            | "bad_refresh_token"
            | "refresh_token_expired"
            | "refresh_token_reused" => Err(RefreshError::Over),
            "invalid_client" | "unauthorized_client" => Err(RefreshError::WrongClient(format!(
                "provider rejected OAuth client ({error})"
            ))),
            other => Err(RefreshError::Transient(format!(
                "provider refresh failed ({other})"
            ))),
        };
    }
    if status == StatusCode::UNAUTHORIZED {
        return Err(RefreshError::Over);
    }
    if !status.is_success() {
        return Err(RefreshError::Transient(format!(
            "provider refresh returned HTTP {}",
            status.as_u16()
        )));
    }
    match serde_json::from_value::<TokenReply>(json) {
        Ok(reply) if !reply.access_token.trim().is_empty() => Ok(reply),
        _ => Err(RefreshError::Transient(
            "provider refresh returned invalid credentials".into(),
        )),
    }
}

async fn revoke_session(
    http: &ScopedHttpClient,
    session: &ProviderSession,
) -> std::result::Result<(), String> {
    let Some(endpoint) = session.revocation_endpoint.as_deref() else {
        return Ok(());
    };
    let Some(tokens) = &session.tokens else {
        return Ok(());
    };
    let (token, hint) = match tokens.refresh.as_deref().filter(|r| !r.is_empty()) {
        Some(refresh) => (refresh, "refresh_token"),
        None => (tokens.access.as_str(), "access_token"),
    };
    let mut fields = Map::new();
    fields.insert("client_id".into(), Value::String(session.client_id.clone()));
    fields.insert("token".into(), Value::String(token.to_owned()));
    fields.insert("token_type_hint".into(), Value::String(hint.to_owned()));
    let (status, _) = post_oauth(http, endpoint, TokenBody::Form, &fields).await?;
    if status.is_success() || status == StatusCode::BAD_REQUEST {
        return Ok(());
    }
    Err(format!("revocation returned HTTP {}", status.as_u16()))
}

async fn fetch_identity(
    http: &ScopedHttpClient,
    identity: &ProviderIdentity,
    access_token: &str,
    provider_name: &str,
) -> Result<ProviderAccount> {
    let url = Url::parse(&identity.url).map_err(|_| refused("invalid identity endpoint"))?;
    let host = url.host_str().unwrap_or("provider");
    let keyed = http
        .with(
            &url,
            [(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {access_token}"),
            )],
        )
        .map_err(|_| refused("couldn't sign identity request"))?;
    let req = http
        .client()
        .get(url.clone())
        .header(ACCEPT, "application/json");
    let resp = timeout(LONGEST, keyed.sends(req))
        .await
        .map_err(|_| refused(format!("{host} took too long")))?
        .map_err(|err| {
            tracing::warn!("exception.message" = %err.without_url(), "provider identity fetch failed");
            refused(format!("couldn't reach {host}"))
        })?;
    if !resp.status().is_success() {
        return Err(refused(format!(
            "{provider_name} couldn't identify this account (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let mut room = MAX_RESPONSE;
    let bytes = whole(resp, host, &mut room, MAX_RESPONSE).await?;
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|_| refused(format!("{host} returned invalid identity JSON")))?;
    let pick_id = |pointer: &str| -> Result<Option<String>> {
        let Some(raw) = json.pointer(pointer).and_then(Value::as_str).map(str::trim) else {
            return Ok(None);
        };
        if raw.is_empty() {
            return Ok(None);
        }
        if raw.len() > MAX_ID {
            return Err(refused(format!(
                "{provider_name} returned an account identifier that is too long"
            )));
        }
        Ok(Some(raw.to_owned()))
    };
    let pick_label = |pointer: &str| -> Option<String> {
        let raw = json.pointer(pointer)?.as_str()?.trim();
        (!raw.is_empty()).then(|| raw.chars().take(MAX_LABEL).collect())
    };
    let subject = pick_id(&identity.subject)?.ok_or_else(|| {
        refused(format!(
            "{provider_name} didn't say which account signed in"
        ))
    })?;
    let account_id = match identity.account.as_deref() {
        Some(pointer) => pick_id(pointer)?,
        None => None,
    };
    Ok(ProviderAccount {
        subject,
        account_id,
        label: identity.label.as_deref().and_then(pick_label),
        workspace: identity.workspace.as_deref().and_then(pick_label),
    })
}
