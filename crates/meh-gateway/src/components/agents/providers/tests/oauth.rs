mod browser;

use super::super::*;
use crate::{
    shared::access::Caller,
    test_harness::{Bench, Laptop, Worker, on_the_internet},
};
use axum::{
    body::to_bytes,
    extract::Request,
    http::StatusCode as Status,
    response::{IntoResponse as _, Response},
};
use meh_daemon_common::{internet::Internet, secrets::provider_key};
use meh_link::api::{
    GatewayRequest, Scope,
    mcp::Links,
    profiles::{AddProfile, ProfileSource, RemoveProfile},
    provider_keys::{
        EndProviderSignIn, GetKeysModels, ProviderSignInIs, ProviderSignInStarted,
        StartProviderSignIn, TurnKeysModels,
    },
    sign_ins::SignInTo,
    todos::What,
};
use meh_proto::id::{KeyId, ProfileId};
use meh_testing::{soon, until};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex},
};

const GO: &str = "opencode-go";

#[derive(Clone, Debug)]
enum DevicePoll {
    Pending,
    Grant {
        access: String,
        refresh: String,
        expires_in: u64,
    },
}

#[derive(Clone, Debug)]
enum RefreshReply {
    Rotate {
        access: String,
        refresh: String,
        expires_in: u64,
    },
    InvalidGrant,
    InvalidClient,
}

#[derive(Clone)]
struct FakeOAuthState {
    polls: VecDeque<DevicePoll>,
    refreshes: VecDeque<RefreshReply>,
    active_access: String,
    identity: Value,
    plan_ok: bool,
    revoked: Vec<String>,
    refresh_calls: usize,
    device_code_bodies: Vec<Value>,
}

impl Default for FakeOAuthState {
    fn default() -> Self {
        Self {
            polls: VecDeque::new(),
            refreshes: VecDeque::new(),
            active_access: "oc-access-1".to_owned(),
            identity: json!({
                "credential": {"user": {"id": "usr_1", "email": "alice@acme.dev"}},
                "workspace": {"id": "ws_1", "name": "Acme"},
            }),
            plan_ok: true,
            revoked: vec![],
            refresh_calls: 0,
            device_code_bodies: vec![],
        }
    }
}

#[derive(Clone, Default)]
struct FakeOAuth(Arc<Mutex<FakeOAuthState>>);

