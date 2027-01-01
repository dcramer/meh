use super::super::super::*;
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
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_daemon_common::{internet::Internet, secrets::provider_key};
use meh_link::api::{
    GatewayRequest, Scope,
    mcp::Links,
    profiles::{AddProfile, ProfileSource, RemoveProfile},
    provider_keys::{
        EndProviderSignIn, FinishProviderSignIn, ProviderSignInIs, ProviderSignInStarted,
        StartProviderSignIn, TurnKeysModels,
    },
};
use meh_proto::{
    extension::{API, Package},
    id::{DeviceId, KeyId, ProfileId},
};
use meh_testing::{soon, until};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;

const RADIUS: &str = "pi";
const OPENROUTER: &str = "openrouter";
const REDIRECT: &str = "http://127.0.0.1:1455/auth/callback";

type Fields = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
struct Approved {
    client: Option<String>,
    redirect: String,
    challenge: String,
}

struct Site {
    clients: BTreeMap<String, String>,
    registration: (Status, Value),
    codes: BTreeMap<String, Approved>,
    organization: &'static str,
    refreshes: BTreeSet<String>,
    accesses: BTreeSet<String>,
    keys: BTreeSet<String>,
    revoked: Vec<String>,
    asked: Vec<(String, Value)>,
    made: usize,
}

impl Default for Site {
    fn default() -> Self {
        Self {
            clients: BTreeMap::new(),
            registration: (
                Status::CREATED,
                json!({"token_endpoint_auth_method": "none"}),
            ),
            codes: BTreeMap::new(),
            organization: "org_1",
            refreshes: BTreeSet::new(),
            accesses: BTreeSet::new(),
            keys: BTreeSet::new(),
            revoked: vec![],
            asked: vec![],
            made: 0,
        }
    }
}

impl Site {
    fn makes(&mut self, what: &str) -> String {
        self.made += 1;
        format!("{what}-{}", self.made)
    }

    fn tokens(&mut self) -> Response {
        let (access, refresh) = (self.makes("access"), self.makes("refresh"));
        self.accesses.insert(access.clone());
        self.refreshes.insert(refresh.clone());
        axum::Json(json!({
            "access_token": access, "refresh_token": refresh,
            "expires_in": 3600, "token_type": "Bearer",
        }))
        .into_response()
    }

