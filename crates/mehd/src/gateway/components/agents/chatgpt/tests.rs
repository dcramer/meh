use super::*;
use crate::gateway::bench::{Bench, Laptop, Worker, allow};
use aws_lc_rs::{
    rand::SystemRandom,
    rsa::{KeyPair, KeySize},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};
use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Redirect},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::{
    api::{
        What,
        profiles::RemoveProfile,
        settings::{Change, Grouped},
    },
    shared::Profile,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, sync::Semaphore, task::JoinHandle};

const REDIRECT: &str = "http://127.0.0.1:5000/auth/callback";
const HOUR: u64 = 60 * 60 * 1000;

#[derive(Default)]
struct Seen {
    codes: usize,
    renewals: Vec<String>,
    revoked: Vec<String>,
    subject: String,
    nonce: String,
    is_over: bool,
    is_down: bool,
    slow: BTreeSet<String>,
    expires_in: Option<u64>,
    leads_on: bool,
}

#[derive(Clone)]
struct Pretend {
    at: String,
    key: Arc<KeyPair>,
    seen: Arc<Mutex<Seen>>,
    may_answer: Arc<Semaphore>,
}

type Said = (StatusCode, Json<Value>);

fn fields(body: &str) -> BTreeMap<String, String> {
    let all = url::form_urlencoded::parse(body.as_bytes());
    all.into_owned().collect()
}