impl FakeOAuth {
    async fn answers(self, to: String, request: Request) -> Response {
        let auth = request
            .headers()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body_bytes = to_bytes(request.into_body(), 128 * 1024)
            .await
            .unwrap_or_default();
        let body_text = String::from_utf8_lossy(&body_bytes).into_owned();
        let body_json: Option<Value> = serde_json::from_str(&body_text).ok();

        match &*to {
            "opencode.ai/console/auth/device/code" => {
                let mut st = self.0.lock().unwrap();
                if let Some(v) = body_json {
                    st.device_code_bodies.push(v);
                }
                axum::Json(json!({
                    "device_code": "dev-code-123",
                    "user_code": "ABCD-EFGH",
                    "verification_uri": "/console/device",
                    "verification_uri_complete": "/console/device?user_code=ABCD-EFGH&client_id=meh",
                    "expires_in": 600,
                    "interval": 1,
                }))
                .into_response()
            }
            "opencode.ai/console/auth/device/token" => {
                let grant_type = body_json
                    .as_ref()
                    .and_then(|v| v.get("grant_type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let mut st = self.0.lock().unwrap();
                if grant_type == "refresh_token" {
                    st.refresh_calls += 1;
                    match st.refreshes.pop_front() {
                        Some(RefreshReply::Rotate {
                            access,
                            refresh,
                            expires_in,
                        }) => {
                            st.active_access = access.clone();
                            axum::Json(json!({
                                "access_token": access,
                                "refresh_token": refresh,
                                "expires_in": expires_in,
                            }))
                            .into_response()
                        }
                        Some(RefreshReply::InvalidClient) => (
                            Status::BAD_REQUEST,
                            axum::Json(json!({"error": "invalid_client"})),
                        )
                            .into_response(),
                        Some(RefreshReply::InvalidGrant) | None => (
                            Status::BAD_REQUEST,
                            axum::Json(json!({"error": "invalid_grant"})),
                        )
                            .into_response(),
                    }
                } else {
                    match st.polls.pop_front() {
                        Some(DevicePoll::Pending) | None => (
                            Status::BAD_REQUEST,
                            axum::Json(json!({"error": "authorization_pending"})),
                        )
                            .into_response(),
                        Some(DevicePoll::Grant {
                            access,
                            refresh,
                            expires_in,
                        }) => {
                            st.active_access = access.clone();
                            axum::Json(json!({
                                "access_token": access,
                                "refresh_token": refresh,
                                "expires_in": expires_in,
                            }))
                            .into_response()
                        }
                    }
                }
            }
            "opencode.ai/console/auth/oauth/revoke" => {
                let mut st = self.0.lock().unwrap();
                let token = url::form_urlencoded::parse(body_text.as_bytes())
                    .find(|(k, _)| k == "token")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                st.revoked.push(token);
                Status::OK.into_response()
            }
            "opencode.ai/console/api/v2/me" => {
                let st = self.0.lock().unwrap();
                let expected = format!("Bearer {}", st.active_access);
                if auth.as_deref() != Some(expected.as_str()) {
                    return Status::UNAUTHORIZED.into_response();
                }
                axum::Json(st.identity.clone()).into_response()
            }
            "opencode.ai/inference/go/v1/usage" => {
                let st = self.0.lock().unwrap();
                let expected = format!("Bearer {}", st.active_access);
                if auth.as_deref() != Some(expected.as_str()) {
                    return Status::UNAUTHORIZED.into_response();
                }
                if !st.plan_ok {
                    return Status::FORBIDDEN.into_response();
                }
                let win =
                    json!({"status": "ok", "percent": 12, "resetsAt": "2099-01-01T00:00:00Z"});
                axum::Json(json!({"usage": {"rolling": win, "weekly": win, "monthly": win}}))
                    .into_response()
            }
            "opencode.ai/inference/go/v1/models" => {
                let st = self.0.lock().unwrap();
                let expected = format!("Bearer {}", st.active_access);
                if auth.as_deref() != Some(expected.as_str()) {
                    return Status::UNAUTHORIZED.into_response();
                }
                axum::Json(json!({
                    "data": [{
                        "id": "glm-5",
                        "name": "GLM-5",
                        "canonical_id": "zai/glm-5",
                        "type": "chat",
                        "created": 1,
                        "modalities": {"input": ["text"], "output": ["text"]},
                        "capabilities": {"tools": {"supported": true}},
                        "api": {
                            "messages": {"base_url": "https://opencode.ai/inference/go/anthropic/v1"},
                            "chat-completions": {"base_url": "https://opencode.ai/inference/go/openai/v1"}
                        }
                    }]
                }))
                .into_response()
            }
            "openrouter.ai/api/v1/key" => {
                axum::Json(json!({"data": {"limit_remaining": 10.0}})).into_response()
            }
            "openrouter.ai/api/v1/models" => axum::Json(json!({"data": []})).into_response(),
            _ => Status::NOT_FOUND.into_response(),
        }
    }

    async fn internet(&self) -> Internet {
        let its = self.clone();
        on_the_internet(move |to, request| its.clone().answers(to, request)).await
    }
}

struct OAuthOffice {
    fake: FakeOAuth,
    bench: Bench,
    laptop: Laptop,
}

impl OAuthOffice {
    async fn new() -> Self {
        let fake = FakeOAuth::default();
        let bench = Bench::on(fake.internet().await);
        let laptop = Laptop::joins(&bench.gateway);
        tokio::spawn(bench.gateway.clone().works());
        Self {
            fake,
            bench,
            laptop,
        }
    }

    fn caller(&self) -> Caller {
        self.bench
            .gateway
            .lets_in(self.laptop.id, &[Scope::Admin])
            .unwrap()
    }

    async fn start_go(&self, profile: ProfileId, key: Option<KeyId>) -> ProviderSignInStarted {
        soon(oauth::start(
            self.bench.gateway.clone(),
            self.caller(),
            StartProviderSignIn {
                provider: GO.to_owned(),
                profile,
                key,
                group: None,
                name: None,
                agents: BTreeSet::new(),
                redirect: None,
            },
        ))
        .await
        .unwrap()
    }

    async fn wait_sign_in(&self, run: u64) -> ProviderSignInIs {
        let run_key = run.to_string();
        let gateway = &self.bench.gateway;
        until(
            async || {
                gateway
                    .index()
                    .provider_sign_ins
                    .get(&run_key)
                    .map(|s| s.is.clone())
                    .filter(ProviderSignInIs::is_over)
            },
            Option::is_some,
        )
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn provider_oauth_device_flow_happy_path_persists_lends_and_keeps_secret() {
    let office = OAuthOffice::new().await;
    {
        let mut st = office.fake.0.lock().unwrap();
        st.polls.push_back(DevicePoll::Pending);
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-access-1".to_owned(),
            refresh: "oc-refresh-1".to_owned(),
            expires_in: 3600,
        });
    }
    let mut worker = Worker::joins(&office.bench.gateway, 2);
    let profile = ProfileId::made_at(10);
    let started = office.start_go(profile, None).await;
    assert_eq!(started.code, "ABCD-EFGH");
    assert_eq!(
        started.url,
        "https://opencode.ai/console/device?user_code=ABCD-EFGH&client_id=meh"
    );
    let body = office.fake.0.lock().unwrap().device_code_bodies[0].clone();
    assert_eq!(body["client_id"], "meh");
    assert_eq!(body["supports_org_scope"], true);

    let done = office.wait_sign_in(started.run).await;
    let ProviderSignInIs::Done {
        profile: created,
        key,
    } = done
    else {
        panic!("expected Done, got {done:?}");
    };
    assert_eq!(created, profile);

    let state = office.bench.gateway.index().state;
    let saved = &state.profiles[&profile];
    assert!(saved.account.is_oauth_provider());
    let account = saved.account.provider_account().unwrap();
    assert_eq!(account.subject, "usr_1");
    assert_eq!(account.account_id.as_deref(), Some("ws_1"));
    assert_eq!(account.label.as_deref(), Some("alice@acme.dev"));
    assert_eq!(account.workspace.as_deref(), Some("Acme"));

    let secret_id = SecretId::ProviderSession { key };
    assert!(office.bench.holds(&secret_id).is_some());

    office
        .bench
        .gateway
        .set(TurnKeysModels {
            key,
            models: BTreeSet::from(["glm-5".to_owned()]),
            on: true,
        })
        .unwrap();
    let lent_name = provider_key(key);
    worker
        .is_asked({
            let lent_name = lent_name.clone();
            move |req| {
                let GatewayRequest::Lend(lend) = req else {
                    return false;
                };
                lend.lent.0.get(&lent_name).map(String::as_str) == Some("oc-access-1")
                    && lend.expiries_ms.contains_key(&lent_name)
                    && lend.offers.contains_key(&lent_name)
            }
        })
        .await;

    let reopened = office.bench.opened_again();
    let still_held = reopened.with(|core| core.view().secrets().get(&secret_id).is_some());
    assert!(still_held, "keep_only must retain provider-session secret");
}

#[tokio::test]
async fn provider_oauth_cancel_and_plan_failure_revoke_unused_grant() {
    let office = OAuthOffice::new().await;
    let started = office.start_go(ProfileId::made_at(20), None).await;
    assert!(
        office
            .bench
            .gateway
            .index()
            .provider_sign_ins
            .contains_key(&started.run.to_string())
    );
    soon(oauth::end(
        office.bench.gateway.clone(),
        office.caller(),
        EndProviderSignIn {
            provider: GO.to_owned(),
            run: started.run,
        },
    ))
    .await
    .unwrap();
    assert!(
        !office
            .bench
            .gateway
            .index()
            .provider_sign_ins
            .contains_key(&started.run.to_string())
    );

    {
        let mut st = office.fake.0.lock().unwrap();
        st.plan_ok = false;
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-unused-access".to_owned(),
            refresh: "oc-unused-refresh".to_owned(),
            expires_in: 3600,
        });
    }
    let started2 = office.start_go(ProfileId::made_at(21), None).await;
    let outcome = office.wait_sign_in(started2.run).await;
    assert!(
        matches!(outcome, ProviderSignInIs::Failed { .. }),
        "{outcome:?}"
    );
    assert!(office.bench.gateway.index().state.keys.is_empty());
    until(
        async || office.fake.0.lock().unwrap().revoked.clone(),
        |revoked| revoked.iter().any(|t| t == "oc-unused-refresh"),
    )
    .await;
}

