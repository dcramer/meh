use super::{
    super::{Agents, guarded},
    JOB_EVERY, JOB_LIMIT,
    http::post_oauth,
    session::{ProviderSession, held},
};
use crate::{
    Gateway, Keep, View, While,
    base::{
        secrets::{EndingId, SecretId},
        work::{Did, Failed, Job, Next},
    },
    now_ms,
};
use meh_daemon_common::secrets::is_provider_session;
use meh_link::{
    api::background_jobs::{JobKey, JobKind},
    rpc::RpcError,
    scoped_http::ScopedHttpClient,
};
use meh_proto::{extension::TokenBody, id::KeyId};
use reqwest::StatusCode;
use serde_json::{Map, Value};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};

const REVOCATION_GIVES_UP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

pub(super) struct InFlightGrant {
    pub(super) id: EndingId,
    grants: Arc<Mutex<BTreeSet<EndingId>>>,
}

impl InFlightGrant {
    fn enter(grants: Arc<Mutex<BTreeSet<EndingId>>>, id: EndingId) -> Self {
        grants.lock().unwrap().insert(id);
        Self { id, grants }
    }
}

impl Drop for InFlightGrant {
    fn drop(&mut self) {
        if let Ok(mut grants) = self.grants.lock() {
            grants.remove(&self.id);
        }
    }
}

pub(super) fn want_revocations(view: &mut View) {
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

pub(super) fn save_pending_end(
    gateway: &Gateway,
    session: &ProviderSession,
) -> Option<InFlightGrant> {
    let placeholder_id = SecretId::ProviderSession {
        key: KeyId::made_at(now_ms()),
    };
    gateway.with(|core| {
        let mut ending_id = None;
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let id = step.secrets().must_end_id(&placeholder_id, session.kept());
            ending_id = Some(id);
            Ok(())
        });
        let id = saved.ok().and(ending_id)?;
        let view = core.view();
        let grants = &view.mine::<Agents>().provider_oauth.in_flight_grants;
        Some(InFlightGrant::enter(grants.clone(), id))
    })
}

pub(super) async fn release_pending_end(
    gateway: &Gateway,
    http: &ScopedHttpClient,
    pending_end: Option<InFlightGrant>,
    session: &ProviderSession,
) {
    if let Some(grant) = pending_end {
        let id = grant.id;
        drop(grant);
        gateway.with(|core| {
            let mut view = core.view();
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