impl Pretend {
    async fn starts() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let openai = Self {
            at: format!("http://{}", listener.local_addr().unwrap()),
            key: Arc::new(KeyPair::generate(KeySize::Rsa2048).unwrap()),
            seen: Arc::default(),
            may_answer: Arc::new(Semaphore::new(0)),
        };
        openai.set(|seen| seen.subject = "person-1".into());
        let at = &openai.at;
        let places = json!({
            "issuer": at,
            "authorization_endpoint": format!("{at}/authorize"),
            "token_endpoint": format!("{at}/token"),
            "jwks_uri": format!("{at}/keys"),
            "revocation_endpoint": format!("{at}/revoke"),
        });
        let der = openai.key.public_key().as_ref();
        let n = URL_SAFE_NO_PAD.encode(&der[9..265]);
        let keys = json!({"keys": [{"kty": "RSA", "kid": "k1", "n": n, "e": "AQAB"}]});
        let says = |it: Value| get(async move || Json(it.clone()));
        let (grants, ends) = (openai.clone(), openai.clone());
        let elsewhere = post({
            let grants = openai.clone();
            async move |body: String| grants.grants(&fields(&body)).await
        });
        let grants = post(async move |body: String| {
            let leads_on = grants.seen.lock().unwrap().leads_on;
            match leads_on {
                true => Redirect::temporary("/elsewhere").into_response(),
                false => grants.grants(&fields(&body)).await.into_response(),
            }
        });
        let ends = post(async move |body: String| ends.revokes(&fields(&body)));
        let router = Router::new()
            .route("/.well-known/openid-configuration", says(places))
            .route("/keys", says(keys))
            .route("/token", grants)
            .route("/elsewhere", elsewhere)
            .route("/revoke", ends);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        openai
    }

    fn set(&self, change: impl FnOnce(&mut Seen)) {
        change(&mut self.seen.lock().unwrap());
    }

    fn is_slow_for(&self, client: &str) {
        self.set(|seen| seen.slow.extend([client.to_owned()]));
    }

    async fn grants(&self, asked: &BTreeMap<String, String>) -> Said {
        let client = asked["client_id"].clone();
        let (number, is_slow) = {
            let mut seen = self.seen.lock().unwrap();
            match asked.get("refresh_token") {
                Some(token) => seen.renewals.push(token.clone()),
                None => seen.codes += 1,
            }
            let number = seen.codes + seen.renewals.len();
            (number, seen.slow.contains(&client))
        };
        if is_slow {
            self.may_answer.acquire().await.unwrap().forget();
        }
        let seen = self.seen.lock().unwrap();
        if seen.is_down {
            return (StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
        }
        if seen.is_over {
            let over = json!({"error": "invalid_grant"});
            return (StatusCode::BAD_REQUEST, Json(over));
        }
        let granted = json!({
            "access_token": format!("access-{number}"),
            "refresh_token": format!("refresh-{number}"),
            "expires_in": seen.expires_in.unwrap_or(3600),
            "id_token": self.signs(&client, &seen),
            "scope": "openid chatgpt.tokens.use.direct",
        });
        (StatusCode::OK, Json(granted))
    }

    fn signs(&self, client: &str, seen: &Seen) -> String {
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let header = part(json!({"alg": "RS256", "kid": "k1"}));
        let claims = part(json!({
            "iss": self.at, "aud": client, "sub": seen.subject, "nonce": seen.nonce,
            "email": format!("{}@acme.dev", seen.subject), "exp": now_ms() / 1000 + 3600,
        }));
        let message = format!("{header}.{claims}");
        let mut signature = vec![0; self.key.public_modulus_len()];
        let random = SystemRandom::new();
        let signs = self.key.sign(
            &RSA_PKCS1_SHA256,
            &random,
            message.as_bytes(),
            &mut signature,
        );
        signs.unwrap();
        format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    fn revokes(&self, asked: &BTreeMap<String, String>) -> StatusCode {
        let mut seen = self.seen.lock().unwrap();
        if seen.is_down {
            return StatusCode::SERVICE_UNAVAILABLE;
        }
        seen.revoked.push(asked["token"].clone());
        StatusCode::OK
    }

    fn approves(&self, url: &str, new: &str) -> String {
        let (_, query) = url.split_once('?').unwrap();
        let asked = fields(query);
        self.set(|seen| seen.nonce = asked["nonce"].clone());
        let client = match &*asked["client_id"] {
            "dynamic_agent_client" => new,
            known => known,
        };
        let state = &asked["state"];
        format!("{REDIRECT}?code=the-code&state={state}&client_id={client}")
    }

    fn renewals(&self) -> Vec<String> {
        self.seen.lock().unwrap().renewals.clone()
    }

    async fn is_asked_to_renew(&self, times: usize) {
        let renewals = async || self.renewals().len();
        meh_testing::until(renewals, |seen| *seen == times).await;
    }

    async fn until_revoked(&self, tokens: &[&str]) {
        let revoked = async || self.seen.lock().unwrap().revoked.clone();
        meh_testing::until(revoked, |all| all == tokens).await;
    }

    fn session(&self, client: &str, number: usize, ends_ms: u64) -> Session {
        let session = json!({
            "id": client, "subject": "person-1", "email": "person-1@acme.dev",
            "id_token": "an-id-token",
            "tokens": {"access": format!("access-{number}"),
                "refresh": format!("refresh-{number}"), "ends_ms": ends_ms},
        });
        Session::read(&session.to_string()).unwrap()
    }
}

struct Office {
    bench: Bench,
    laptop: Laptop,
    atlas: Worker,
    openai: Pretend,
}

fn its(client: &str) -> SecretId {
    secret(client)
}

fn asks_to_try(what: &What) -> bool {
    matches!(what, What::TryChatGpt(_))
}

fn lent_by(gateway: &Gateway, client: &str) -> Option<String> {
    let core = gateway.core();
    token_to_lend(&core.parts.agents, &core.secrets, &its(client).to_string())
}

impl Office {
    async fn new() -> Self {
        let openai = Pretend::starts().await;
        let bench = Bench::with_openai(&openai.at);
        let laptop = Laptop::joins(&bench.gateway);
        let atlas = Worker::joins(&bench.gateway, 2);
        Self {
            bench,
            laptop,
            atlas,
            openai,
        }
    }

    fn works(&self) -> JoinHandle<()> {
        tokio::spawn(self.bench.gateway.clone().works())
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    async fn starts(&self, profile: Option<ProfileId>, new: &str) -> String {
        let redirect = REDIRECT.to_owned();
        let asked = StartChatGptSignIn { redirect, profile };
        let started = start(self.bench.gateway.clone(), self.caller(), asked).await;
        self.openai.approves(&started.unwrap().url, new)
    }

    fn finishes(
        &self,
        back: &str,
        profile: ProfileId,
        group: Option<&str>,
    ) -> JoinHandle<Result<ProfileId>> {
        let asked = FinishChatGptSignIn {
            back: Hidden(back.to_owned()),
            device: self.atlas.id,
            profile,
            group: group.map(str::to_owned),
        };
        tokio::spawn(finish(self.bench.gateway.clone(), self.caller(), asked))
    }

    async fn it_works(&mut self) {
        let order = self.atlas.is_asked(asks_to_try).await;
        let found = FoundAccount {
            harness: agent(),
            account: Account::ChatGpt {
                id: "whatever it says".into(),
                email: None,
            },
            models: vec![],
        };
        self.atlas.answers(&self.bench.gateway, order, &found);
    }

    async fn signs_in(&mut self, profile: ProfileId, new: &str) -> ProfileId {
        let back = self.starts(None, new).await;
        let finishes = self.finishes(&back, profile, None);
        self.it_works().await;
        meh_testing::soon(finishes).await.unwrap().unwrap()
    }

    fn uses(&self, session: &Session) -> ProfileId {
        let id = ProfileId::made_at(1);
        let profile = Profile {
            name: session.id.clone(),
            harness: agent(),
            account: Account::ChatGpt {
                id: session.id.clone(),
                email: session.email.clone(),
            },
            group: None,
        };
        let mut core = self.bench.gateway.core();
        let given = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                state.profiles.insert(id, profile);
                Ok(())
            })?;
            Ok(step
                .secrets()
                .set(&its(&session.id), session.kept(), None)?)
        });
        given.unwrap();
        id
    }

    fn uses_one_that_ends_soon(&self) -> ProfileId {
        self.uses(&self.openai.session("oaiapp_one", 0, now_ms() + 60_000))
    }

    fn is_in(&self, group: &str) {
        let group = Some(group.to_owned());
        let id = self.atlas.id;
        let gateway = &self.bench.gateway;
        gateway
            .set(Change::Group {
                of: Grouped::Device(id),
                group,
            })
            .unwrap();
    }

    fn lent(&self, client: &str) -> Option<String> {
        lent_by(&self.bench.gateway, client)
    }

    fn to_end(&self) -> usize {
        self.bench.gateway.core().secrets.to_end().len()
    }

    fn profiles(&self) -> BTreeMap<ProfileId, Profile> {
        self.bench
            .gateway
            .index()
            .state
            .profiles
            .clone()
            .into_known()
    }

    fn is_removed(&self, id: ProfileId) {
        self.bench
            .gateway
            .set(RemoveProfile { profile: id })
            .unwrap();
    }
}