#[tokio::test]
async fn provider_oauth_remove_profile_enqueues_and_revokes_session() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-del".to_owned(),
            refresh: "oc-refresh-del".to_owned(),
            expires_in: 3600,
        });
    let profile = ProfileId::made_at(30);
    let started = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };
    let all_ids: Vec<ProfileId> = office
        .bench
        .gateway
        .index()
        .state
        .paid_with(key)
        .map(|(id, _)| *id)
        .collect();
    assert!(!all_ids.is_empty());
    for id in all_ids {
        office
            .bench
            .gateway
            .set(RemoveProfile { profile: id })
            .unwrap();
    }
    assert_eq!(office.bench.holds(&SecretId::ProviderSession { key }), None);
    until(
        async || office.fake.0.lock().unwrap().revoked.clone(),
        |revoked| revoked.iter().any(|t| t == "oc-refresh-del"),
    )
    .await;
}

#[tokio::test]
async fn provider_oauth_reauth_identity_binding_and_auth_kind_immutability() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-1".to_owned(),
            refresh: "oc-refresh-1".to_owned(),
            expires_in: 3600,
        });
    let profile = ProfileId::made_at(40);
    let started = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };

    let api_replace = soon(super::super::super::adding::add(
        office.bench.gateway.clone(),
        office.caller(),
        AddProfile {
            id: profile,
            group: None,
            from: ProfileSource::Provider {
                provider: GO.to_owned(),
                key: Hidden("sk-go-manual".to_owned()),
                name: None,
                agents: BTreeSet::new(),
            },
        },
    ))
    .await;
    assert!(
        api_replace.is_err(),
        "cannot replace OAuth profile with API key"
    );

    {
        let mut st = office.fake.0.lock().unwrap();
        st.identity = json!({
            "credential": {"user": {"id": "usr_1", "email": "alice@acme.dev"}},
            "workspace": {"id": "ws_other", "name": "Other"},
        });
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-access-wrong".to_owned(),
            refresh: "oc-refresh-wrong".to_owned(),
            expires_in: 3600,
        });
    }
    let wrong = office.start_go(profile, Some(key)).await;
    let outcome = office.wait_sign_in(wrong.run).await;
    assert!(
        matches!(outcome, ProviderSignInIs::Failed { .. }),
        "{outcome:?}"
    );
    until(
        async || office.fake.0.lock().unwrap().revoked.clone(),
        |revoked| revoked.iter().any(|t| t == "oc-refresh-wrong"),
    )
    .await;

    {
        let mut st = office.fake.0.lock().unwrap();
        st.identity = json!({
            "credential": {"user": {"id": "usr_1", "email": "alice@acme.dev"}},
            "workspace": {"id": "ws_1", "name": "Acme"},
        });
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-access-2".to_owned(),
            refresh: "oc-refresh-2".to_owned(),
            expires_in: 3600,
        });
    }
    let right = office.start_go(profile, Some(key)).await;
    let outcome = office.wait_sign_in(right.run).await;
    assert!(
        matches!(outcome, ProviderSignInIs::Done { key: k, .. } if k == key),
        "{outcome:?}"
    );
    until(
        async || office.fake.0.lock().unwrap().revoked.clone(),
        |revoked| revoked.iter().any(|t| t == "oc-refresh-1"),
    )
    .await;
}