    fn redeems(&mut self, said: &Fields, client: Option<&String>) -> bool {
        let Some(approved) = said.get("code").and_then(|code| self.codes.remove(code)) else {
            return false;
        };
        let verifier = said.get("code_verifier").cloned().unwrap_or_default();
        let is_its_redirect =
            client.is_none() || said.get("redirect_uri") == Some(&approved.redirect);
        (43..=128).contains(&verifier.len())
            && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier)) == approved.challenge
            && approved.client.as_ref() == client
            && is_its_redirect
    }

    fn answers(&mut self, to: &str, bearer: &str, body: &str) -> Response {
        let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let form: Fields = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        let refused =
            |why: &str| (Status::BAD_REQUEST, axum::Json(json!({"error": why}))).into_response();
        match to {
            "radius.pi.dev/mcp/register" => {
                self.asked.push((to.to_owned(), sent.clone()));
                let (status, mut its) = self.registration.clone();
                if status.is_success() {
                    let id = self.makes("mcp.meh");
                    let redirect = sent["redirect_uris"][0].as_str().unwrap();
                    self.clients.insert(id.clone(), redirect.to_owned());
                    its["client_id"] = json!(id);
                }
                (status, axum::Json(its)).into_response()
            }
            "radius.pi.dev/v1/oauth/token" => match form.get("grant_type").map(String::as_str) {
                Some("authorization_code") => match self.redeems(&form, form.get("client_id")) {
                    true => self.tokens(),
                    false => refused("invalid_grant"),
                },
                Some("refresh_token") => {
                    let is_known = self.clients.contains_key(&form["client_id"]);
                    match is_known && self.refreshes.remove(&form["refresh_token"]) {
                        true => self.tokens(),
                        false => refused("invalid_grant"),
                    }
                }
                _ => refused("unsupported_grant_type"),
            },
            "radius.pi.dev/v1/oauth/revoke" => {
                self.revoked.push(form["token"].clone());
                Status::OK.into_response()
            }
            "radius.pi.dev/v1/context" if !self.accesses.contains(bearer) => {
                Status::UNAUTHORIZED.into_response()
            }
            "radius.pi.dev/v1/context" => axum::Json(json!({
                "ok": true,
                "actor": {"principal_id": "usr_1", "principal_kind": "user"},
                "organization": {"id": self.organization, "name": "Acme"},
            }))
            .into_response(),
            "radius.pi.dev/v1/config" => axum::Json(json!({"models": [{
                "id": "acme-2", "name": "Acme 2", "lab": "Acme", "type": "chat", "enabled": true,
                "reasoning": false, "input": ["text"], "contextWindow": 1000, "maxTokens": 100,
                "cost": {"input": 1, "output": 2},
            }]}))
            .into_response(),
            "openrouter.ai/api/v1/auth/keys" => {
                self.asked.push((to.to_owned(), sent.clone()));
                let said: Fields = serde_json::from_value(sent).unwrap_or_default();
                let is_s256 = said
                    .get("code_challenge_method")
                    .is_some_and(|it| it == "S256");
                match is_s256 && self.redeems(&said, None) {
                    true => {
                        let key = self.makes("sk-or-v1");
                        self.keys.insert(key.clone());
                        axum::Json(json!({"key": key, "user_id": "user_1"})).into_response()
                    }
                    false => (
                        Status::BAD_REQUEST,
                        axum::Json(json!({"error": {"message": "Invalid code", "code": 400}})),
                    )
                        .into_response(),
                }
            }
            "openrouter.ai/api/v1/key" => match self.keys.contains(bearer) {
                true => axum::Json(json!({"data": {"limit_remaining": 10.0}})).into_response(),
                false => Status::UNAUTHORIZED.into_response(),
            },
            "openrouter.ai/api/v1/models" => axum::Json(json!({"data": []})).into_response(),
            _ => Status::NOT_FOUND.into_response(),
        }
    }
}

#[derive(Clone)]
struct Sites {
    site: Arc<Mutex<Site>>,
    exchanges: Arc<Semaphore>,
    arrived: Arc<Semaphore>,
    identities: Arc<Semaphore>,
}

impl Sites {
    async fn answers(self, to: String, request: Request) -> Response {
        let bearer = request.headers().get("authorization");
        let bearer = bearer.and_then(|its| its.to_str().ok());
        let bearer = bearer.and_then(|its| its.strip_prefix("Bearer "));
        let bearer = bearer.unwrap_or_default().to_owned();
        let body = to_bytes(request.into_body(), 128 * 1024).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        if to.ends_with("/oauth/token") || to.ends_with("/auth/keys") {
            self.arrived.add_permits(1);
            self.exchanges.acquire().await.unwrap().forget();
            self.exchanges.add_permits(1);
        }
        if to.ends_with("/v1/context") {
            self.identities.acquire().await.unwrap().forget();
            self.identities.add_permits(1);
        }
        self.site.lock().unwrap().answers(&to, &bearer, &body)
    }

    async fn internet(&self) -> Internet {
        let its = self.clone();
        on_the_internet(move |to, request| its.clone().answers(to, request)).await
    }

    fn approves(&self, page: &str) -> String {
        let url = Url::parse(page).unwrap();
        let asks: Fields = url.query_pairs().into_owned().collect();
        let mut site = self.site.lock().unwrap();
        let (client, redirect) = match (url.host_str().unwrap(), url.path()) {
            ("radius.earendil.com", "/oauth/authorize") => {
                assert_eq!(asks["response_type"], "code");
                assert_eq!(asks["scope"], "gateway offline_access");
                let client = asks["client_id"].clone();
                assert_eq!(site.clients[&client], asks["redirect_uri"]);
                (Some(client), asks["redirect_uri"].clone())
            }
            ("openrouter.ai", "/auth") => {
                assert_eq!(asks["key_label"], "meh");
                assert!(!asks.contains_key("client_id") && !asks.contains_key("scope"));
                (None, asks["callback_url"].clone())
            }
            to => panic!("the browser went to {to:?}"),
        };
        assert_eq!(asks["code_challenge_method"], "S256");
        let code = site.makes("code");
        let approved = Approved {
            client,
            redirect: redirect.clone(),
            challenge: asks["code_challenge"].clone(),
        };
        site.codes.insert(code.clone(), approved);
        format!("{redirect}?code={code}&state={}", asks["state"])
    }
}