#[tokio::test]
async fn a_new_account_becomes_a_profile_once_however_often_its_finished() {
    let mut office = Office::new().await;
    let _works = office.works();
    let id = ProfileId::made_at(1);
    let back = office.starts(None, "oaiapp_one").await;
    let both = [(); 2].map(|()| office.finishes(&back, id, None));
    office.it_works().await;
    for finished in both {
        let is = meh_testing::soon(finished).await.unwrap().unwrap();
        assert_eq!(is, id);
    }
    let again = office.finishes(&back, id, None).await.unwrap().unwrap();
    assert_eq!(again, id);
    assert_eq!(office.openai.seen.lock().unwrap().codes, 1);
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-1"));
    assert_eq!(
        office.profiles()[&id].account,
        Account::ChatGpt {
            id: "oaiapp_one".into(),
            email: Some("person-1@acme.dev".into()),
        }
    );
    let refused = office.finishes("else", id, None).await.unwrap();
    assert!(refused.unwrap_err().to_string().contains("isn't open"));

    let shown = office.bench.gateway.with(|core| {
        let view = core.view();
        let index = serde_json::to_string(view.index()).unwrap();
        format!("{index} {:?} {:?}", view.mine::<State>(), view.secrets())
    });
    let shown = format!("{shown} {:?}", office.bench.audited());
    assert!(shown.contains("person-1@acme.dev"), "it shows something");
    for hidden in ["access-1", "refresh-1", "the-code"] {
        assert!(!shown.contains(hidden), "{hidden}");
    }
}

#[tokio::test]
async fn an_answer_to_an_earlier_page_leaves_the_one_thats_open_alone() {
    let mut office = Office::new().await;
    let _works = office.works();
    let id = ProfileId::made_at(1);
    let earlier = office.starts(None, "oaiapp_one").await;
    let now = office.starts(None, "oaiapp_two").await;
    let refused = office.finishes(&earlier, id, None).await.unwrap();
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("another sign-in"), "{why}");
    let finishes = office.finishes(&now, id, None);
    office.it_works().await;
    assert_eq!(meh_testing::soon(finishes).await.unwrap().unwrap(), id);
}