#[tokio::test]
async fn provider_oauth_reactive_401_single_flight_refresh_and_invalid_grant_todo() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-1".to_owned(),
            refresh: "oc-refresh-1".to_owned(),
            expires_in: 3600,
        });
    let profile = ProfileId::made_at(50);
    let started = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };

    office.bench.gateway.with(|core| {
        if let Some(list) = core.view().mine_mut::<Agents>().lists.get_mut(&key) {
            list.as_of_ms = 0;
        }
    });
    {
        let mut st = office.fake.0.lock().unwrap();
        st.active_access = "oc-access-2".to_owned();
        st.refreshes.push_back(RefreshReply::Rotate {
            access: "oc-access-2".to_owned(),
            refresh: "oc-refresh-2".to_owned(),
            expires_in: 3600,
        });
    }
    let (a, b) = tokio::join!(
        get_models(
            office.bench.gateway.clone(),
            office.caller(),
            GetKeysModels { key, agent: None },
        ),
        get_models(
            office.bench.gateway.clone(),
            office.caller(),
            GetKeysModels { key, agent: None },
        ),
    );
    assert!(a.unwrap().trouble.is_none());
    assert!(b.unwrap().trouble.is_none());
    assert_eq!(
        office.fake.0.lock().unwrap().refresh_calls,
        1,
        "concurrent 401s must single-flight into one refresh"
    );

    office
        .fake
        .0
        .lock()
        .unwrap()
        .refreshes
        .push_back(RefreshReply::InvalidGrant);
    let failed = oauth::refresh_single_flight(office.bench.gateway.clone(), key, None).await;
    let _ = failed;
    let secret_id = SecretId::ProviderSession { key };
    office.bench.gateway.with(|core| {
        let raw = core
            .view()
            .secrets()
            .get(&secret_id)
            .unwrap()
            .reveal()
            .to_owned();
        let mut session = oauth::session::ProviderSession::read(&raw).unwrap();
        session.tokens.as_mut().unwrap().ends_ms = now_ms().saturating_sub(1);
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().renew(&secret_id.to_string(), session.kept());
            Ok(())
        })
        .unwrap();
    });
    let err = oauth::refresh_single_flight(office.bench.gateway.clone(), key, None).await;
    assert!(err.is_err());

    let index = office.bench.gateway.index();
    assert!(
        index.oauth_expired.contains(&key),
        "key must be in oauth_expired"
    );
    let sign_in_todos: Vec<_> = index
        .todos
        .iter()
        .filter(|todo| matches!(todo.what, What::SignIn(SignInTo::Profile { .. })))
        .collect();
    assert_eq!(
        sign_in_todos.len(),
        1,
        "must emit exactly 1 deduplicated todo for the expired OAuth key across all its agents: {sign_in_todos:?}"
    );
}

