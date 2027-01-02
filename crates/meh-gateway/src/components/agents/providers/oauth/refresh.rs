use super::{
    super::{Agents, guarded},
    JOB_EVERY, JOB_LIMIT,
    http::{TokenReply, clamp_expires_ms, post_oauth},
    session::{ProviderSession, Tokens, held, secret_id, sync_expired},
};
use crate::{
    Gateway, Keep, Result, Step, View, While,
    base::{
        secrets::Secret,
        work::{Did, Job, Next},
    },
    now_ms,
    shared::account::refused,
};
use meh_daemon_common::secrets::mark_of;
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    scoped_http::ScopedHttpClient,
};
use meh_proto::id::{KeyId, ProfileId};
use reqwest::StatusCode;
use serde_json::{Map, Value};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

const EARLY_REFRESH_COOLDOWN_MS: u64 = 30 * 1000;
const SAVES_AGAIN_AFTER: Duration = Duration::from_secs(60);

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

#[derive(Clone, Debug, Default)]
pub(super) struct RefreshGate {
    pub(super) last_early_ms: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unsaved {
    pub(super) was: Secret,
    pub(super) is: Secret,
}

fn refresh_job_key(key: KeyId) -> JobKey {
    JobKey::new(JobKind::SignIns, format!("provider/{key}"))
}

pub(super) fn reschedule_refresh(view: &mut View, key: KeyId) {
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

pub(super) fn want_refreshes(view: &mut View) {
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

pub fn forget_keys(step: &mut Step, gone: &[KeyId]) {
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

pub async fn wait_in_flight(gateway: &Gateway) {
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

pub async fn refresh_single_flight(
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
        return Err(refused("this account requires you to sign in again"));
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
            Err(refused("this account requires you to sign in again"))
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

enum RefreshError {
    Over,
    WrongClient(String),
    Transient(String),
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