#[tokio::test]
async fn the_same_account_under_a_new_id_is_still_its_profile() {
    let mut office = Office::new().await;
    let _works = office.works();
    let first = office.signs_in(ProfileId::made_at(1), "oaiapp_one").await;
    office.is_in("Work");
    let into_home = |state: &mut meh_link::shared::State| {
        let its = state.profiles.get_mut(&first);
        its.unwrap().group = Some("Home".into());
    };
    office.bench.edits(into_home).unwrap();
    let before = office.profiles();
    let back = office.starts(None, "oaiapp_one").await;
    let again = office.finishes(&back, ProfileId::made_at(2), Some("Work"));
    let again = meh_testing::soon(again).await.unwrap().unwrap();
    assert_eq!(again, first);
    assert_eq!(office.profiles(), before);
    assert!(office.atlas.wasnt_asked(asks_to_try), "it isn't in Home");
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-2"));
}

#[tokio::test]
async fn a_profile_isnt_there_without_its_sign_in_and_nobody_keeps_that() {
    let mut office = Office::new().await;
    let _works = office.works();
    let back = office.starts(None, "oaiapp_one").await;
    let before = office.bench.shown();
    let database = office.bench.refuse("INSERT ON secrets");
    let finishes = office.finishes(&back, ProfileId::made_at(1), None);
    office.it_works().await;
    meh_testing::soon(finishes).await.unwrap().unwrap_err();
    allow(&database);
    assert_eq!(office.bench.shown(), before);
    assert_eq!(office.lent("oaiapp_one"), None);
    office.openai.until_revoked(&["refresh-1"]).await;
}

#[tokio::test]
async fn one_that_doesnt_work_there_isnt_kept() {
    let mut office = Office::new().await;
    let _works = office.works();
    let back = office.starts(None, "oaiapp_one").await;
    let finishes = office.finishes(&back, ProfileId::made_at(1), None);
    office.atlas.is_asked(asks_to_try).await;
    office
        .bench
        .gateway
        .unlink(office.atlas.id, office.atlas.link);
    meh_testing::soon(finishes).await.unwrap().unwrap_err();
    assert!(office.profiles().is_empty());
    office.openai.until_revoked(&["refresh-1"]).await;
}

#[tokio::test]
async fn signing_in_again_is_only_for_the_account_it_had() {
    let mut office = Office::new().await;
    let _works = office.works();
    let id = office.uses(&office.openai.session("oaiapp_one", 0, now_ms() + HOUR));
    office.openai.set(|seen| seen.subject = "person-2".into());
    let back = office.starts(Some(id), "").await;
    let refused = office.finishes(&back, id, None).await.unwrap();
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("different ChatGPT account"), "{refused}");
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-0"));

    let back = office.starts(None, "oaiapp_two").await;
    let refused = office.finishes(&back, id, None).await.unwrap();
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("isn't person-1@acme.dev"), "{refused}");
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-0"));
    assert!(office.atlas.wasnt_asked(asks_to_try));
    office.openai.until_revoked(&["refresh-2"]).await;

    office.openai.set(|seen| seen.subject = "person-1".into());
    let back = office.starts(Some(id), "").await;
    let other = office.finishes(&back, ProfileId::made_at(7), None).await;
    other.unwrap().unwrap_err();
    let finishes = office.finishes(&back, id, None);
    assert_eq!(meh_testing::soon(finishes).await.unwrap().unwrap(), id);
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-3"));
}

#[tokio::test]
async fn a_profile_that_lost_its_sign_in_gets_one_and_can_do_that_again() {
    let office = Office::new().await;
    let _works = office.works();
    let ends_ms = now_ms() + HOUR;
    let id = office.uses(&office.openai.session("oaiapp_one", 0, ends_ms));
    let loses_it = office
        .bench
        .gateway
        .core()
        .save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().remove(&its("oaiapp_one"));
            Ok(())
        });
    loses_it.unwrap();
    for token in ["access-1", "access-2"] {
        let back = office.starts(Some(id), "oaiapp_two").await;
        let finishes = office.finishes(&back, id, None);
        assert_eq!(meh_testing::soon(finishes).await.unwrap().unwrap(), id);
        assert_eq!(office.lent("oaiapp_one").as_deref(), Some(token));
    }
}