#[tokio::test]
async fn older_worker_without_knows_provider_oauth_gets_stripped_manifest_and_no_oauth_lease() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-1".to_owned(),
            refresh: "oc-refresh-1".to_owned(),
            expires_in: 3600,
        });
    let go_profile = ProfileId::made_at(60);
    let started = office.start_go(go_profile, None).await;
    let ProviderSignInIs::Done { key: go_key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };
    let or_profile = ProfileId::made_at(61);
    soon(super::super::super::adding::add(
        office.bench.gateway.clone(),
        office.caller(),
        AddProfile {
            id: or_profile,
            group: None,
            from: ProfileSource::Provider {
                provider: "openrouter".to_owned(),
                key: Hidden("sk-or-legacy-1234".to_owned()),
                name: None,
                agents: BTreeSet::new(),
            },
        },
    ))
    .await
    .unwrap();
    let or_key = office.bench.gateway.index().state.profiles[&or_profile]
        .account
        .provider_key()
        .unwrap();

    let mut old_worker = Worker::joins(&office.bench.gateway, 3);
    old_worker.comes_back_as(
        &office.bench.gateway,
        Links {
            knows_extensions: 21,
            knows_provider_oauth: false,
            ..Links::OURS
        },
    );
    old_worker
        .is_asked(|req| {
            let GatewayRequest::State(order) = req else {
                return false;
            };
            order
                .state
                .extensions
                .get(GO)
                .and_then(|ext| ext.provider())
                .is_some_and(|provider| !provider.has_oauth())
        })
        .await;
    let go_lent = provider_key(go_key);
    let or_lent = provider_key(or_key);
    old_worker
        .is_asked(move |req| {
            let GatewayRequest::Lend(lend) = req else {
                return false;
            };
            lend.lent.0.contains_key(&or_lent)
                && !lend.lent.0.contains_key(&go_lent)
                && !lend.offers.contains_key(&go_lent)
        })
        .await;
}