struct Office {
    sites: Sites,
    bench: Bench,
    laptop: Laptop,
}

impl Office {
    async fn new() -> Self {
        let sites = Sites {
            site: Arc::default(),
            exchanges: Arc::new(Semaphore::new(1)),
            arrived: Arc::new(Semaphore::new(0)),
            identities: Arc::new(Semaphore::new(1)),
        };
        let bench = Bench::on(sites.internet().await);
        let laptop = Laptop::joins(&bench.gateway);
        tokio::spawn(bench.gateway.clone().works());
        Self {
            sites,
            bench,
            laptop,
        }
    }

    fn site<T>(&self, does: impl FnOnce(&mut Site) -> T) -> T {
        does(&mut self.sites.site.lock().unwrap())
    }

    fn caller(&self) -> Caller {
        self.calls_from(self.laptop.id)
    }

    fn calls_from(&self, device: DeviceId) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(device, &[Scope::Admin]).unwrap()
    }

    async fn asks(
        &self,
        provider: &str,
        profile: ProfileId,
        key: Option<KeyId>,
        redirect: Option<&str>,
    ) -> Result<ProviderSignInStarted> {
        let asked = StartProviderSignIn {
            provider: provider.to_owned(),
            profile,
            key,
            group: None,
            name: None,
            agents: BTreeSet::new(),
            redirect: redirect.map(str::to_owned),
        };
        let gateway = self.bench.gateway.clone();
        soon(oauth::start(gateway, self.caller(), asked)).await
    }

    async fn starts(
        &self,
        provider: &str,
        profile: ProfileId,
        key: Option<KeyId>,
    ) -> ProviderSignInStarted {
        let started = self
            .asks(provider, profile, key, Some(REDIRECT))
            .await
            .unwrap();
        assert!(started.comes_back_to_redirect());
        started
    }

    async fn comes_back(&self, provider: &str, run: u64, back: &str) -> Result<()> {
        self.comes_back_from(self.laptop.id, provider, run, back)
            .await
    }

    async fn comes_back_from(
        &self,
        device: DeviceId,
        provider: &str,
        run: u64,
        back: &str,
    ) -> Result<()> {
        let finish = FinishProviderSignIn {
            provider: provider.to_owned(),
            run,
            back: Hidden(back.to_owned()),
        };
        let gateway = self.bench.gateway.clone();
        soon(oauth::finish(gateway, self.calls_from(device), finish)).await
    }

    fn stage(&self, run: u64) -> Option<ProviderSignInIs> {
        let index = self.bench.gateway.index();
        let its = index.provider_sign_ins.get(&run.to_string());
        its.map(|its| its.is.clone())
    }

    async fn ended(&self, run: u64) -> ProviderSignInIs {
        let is = until(
            async || self.stage(run).filter(ProviderSignInIs::is_over),
            Option::is_some,
        );
        is.await.unwrap()
    }

    async fn failure(&self, run: u64) -> String {
        match self.ended(run).await {
            ProviderSignInIs::Failed { why } => why,
            other => panic!("it should fail: {other:?}"),
        }
    }

    async fn signs_in(
        &self,
        provider: &str,
        profile: ProfileId,
        key: Option<KeyId>,
    ) -> ProviderSignInIs {
        let started = self.starts(provider, profile, key).await;
        let back = self.sites.approves(&started.url);
        self.comes_back(provider, started.run, &back).await.unwrap();
        self.ended(started.run).await
    }

    async fn has_signed_in(&self, provider: &str, to: ProfileId) -> KeyId {
        match self.signs_in(provider, to, None).await {
            ProviderSignInIs::Done { profile, key } => {
                assert_eq!(profile, to);
                key
            }
            other => panic!("it should sign in: {other:?}"),
        }
    }

    fn session(&self, key: KeyId) -> oauth::session::ProviderSession {
        let kept = self.bench.holds(&SecretId::ProviderSession { key });
        oauth::session::ProviderSession::read(&kept.unwrap()).unwrap()
    }

    fn account(&self, profile: ProfileId) -> Account {
        let state = self.bench.gateway.index().state;
        state.profiles[&profile].account.clone()
    }

    async fn revokes(&self, token: &str) {
        until(
            async || self.site(|site| site.revoked.clone()),
            |all| all.iter().any(|its| its == token),
        )
        .await;
    }

    async fn adds_a_key(&self, id: ProfileId, key: &str) -> Result<ProfileId> {
        let asked = AddProfile {
            id,
            group: None,
            from: ProfileSource::Provider {
                provider: OPENROUTER.to_owned(),
                key: Hidden(key.to_owned()),
                name: None,
                agents: BTreeSet::new(),
            },
        };
        let gateway = self.bench.gateway.clone();
        let added = super::super::super::super::adding::add(gateway, self.caller(), asked);
        soon(added).await
    }
}