#[tokio::test]
async fn a_device_of_another_group_isnt_given_one_to_try() {
    let mut office = Office::new().await;
    let _works = office.works();
    office.is_in("Home");
    let back = office.starts(None, "oaiapp_one").await;
    let id = ProfileId::made_at(1);
    let refused = office.finishes(&back, id, Some("Work")).await.unwrap();
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("isn't in the group Work"), "{refused}");
    assert_eq!(office.openai.seen.lock().unwrap().codes, 0);
    assert!(office.atlas.wasnt_asked(asks_to_try));

    let finishes = office.finishes(&back, id, Some("Home"));
    office.it_works().await;
    meh_testing::soon(finishes).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_renewed_one_that_cant_be_saved_stays_in_use_and_is_saved_later() {
    let office = Office::new().await;
    office.uses_one_that_ends_soon();
    let database = office.bench.refuse("INSERT ON secrets");
    let works = office.works();
    let gateway = &office.bench.gateway;
    renew_now(gateway).await;
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-1"));
    renew_now(gateway).await;
    keep_unsaved(gateway).unwrap_err();
    assert_eq!(office.openai.renewals(), ["refresh-0"]);
    let kept = || office.bench.holds(&its("oaiapp_one")).unwrap();
    assert!(kept().contains("refresh-0"));
    works.abort();

    allow(&database);
    keep_unsaved(gateway).unwrap();
    assert!(kept().contains("refresh-1"));
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-1"));
    let after = office.bench.opened_again();
    assert_eq!(lent_by(&after, "oaiapp_one").as_deref(), Some("access-1"));
    assert_eq!(office.to_end(), 0);
}

#[tokio::test]
async fn two_renewals_at_once_are_one_and_a_slow_one_holds_up_no_other() {
    let office = Office::new().await;
    office.uses_one_that_ends_soon();
    office.uses(&office.openai.session("oaiapp_two", 7, now_ms() + 60_000));
    office.openai.is_slow_for("oaiapp_one");
    let _works = office.works();
    let renews = || {
        let gateway = office.bench.gateway.clone();
        tokio::spawn(async move { renew_now(&gateway).await })
    };
    let both = [renews(), renews()];
    let two = async || office.lent("oaiapp_two");
    let is_new = |lent: &Option<String>| lent.as_deref().is_some_and(|its| its != "access-7");
    meh_testing::until(two, is_new).await;
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-0"));
    office.openai.may_answer.add_permits(1);
    for renewed in both {
        meh_testing::soon(renewed).await.unwrap();
    }
    assert_ne!(office.lent("oaiapp_one").as_deref(), Some("access-0"));
    let mut renewals = office.openai.renewals();
    renewals.sort();
    assert_eq!(renewals, ["refresh-0", "refresh-7"]);
}

#[tokio::test]
async fn one_thats_renewed_while_its_profile_goes_is_ended() {
    let office = Office::new().await;
    let id = office.uses_one_that_ends_soon();
    office.openai.is_slow_for("oaiapp_one");
    let _works = office.works();
    let gateway = office.bench.gateway.clone();
    let renews = tokio::spawn(async move { renew_now(&gateway).await });
    office.openai.is_asked_to_renew(1).await;
    office.is_removed(id);
    assert_eq!(office.lent("oaiapp_one"), None);
    office.openai.may_answer.add_permits(1);
    meh_testing::soon(renews).await.unwrap();
    office
        .openai
        .until_revoked(&["refresh-0", "refresh-1"])
        .await;
    assert_eq!(office.lent("oaiapp_one"), None);
    meh_testing::until(async || office.to_end(), |left| *left == 0).await;
}

#[tokio::test]
async fn a_renewal_never_takes_the_place_of_a_newer_sign_in() {
    let office = Office::new().await;
    office.uses_one_that_ends_soon();
    office.openai.is_slow_for("oaiapp_one");
    let _works = office.works();
    let gateway = office.bench.gateway.clone();
    let renews = tokio::spawn(async move { renew_now(&gateway).await });
    office.openai.is_asked_to_renew(1).await;
    office.uses(&office.openai.session("oaiapp_one", 9, now_ms() + HOUR));
    office.openai.may_answer.add_permits(1);
    meh_testing::soon(renews).await.unwrap();
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-9"));
    keep_unsaved(&office.bench.gateway).unwrap();
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-9"));
}