#[tokio::test]
async fn provider_oauth_rejects_occupied_profile_id_and_preserves_existing_profile() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-first".to_owned(),
            refresh: "oc-refresh-first".to_owned(),
            expires_in: 3600,
        });
    let profile = ProfileId::made_at(100);
    let first = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key: first_key, .. } = office.wait_sign_in(first.run).await else {
        panic!("expected Done");
    };
    let done_entry = office
        .bench
        .gateway
        .index()
        .provider_sign_ins
        .get(&first.run.to_string())
        .cloned()
        .unwrap();
    assert!(done_entry.url.is_empty() && done_entry.code.is_empty());

    {
        let mut st = office.fake.0.lock().unwrap();
        st.identity = json!({
            "credential": {"user": {"id": "usr_2", "email": "bob@acme.dev"}},
            "workspace": {"id": "ws_2", "name": "Other"},
        });
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-access-conflict".to_owned(),
            refresh: "oc-refresh-conflict".to_owned(),
            expires_in: 3600,
        });
    }
    let second = office.start_go(profile, None).await;
    let outcome = office.wait_sign_in(second.run).await;
    assert!(
        matches!(outcome, ProviderSignInIs::Failed { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        office.bench.gateway.index().state.profiles[&profile]
            .account
            .provider_key(),
        Some(first_key)
    );
    until(
        async || office.fake.0.lock().unwrap().revoked.clone(),
        |revoked| revoked.iter().any(|t| t == "oc-refresh-conflict"),
    )
    .await;
}

#[tokio::test]
async fn provider_oauth_worker_refusal_wakes_refresh_and_relends_token() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-initial".to_owned(),
            refresh: "oc-refresh-initial".to_owned(),
            expires_in: 3600,
        });
    let mut worker = Worker::joins(&office.bench.gateway, 4);
    let profile = ProfileId::made_at(110);
    let started = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };
    let lent_name = provider_key(key);
    worker
        .is_asked({
            let lent_name = lent_name.clone();
            move |req| {
                let GatewayRequest::Lend(lend) = req else {
                    return false;
                };
                lend.lent.0.get(&lent_name).map(String::as_str) == Some("oc-access-initial")
            }
        })
        .await;

    office
        .fake
        .0
        .lock()
        .unwrap()
        .refreshes
        .push_back(RefreshReply::Rotate {
            access: "oc-access-rotated".to_owned(),
            refresh: "oc-refresh-rotated".to_owned(),
            expires_in: 3600,
        });
    let mut info = meh_link::api::WorkerInfo::default();
    info.agents.refused.insert(profile);
    worker.reports(&office.bench.gateway, crate::test_harness::hello(info, []));
    worker
        .is_asked(move |req| {
            let GatewayRequest::Lend(lend) = req else {
                return false;
            };
            lend.lent.0.get(&lent_name).map(String::as_str) == Some("oc-access-rotated")
        })
        .await;
}