#[tokio::test]
async fn radius_signs_in_in_the_browser_and_its_session_is_renewed_and_ended() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let key = office.has_signed_in(RADIUS, profile).await;

    let (_, registered) = office.site(|site| site.asked[0].clone());
    assert_eq!(registered["client_name"], "meh");
    assert_eq!(registered["redirect_uris"], json!([REDIRECT]));
    assert_eq!(registered["token_endpoint_auth_method"], "none");
    assert_eq!(registered["scope"], "gateway offline_access");

    let account = office.account(profile);
    let its = account.provider_account().unwrap();
    assert_eq!(its.subject, "usr_1");
    assert_eq!(its.account_id.as_deref(), Some("org_1"));
    assert_eq!(its.workspace.as_deref(), Some("Acme"));
    assert_eq!(office.bench.holds(&SecretId::Provider { key }), None);

    let first = office.session(key);
    assert!(office.site(|site| site.clients.contains_key(&first.client_id)));
    let tokens = first.tokens.unwrap();
    let turned_on = TurnKeysModels {
        key,
        models: BTreeSet::from(["acme-2".to_owned()]),
        on: true,
    };
    gateway.set(turned_on).unwrap();
    let is_lent = |access: String| {
        move |asked: &GatewayRequest| {
            let GatewayRequest::Lend(lend) = asked else {
                return false;
            };
            lend.lent.0.get(&provider_key(key)) == Some(&access)
        }
    };
    worker.is_asked(is_lent(tokens.access.clone())).await;

    let mark = meh_daemon_common::secrets::mark_of(&tokens.access);
    let renewed = oauth::refresh_single_flight(gateway.clone(), key, Some(&mark));
    let renewed = soon(renewed).await.unwrap();
    assert_ne!(renewed, tokens.access);
    let second = office.session(key);
    assert_eq!(second.client_id, first.client_id);
    let second = second.tokens.unwrap();
    assert_eq!(second.access, renewed);

    let all: Vec<_> = {
        let state = gateway.index().state;
        state.paid_with(key).map(|(id, _)| *id).collect()
    };
    for profile in all {
        gateway.set(RemoveProfile { profile }).unwrap();
    }
    office.revokes(&second.refresh.unwrap()).await;
}

#[tokio::test]
async fn only_the_answer_to_this_sign_in_from_this_device_counts() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let started = office.starts(RADIUS, profile, None).await;
    let run = started.run;
    let back = office.sites.approves(&started.url);
    let (_, state) = back.split_once("&state=").unwrap();
    for wrong in [
        "hello".to_owned(),
        back.replace(state, "another"),
        format!("{REDIRECT}?code=stolen"),
        format!("{REDIRECT}?state={state}"),
        format!("{REDIRECT}?state={state}&code="),
        format!("{REDIRECT}?error=access_denied&state=another"),
    ] {
        let answer = office.comes_back(RADIUS, run, &wrong).await;
        assert!(answer.is_err(), "{wrong}");
    }
    let phone = crate::test_harness::joins(
        &office.bench.gateway,
        8,
        "phone",
        meh_link::pairing::DeviceKind::App,
    );
    let elsewhere = office.comes_back_from(phone, RADIUS, run, &back).await;
    assert!(elsewhere.is_err());
    assert!(office.comes_back(OPENROUTER, run, &back).await.is_err());
    assert!(office.comes_back(RADIUS, run + 1, &back).await.is_err());
    assert_eq!(office.stage(run), Some(ProviderSignInIs::Waiting));

    office.sites.exchanges.acquire().await.unwrap().forget();
    office.comes_back(RADIUS, run, &back).await.unwrap();
    assert_eq!(office.stage(run), Some(ProviderSignInIs::Checking));
    office.comes_back(RADIUS, run, &back).await.unwrap();
    let another = back.replace("code=", "code=x");
    assert!(office.comes_back(RADIUS, run, &another).await.is_err());
    office.sites.exchanges.add_permits(1);
    let is = office.ended(run).await;
    assert!(matches!(is, ProviderSignInIs::Done { .. }), "{is:?}");
    office.comes_back(RADIUS, run, &back).await.unwrap();
}