#[tokio::test]
async fn a_newer_sign_in_that_ends_sooner_is_renewed_in_time() {
    let office = Office::new().await;
    let ends_ms = now_ms() + 240 * HOUR;
    office.uses(&office.openai.session("oaiapp_one", 0, ends_ms));
    let works = office.works();
    let gateway = &office.bench.gateway;
    renew_now(gateway).await;
    works.abort();
    let begins = |at_ms: u64| {
        let begun = gateway.with(|core| core.view().work(|work| work.begin(gateway, at_ms)));
        let its = renewing::key("oaiapp_one");
        begun.iter().any(|begun| begun.key == its)
    };
    let soon = now_ms() + 2 * HOUR;
    assert!(!begins(soon), "there's nothing to renew for days");
    office.uses(&office.openai.session("oaiapp_one", 1, soon));
    assert!(begins(soon));
}

#[tokio::test]
async fn an_old_one_isnt_ended_while_its_client_is_in_use_again() {
    let office = Office::new().await;
    let ends_ms = now_ms() + HOUR;
    let id = office.uses(&office.openai.session("oaiapp_one", 0, ends_ms));
    office.is_removed(id);
    assert_eq!(office.to_end(), 1);
    office.uses(&office.openai.session("oaiapp_one", 1, ends_ms));
    let id = office.uses(&office.openai.session("oaiapp_two", 2, ends_ms));
    office.is_removed(id);
    let _works = office.works();
    meh_testing::until(async || office.to_end(), |left| *left == 0).await;
    office.openai.until_revoked(&["refresh-2"]).await;
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-1"));
}

#[tokio::test]
async fn one_that_cant_be_renewed_is_tried_again_unless_its_over() {
    let office = Office::new().await;
    office.uses_one_that_ends_soon();
    office.openai.set(|seen| seen.is_down = true);
    let _works = office.works();
    let gateway = &office.bench.gateway;
    renew_now(gateway).await;
    assert_eq!(office.lent("oaiapp_one").as_deref(), Some("access-0"));
    office
        .openai
        .set(|seen| (seen.is_down, seen.is_over) = (false, true));
    renew_now(gateway).await;
    assert_eq!(office.lent("oaiapp_one"), None);
    renew_now(gateway).await;
    assert_eq!(office.openai.renewals(), ["refresh-0", "refresh-0"]);
    assert_eq!(office.profiles().len(), 1, "it asks to sign in again");
}

#[tokio::test]
async fn one_that_couldnt_be_ended_is_ended_after_a_restart_unless_thats_too_late() {
    let office = Office::new().await;
    let id = office.uses(&office.openai.session("oaiapp_one", 0, now_ms() + HOUR));
    office.openai.set(|seen| seen.is_down = true);
    let works = office.works();
    office.is_removed(id);
    meh_testing::until(async || office.to_end(), |left| *left == 1).await;
    let id = office.uses(&office.openai.session("oaiapp_one", 1, now_ms() + HOUR));
    office.is_removed(id);
    assert_eq!(office.to_end(), 2);
    works.abort();
    let database = rusqlite::Connection::open(office.bench.database()).unwrap();
    let old = "UPDATE ending SET since_ms = 1 WHERE value LIKE '%refresh-0%'";
    assert_eq!(database.execute(old, []).unwrap(), 1);

    office.openai.set(|seen| seen.is_down = false);
    let after = office.bench.opened_again();
    let _works = tokio::spawn(after.clone().works());
    let left = async || after.core().secrets.to_end().len();
    meh_testing::until(left, |left| *left == 0).await;
    office.openai.until_revoked(&["refresh-1"]).await;
}

#[tokio::test]
async fn a_refresh_token_is_never_sent_on_and_a_time_without_end_is_fine() {
    let openai = Pretend::starts().await;
    let its = OpenAi::new(openai.at.clone(), "host".into());
    let mut session = openai.session("oaiapp_1", 1, now_ms());
    openai.set(|seen| seen.expires_in = Some(u64::MAX));
    its.renew(&mut session).await.unwrap();
    assert_eq!(session.next_ms(now_ms()), Some(u64::MAX - 20 * 60 * 1000));

    openai.set(|seen| seen.leads_on = true);
    let renewed = its.renew(&mut session).await;
    assert!(renewed.is_err());
    assert_eq!(openai.renewals().len(), 1);
}