#[tokio::test]
async fn provider_oauth_invalid_client_with_expired_access_emits_todo() {
    let office = OAuthOffice::new().await;
    office
        .fake
        .0
        .lock()
        .unwrap()
        .polls
        .push_back(DevicePoll::Grant {
            access: "oc-access-short".to_owned(),
            refresh: "oc-refresh-short".to_owned(),
            expires_in: 10,
        });
    let profile = ProfileId::made_at(120);
    let started = office.start_go(profile, None).await;
    let ProviderSignInIs::Done { key, .. } = office.wait_sign_in(started.run).await else {
        panic!("expected Done");
    };
    let secret_id = SecretId::ProviderSession { key };
    let stored = office.bench.holds(&secret_id).unwrap();
    let session = oauth::session::ProviderSession::read(&stored).unwrap();
    assert_eq!(session.tokens.as_ref().unwrap().lasts_ms, 10_000);

    office.bench.gateway.with(|core| {
        let mut s = session.clone();
        s.tokens.as_mut().unwrap().ends_ms = now_ms().saturating_sub(1);
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().renew(&secret_id.to_string(), s.kept());
            Ok(())
        })
        .unwrap();
    });
    office
        .fake
        .0
        .lock()
        .unwrap()
        .refreshes
        .push_back(RefreshReply::InvalidClient);
    let err = oauth::refresh_single_flight(office.bench.gateway.clone(), key, None).await;
    assert!(err.is_err());

    let index = office.bench.gateway.index();
    assert!(index.oauth_expired.contains(&key));
    let sign_in_todos: Vec<_> = index
        .todos
        .iter()
        .filter(|todo| matches!(todo.what, What::SignIn(SignInTo::Profile { .. })))
        .collect();
    assert_eq!(sign_in_todos.len(), 1);
}

#[tokio::test]
async fn provider_oauth_preserves_long_exact_identities() {
    let office = OAuthOffice::new().await;
    let prefix = "u".repeat(140);
    let first_id = format!("{prefix}-one");
    let second_id = format!("{prefix}-two");
    {
        let mut st = office.fake.0.lock().unwrap();
        st.identity = json!({
            "credential": {"user": {"id": first_id, "email": "a@acme.dev"}},
            "workspace": {"id": "ws_long", "name": "Acme"},
        });
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-long-1".to_owned(),
            refresh: "oc-long-r1".to_owned(),
            expires_in: 3600,
        });
    }
    let p1 = ProfileId::made_at(130);
    let s1 = office.start_go(p1, None).await;
    let ProviderSignInIs::Done { key: k1, .. } = office.wait_sign_in(s1.run).await else {
        panic!("expected Done");
    };
    {
        let mut st = office.fake.0.lock().unwrap();
        st.identity = json!({
            "credential": {"user": {"id": second_id, "email": "b@acme.dev"}},
            "workspace": {"id": "ws_long", "name": "Acme"},
        });
        st.polls.push_back(DevicePoll::Grant {
            access: "oc-long-2".to_owned(),
            refresh: "oc-long-r2".to_owned(),
            expires_in: 3600,
        });
    }
    let s2 = office.start_go(p1, Some(k1)).await;
    let outcome = office.wait_sign_in(s2.run).await;
    assert!(
        matches!(outcome, ProviderSignInIs::Failed { .. }),
        "{outcome:?}"
    );
}