#[tokio::test]
async fn a_code_approved_for_another_sign_in_is_worth_nothing() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let theirs = office.starts(RADIUS, profile, None).await;
    let ours = office.starts(RADIUS, ProfileId::made_at(11), None).await;
    let their_back = office.sites.approves(&theirs.url);
    let our_back = office.sites.approves(&ours.url);
    let (theirs, _) = their_back.split_once("&state=").unwrap();
    let (_, state) = our_back.split_once("&state=").unwrap();
    let mixed = format!("{theirs}&state={state}");
    office.comes_back(RADIUS, ours.run, &mixed).await.unwrap();
    let why = office.failure(ours.run).await;
    assert!(why.contains("Start again"), "{why}");
    assert!(office.bench.gateway.index().state.keys.is_empty());
}

#[tokio::test]
async fn saying_no_in_the_browser_ends_it() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    for (provider, name, says_state) in
        [(RADIUS, "Radius", true), (OPENROUTER, "OpenRouter", false)]
    {
        let started = office.starts(provider, profile, None).await;
        let back = office.sites.approves(&started.url);
        let (_, state) = back.split_once("&state=").unwrap();
        let state = says_state.then(|| format!("&state={state}"));
        let back = format!(
            "{REDIRECT}?error=access_denied{}",
            state.unwrap_or_default()
        );
        office
            .comes_back(provider, started.run, &back)
            .await
            .unwrap();
        let why = office.failure(started.run).await;
        assert_eq!(why, format!("Sign-in was denied in {name}."));
    }
}

#[tokio::test]
async fn it_never_starts_what_cant_come_back() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let too_old = office.asks(RADIUS, profile, None, None).await.unwrap_err();
    assert!(too_old.to_string().contains("Update it"), "{too_old}");
    for elsewhere in [
        "https://evil.dev/auth/callback",
        "http://127.0.0.1:1455/other",
        "http://127.0.0.1.evil.dev:1455/auth/callback",
        "http://127.0.0.1/auth/callback",
    ] {
        let asked = office
            .asks(OPENROUTER, profile, None, Some(elsewhere))
            .await;
        assert!(asked.is_err(), "{elsewhere}");
    }
    for registration in [
        (Status::FORBIDDEN, json!({"error": "access_denied"})),
        (
            Status::CREATED,
            json!({"token_endpoint_auth_method": "client_secret_basic", "client_secret": "s"}),
        ),
    ] {
        office.site(|site| site.registration = registration);
        let asked = office.asks(RADIUS, profile, None, Some(REDIRECT)).await;
        assert!(asked.is_err());
    }
    assert!(office.bench.gateway.index().provider_sign_ins.is_empty());
}

#[tokio::test]
async fn signing_in_again_only_takes_the_same_account() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let key = office.has_signed_in(RADIUS, profile).await;
    let first = office.session(key).tokens.unwrap();

    office.site(|site| site.organization = "org_2");
    let is = office.signs_in(RADIUS, profile, Some(key)).await;
    assert!(matches!(is, ProviderSignInIs::Failed { .. }), "{is:?}");
    assert_eq!(office.session(key).tokens.as_ref(), Some(&first));
    let unused = office.site(|site| {
        let mut others = site.refreshes.iter();
        others
            .find(|its| Some(*its) != first.refresh.as_ref())
            .cloned()
    });
    office.revokes(&unused.unwrap()).await;

    office.site(|site| site.organization = "org_1");
    let again = office.signs_in(RADIUS, profile, Some(key)).await;
    assert_eq!(again, ProviderSignInIs::Done { profile, key });
    assert_ne!(office.session(key).tokens.unwrap(), first);
    office.revokes(&first.refresh.unwrap()).await;
}

#[tokio::test]
async fn cancelling_while_it_checks_keeps_nothing() {
    let profile = ProfileId::made_at(10);
    for provider in [RADIUS, OPENROUTER] {
        let office = Office::new().await;
        let started = office.starts(provider, profile, None).await;
        let back = office.sites.approves(&started.url);
        office.sites.exchanges.acquire().await.unwrap().forget();
        office
            .comes_back(provider, started.run, &back)
            .await
            .unwrap();
        let arrives = office.sites.arrived.acquire();
        soon(arrives).await.unwrap().forget();
        let end = EndProviderSignIn {
            provider: provider.to_owned(),
            run: started.run,
        };
        let gateway = office.bench.gateway.clone();
        soon(oauth::end(gateway, office.caller(), end))
            .await
            .unwrap();
        office.sites.exchanges.add_permits(1);
        if provider == RADIUS {
            let made = until(
                async || office.site(|site| site.refreshes.first().cloned()),
                Option::is_some,
            );
            office.revokes(&made.await.unwrap()).await;
        }
        assert_eq!(office.stage(started.run), None);
        assert!(office.bench.gateway.index().state.keys.is_empty());
    }
}

#[tokio::test]
async fn openrouter_gets_a_key_like_one_you_paste() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let key = office.has_signed_in(OPENROUTER, profile).await;
    let (to, sent) = office.site(|site| site.asked[0].clone());
    assert_eq!(to, "openrouter.ai/api/v1/auth/keys");
    let mut sent: Vec<_> = sent.as_object().unwrap().keys().cloned().collect();
    sent.sort();
    assert_eq!(sent, ["code", "code_challenge_method", "code_verifier"]);

    let made = office.site(|site| site.keys.first().cloned().unwrap());
    let account = office.account(profile);
    assert!(!account.is_oauth_provider());
    assert_eq!(account.provider(), Some(OPENROUTER));
    let held = |key: KeyId| office.bench.holds(&SecretId::Provider { key });
    assert_eq!(held(key), Some(made));
    let session = SecretId::ProviderSession { key };
    assert_eq!(office.bench.holds(&session), None);

    let pasted = "sk-or-v1-pasted";
    office.site(|site| site.keys.insert(pasted.to_owned()));
    office.adds_a_key(profile, pasted).await.unwrap();
    let key = office.account(profile).provider_key().unwrap();
    assert_eq!(held(key).as_deref(), Some(pasted));

    let again = office.signs_in(OPENROUTER, profile, Some(key)).await;
    let now = office.account(profile).provider_key().unwrap();
    assert_eq!(again, ProviderSignInIs::Done { profile, key: now });
    assert!(held(now).is_some_and(|its| its != pasted));
}

#[tokio::test]
async fn a_key_it_made_but_couldnt_keep_is_mentioned() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let pasted = "sk-or-v1-pasted";
    office.site(|site| site.keys.insert(pasted.to_owned()));
    let started = office.starts(OPENROUTER, profile, None).await;
    office.adds_a_key(profile, pasted).await.unwrap();
    let back = office.sites.approves(&started.url);
    office
        .comes_back(OPENROUTER, started.run, &back)
        .await
        .unwrap();
    let why = office.failure(started.run).await;
    assert!(why.contains("OpenRouter made a key"), "{why}");
    let key = office.account(profile).provider_key().unwrap();
    let held = office.bench.holds(&SecretId::Provider { key });
    assert_eq!(held.as_deref(), Some(pasted), "yours stays");
}

#[tokio::test]
async fn a_worker_of_any_age_gets_pi_without_its_sign_in() {
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let full = gateway.index().state.extensions[RADIUS].clone();
    assert!(full.provider().unwrap().has_browser_sign_in());
    for (at, knows_provider_oauth, knows_extensions) in
        [(2, true, API), (3, false, API), (4, false, API - 1)]
    {
        let mut worker = Worker::joins(gateway, at);
        let links = Links {
            knows_extensions,
            knows_provider_oauth,
            ..Links::OURS
        };
        worker.comes_back_as(gateway, links);
        let got = soon(async {
            loop {
                let order = worker.orders.recv().await.unwrap();
                if let GatewayRequest::State(order) = order.what {
                    break order.state.extensions[RADIUS].clone();
                }
            }
        })
        .await;
        assert!(!got.manifest.contains("oauth"), "{}", got.manifest);
        assert!(got.is_known_to(knows_extensions));
        assert_eq!(got.agent(RADIUS), full.agent(RADIUS));
        let mut provider = full.provider().unwrap();
        provider.oauth = None;
        assert_eq!(got.provider(), Some(provider));
        let package = got.package().unwrap();
        assert!(package.files.contains_key("adapter.mjs"));
        assert_eq!(got.mark, package.mark());
        assert_ne!(got.mark, full.mark);
    }
}

#[tokio::test]
async fn a_sign_in_cut_off_before_its_saved_gives_its_session_back() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    office.sites.identities.acquire().await.unwrap().forget();
    let started = office.starts(RADIUS, profile, None).await;
    let back = office.sites.approves(&started.url);
    office.comes_back(RADIUS, started.run, &back).await.unwrap();
    let ending = until(
        async || gateway.with(|core| core.view().secrets().to_end().keys().next().copied()),
        Option::is_some,
    );
    let ending = JobKey::new(JobKind::EndingSignIns, ending.await.unwrap().to_string());
    gateway.with(|core| core.view().work(|work| work.abort_kind(JobKind::SignIns)));
    let refresh = office.site(|site| site.refreshes.first().cloned().unwrap());
    until(
        async || {
            gateway.with(|core| drop(core.view().work(|work| work.now(&ending, now_ms()))));
            office.site(|site| site.revoked.clone())
        },
        |all| all.contains(&refresh),
    )
    .await;
    assert!(gateway.index().state.keys.is_empty());
}

#[tokio::test]
async fn only_who_starts_it_gets_the_page_and_a_worked_one_can_be_asked_about_later() {
    let profile = ProfileId::made_at(10);
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let started = office.starts(RADIUS, profile, None).await;
    let shown = || gateway.index().provider_sign_ins[&started.run.to_string()].clone();
    assert!(started.url.contains("state="));
    assert_eq!(shown().url, "", "everyone who may read sees this one");

    let back = office.sites.approves(&started.url);
    office.comes_back(RADIUS, started.run, &back).await.unwrap();
    let is_over = |is: &ProviderSignInIs| is.is_over();
    let is = until(async || shown().is, is_over).await;
    assert!(matches!(is, ProviderSignInIs::Done { .. }), "{is:?}");
    let again = office.comes_back(RADIUS, started.run, &back).await;
    again.expect("a client that didn't hear it asks again");
}

#[tokio::test]
async fn a_worker_fetches_a_large_one_without_its_sign_in() {
    let office = Office::new().await;
    let gateway = &office.bench.gateway;
    let mut large = meh_bundle::package("pi");
    let padding = "/".repeat(Package::LARGEST_SENT_WHOLE);
    large.files.insert("padding.mjs".to_owned(), padding.into());
    assert!(!large.can_be_sent_whole());
    gateway.keeps(RADIUS, large.clone());
    let mut worker = Worker::joins(gateway, 2);
    worker.comes_back_as(gateway, Links::OURS);
    let got = soon(async {
        loop {
            let order = worker.orders.recv().await.unwrap();
            if let GatewayRequest::State(order) = order.what {
                break order.state.extensions[RADIUS].clone();
            }
        }
    })
    .await;
    assert!(!got.package().unwrap().files.contains_key("padding.mjs"));
    assert!(!got.manifest.contains("oauth"), "{}", got.manifest);
    assert_ne!(got.mark, large.mark());
    let sent = gateway.own_extension(&got.mark).await.unwrap();
    let sent: Package = serde_json::from_slice(&sent).unwrap();
    assert_eq!(sent.mark(), got.mark);
    assert_eq!(
        (&*sent.manifest, &sent.files),
        (&*got.manifest, &large.files)
    );
}
