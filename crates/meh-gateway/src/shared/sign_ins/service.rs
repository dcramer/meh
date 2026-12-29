use super::{
    built_in::{BuiltIn, Ends},
    network::{Access, ConnectorClient, ConnectorClients, Network, origin_of},
    place::Place,
};
use crate::{
    now_ms,
    shared::signing_in::{comes_back_to_this_device, form},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_daemon_common::{
    internet::{Internet, at_most},
    mcp::Token,
    random_token::random_token,
};
use meh_link::{
    address,
    dns_guard::{was_kept_from_cloud_metadata, was_kept_from_nearby},
    oauth_callback::is_published,
    scoped_http::ScopedHttpClient,
    shared::{ToolOwner, is_this_device},
};
use meh_proto::extension::{Account, saved_with_a_sign_in};
use reqwest::{
    StatusCode,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE},
};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use url::{Host, Url};

const LONGEST: Duration = Duration::from_secs(30);
const METADATA: &str =
    "it leads to where a cloud keeps a machine's own keys, and meh never connects there";
const USUAL_CODES: [&str; 6] = [
    "invalid_request",
    "invalid_scope",
    "invalid_target",
    "access_denied",
    "unsupported_grant_type",
    "slow_down",
];
const OVER: [&str; 3] = [
    "invalid_grant",
    "bad_verification_code",
    "bad_refresh_token",
];
const WRONG_APP: [&str; 3] = [
    "invalid_client",
    "unauthorized_client",
    "incorrect_client_credentials",
];
const MARGIN_MS: u64 = 20 * 60 * 1000;
const SOONEST_MS: u64 = 60 * 1000;
const LARGEST: usize = 256 * 1024;
pub(super) const PUBLISHED_AT: &str = "https://meh.tools/oauth/client-metadata.json";
const STAYS_SIGNED_IN: &str = "offline_access";
const LONGEST_SCOPE: usize = 4 * 1024;
const MOST_SCOPES: usize = 100;
const LONGEST_USER_ID: usize = 200;
const LONGEST_USER_NAME: usize = 128;
const WHICH_ACCOUNT: [(&str, &str); 2] = [("prompt", "select_account"), ("force_prompt", "true")];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't reach {0}. Try again")]
    Unreachable(String),
    #[error("it wants you to sign in again")]
    Over,
    #[error("this build of meh can't sign in there")]
    WrongApp,
    #[error("it couldn't read who meh is. Try again")]
    CouldntReadMeh,
    #[error("{0}")]
    LeadsNearby(String),
    #[error("{0}")]
    Refused(String),
}

impl Error {
    pub(super) fn passes(&self) -> bool {
        matches!(
            self,
            Self::Unreachable(_) | Self::CouldntReadMeh | Self::LeadsNearby(_)
        )
    }
}

pub(super) type Result<T> = std::result::Result<T, Error>;

pub(super) fn refused(why: impl Into<String>) -> Error {
    Error::Refused(why.into())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub who: Option<String>,
    #[serde(default)]
    pub since_ms: Option<u64>,
    #[serde(default)]
    pub signed_in_ms: u64,
    #[serde(default)]
    scope: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "saved_with_a_sign_in"
    )]
    pub made_for: Option<Account>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    client: ClientAt,
    tokens: Option<Tokens>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct ClientAt {
    id: String,
    secret: Option<String>,
    sends_secret_in_body: bool,
    token_endpoint: String,
    revocation_endpoint: Option<String>,
}

impl ClientAt {
    fn shared_at(&self) -> Option<&str> {
        (self.id == PUBLISHED_AT).then_some(&*self.token_endpoint)
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Tokens {
    access: String,
    refresh: Option<String>,
    ends_ms: Option<u64>,
}

impl Session {
    fn signs_in_at(&self) -> SignsInAt<'_> {
        SignsInAt {
            server: &self.server,
            made_for: self.made_for.as_ref(),
            network: self.network,
        }
    }

    pub fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub fn kept(&self) -> String {
        serde_json::to_string(self).expect("a session is always valid JSON")
    }

    pub fn access(&self) -> Option<&str> {
        let tokens = self.tokens.as_ref()?;
        let lasts = tokens.ends_ms.is_none_or(|ends| ends > now_ms());
        lasts.then_some(&*tokens.access)
    }

    pub fn is_over(&self) -> bool {
        self.access().is_none()
    }

    pub fn is_of_the_same_person(&self, other: &Self) -> bool {
        self.is_of_the_same_user(other)
            .unwrap_or_else(|| self.who.is_some() && self.who == other.who)
    }

    pub fn is_of_the_same_user(&self, other: &Self) -> Option<bool> {
        let ids = self.user_id.as_ref().zip(other.user_id.as_ref());
        ids.map(|(its, others)| its == others)
    }

    pub fn scopes(&self) -> Vec<String> {
        let scopes = self.scope.iter().flat_map(|scope| scope.split([',', ' ']));
        let scopes = scopes.map(str::trim);
        let scopes = scopes.filter(|scope| !scope.is_empty() && *scope != STAYS_SIGNED_IN);
        scopes.take(MOST_SCOPES).map(str::to_owned).collect()
    }

    pub fn needs_renewing(&self) -> bool {
        let tokens = self.tokens.as_ref();
        tokens.is_some_and(|tokens| {
            tokens.refresh.is_some()
                && tokens
                    .ends_ms
                    .is_some_and(|ends| ends < now_ms() + MARGIN_MS)
        })
    }

    pub fn next_ms(&self, now: u64) -> Option<u64> {
        let tokens = self.tokens.as_ref()?;
        let ends = tokens.ends_ms?;
        match &tokens.refresh {
            None => Some(ends).filter(|ends| *ends > now),
            Some(_) if ends > now + MARGIN_MS => Some(ends - MARGIN_MS),
            Some(_) => Some(now + SOONEST_MS.max(ends.saturating_sub(now) / 2)),
        }
    }

    pub fn can_be_renewed(&self) -> bool {
        let tokens = self.tokens.as_ref();
        tokens.is_some_and(|tokens| tokens.refresh.is_some())
    }

    pub fn has_ended(&self) -> bool {
        self.tokens.is_none()
    }

    pub fn end(&mut self) {
        self.tokens = None;
    }

    pub fn shared_at(&self) -> Option<&str> {
        self.client.shared_at()
    }

    pub fn could_end_with(&self, other: &Self, now: u64) -> bool {
        let whos = || self.who.as_ref().zip(other.who.as_ref());
        let is_the_same = self.is_of_the_same_user(other);
        let is_the_same = is_the_same.or_else(|| whos().map(|(its, others)| its == others));
        self.still_open(now).is_some()
            && self.shared_at().is_some()
            && self.shared_at() == other.shared_at()
            && is_the_same != Some(false)
    }

    pub fn still_open(&self, now: u64) -> Option<Open> {
        let tokens = self.tokens.as_ref()?;
        let until_ms = tokens.ends_ms.filter(|_| tokens.refresh.is_none());
        let is_over = until_ms.is_some_and(|until| until <= now);
        (!is_over).then_some(Open { until_ms })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    pub until_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    There,
    OnlyHere,
}

struct SignsInAt<'a> {
    server: &'a str,
    made_for: Option<&'a Account>,
    network: Option<Network>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub access: ServerAccess,
    pub network: Option<Network>,
}

#[derive(Clone, PartialEq)]
pub struct Attempt {
    server: String,
    issuer: String,
    answers_name_it: bool,
    state: String,
    verifier: String,
    redirect: String,
    scope: Option<String>,
    made_for: Option<Account>,
    network: Option<Network>,
    client: ClientAt,
}

impl fmt::Debug for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a sign-in to {}", self.server)
    }
}

impl Attempt {
    fn signs_in_at(&self) -> SignsInAt<'_> {
        SignsInAt {
            server: &self.server,
            made_for: self.made_for.as_ref(),
            network: self.network,
        }
    }

    pub fn shared_at(&self) -> Option<&str> {
        self.client.shared_at()
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn network(&self) -> Option<Network> {
        self.network
    }

    fn asks_at(&self, mut url: Url) -> String {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&self.verifier));
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.client.id)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .extend_pairs(resource(self.made_for.as_ref(), &self.server))
            .extend_pairs(self.scope.as_deref().map(|scope| ("scope", scope)));
        url.into()
    }
}

pub(super) fn asking_which_account(page: &str) -> String {
    let Ok(mut url) = Url::parse(page) else {
        return page.to_owned();
    };
    url.query_pairs_mut().extend_pairs(WHICH_ACCOUNT);
    url.into()
}

fn resource<'a>(made_for: Option<&Account>, server: &'a str) -> Option<(&'static str, &'a str)> {
    made_for.is_none().then_some(("resource", server))
}

fn begin_with(account: Account, redirect: String) -> Result<(String, Attempt)> {
    if !account.can_sign_in() {
        return Err(Error::WrongApp);
    }
    let at = safe(account.authorize())?;
    let scopes: Vec<_> = account.scopes().collect();
    let attempt = Attempt {
        server: at.origin().ascii_serialization(),
        issuer: at.origin().ascii_serialization(),
        answers_name_it: false,
        state: random_token(),
        verifier: random_token(),
        redirect,
        scope: (!scopes.is_empty()).then(|| scopes.join(" ")),
        network: None,
        client: ClientAt {
            id: account.client().to_owned(),
            secret: None,
            sends_secret_in_body: false,
            token_endpoint: account.token().to_owned(),
            revocation_endpoint: None,
        },
        made_for: Some(account),
    };
    Ok((attempt.asks_at(at), attempt))
}

struct Greeting {
    status: StatusCode,
    challenge: String,
}

struct Found {
    resource: Option<Resource>,
    issuer: Issuer,
}

#[derive(Deserialize)]
struct Resource {
    resource: Option<String>,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default, deserialize_with = "if_well_typed")]
    scopes_supported: Vec<String>,
}

#[derive(Deserialize)]
struct Issuer {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default, deserialize_with = "if_well_typed")]
    registration_endpoint: Option<String>,
    #[serde(default, deserialize_with = "if_well_typed")]
    revocation_endpoint: Option<String>,
    #[serde(default, deserialize_with = "if_well_typed")]
    code_challenge_methods_supported: Vec<String>,
    #[serde(default, deserialize_with = "if_well_typed")]
    authorization_response_iss_parameter_supported: bool,
    #[serde(default, deserialize_with = "if_well_typed")]
    client_id_metadata_document_supported: bool,
    #[serde(default, deserialize_with = "if_well_typed")]
    scopes_supported: Vec<String>,
}

fn if_well_typed<'de, D, T>(said: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let said = Value::deserialize(said)?;
    Ok(serde_json::from_value(said).unwrap_or_default())
}

impl Issuer {
    fn lets_apps_in(&self) -> bool {
        self.client_id_metadata_document_supported || self.registration_endpoint.is_some()
    }

    fn can_stay_signed_in(&self) -> bool {
        let mut scopes = self.scopes_supported.iter();
        scopes.any(|scope| scope == STAYS_SIGNED_IN)
    }
}

#[derive(Deserialize)]
struct Registered {
    client_id: String,
    client_secret: Option<String>,
    token_endpoint_auth_method: Option<String>,
}

impl Registered {
    fn as_published() -> Self {
        Self {
            client_id: PUBLISHED_AT.to_owned(),
            client_secret: None,
            token_endpoint_auth_method: None,
        }
    }
}

#[derive(Deserialize)]
struct Granted {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    id_token: Option<String>,
    scope: Option<Value>,
    #[serde(default, deserialize_with = "if_well_typed")]
    user: User,
}

#[derive(Default, Deserialize)]
struct User {
    #[serde(default, deserialize_with = "if_well_typed")]
    id: Value,
    #[serde(default, deserialize_with = "if_well_typed")]
    email: Option<String>,
    #[serde(default, deserialize_with = "if_well_typed")]
    name: Option<String>,
}

fn fits(scope: &str) -> bool {
    !scope.trim().is_empty() && scope.len() <= LONGEST_SCOPE
}

impl Granted {
    fn who(&self) -> Option<String> {
        let said = self.id_token.as_deref().and_then(email);
        said.or_else(|| self.user.email.clone())
    }

    fn says_its_scope(&self) -> bool {
        let said = self.scope.as_ref();
        said.is_some_and(|said| said.as_str() != Some(""))
    }

    fn user_id(&self) -> Option<String> {
        let id = match &self.user.id {
            Value::String(id) => id.trim().to_owned(),
            Value::Number(id) => id.to_string(),
            _ => return None,
        };
        (!id.is_empty() && id.len() <= LONGEST_USER_ID).then_some(id)
    }

    fn user_name(&self) -> Option<String> {
        let name = self.user.name.as_deref()?.trim();
        if name.is_empty() {
            return None;
        }
        let bounded: String = name.chars().take(LONGEST_USER_NAME).collect();
        let bounded = bounded.trim_end().to_owned();
        (!bounded.is_empty()).then_some(bounded)
    }

    fn scope_or(&self, if_unsaid: Option<String>) -> Option<String> {
        let scope = match &self.scope {
            None => if_unsaid,
            Some(said) => said.as_str().map(str::to_owned),
        };
        scope.filter(|scope| fits(scope))
    }
}

#[derive(Clone, Debug)]
struct Turns<T>(Arc<Mutex<BTreeMap<T, Arc<RwLock<()>>>>>);

impl<T> Default for Turns<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Ord> Turns<T> {
    fn of(&self, it: T) -> Arc<RwLock<()>> {
        let mut turns = self.0.lock().expect("nothing here panics");
        turns.entry(it).or_default().clone()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServerAccess {
    Open,
    NeedsSignIn,
    Refused,
    #[default]
    NoAnswer,
}

#[derive(Clone, Debug)]
pub struct Services {
    clients: ConnectorClients,
    internet: Internet,
    built_in: BuiltIn,
    turns: Turns<ToolOwner>,
    shared: Turns<String>,
}

impl PartialEq for Services {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Default for Services {
    fn default() -> Self {
        Self::on(Internet::nowhere(), BuiltIn::default())
    }
}

impl Services {
    pub fn on(internet: Internet, built_in: BuiltIn) -> Self {
        Self::through(meh_link::tls::internet, internet, built_in)
    }

    pub fn through(
        build: impl Fn() -> reqwest::ClientBuilder + Send + Sync + 'static,
        internet: Internet,
        built_in: BuiltIn,
    ) -> Self {
        Self {
            clients: ConnectorClients::new(build, internet.clone()),
            internet,
            built_in,
            turns: Turns::default(),
            shared: Turns::default(),
        }
    }

    pub async fn gets_one(&self, whose: ToolOwner) -> OwnedRwLockReadGuard<()> {
        self.turns.of(whose).read_owned().await
    }

    pub async fn ends_one(&self, whose: ToolOwner) -> OwnedRwLockWriteGuard<()> {
        self.turns.of(whose).write_owned().await
    }

    pub async fn gets_a_shared_one(&self, at: Option<&str>) -> Option<OwnedRwLockReadGuard<()>> {
        Some(self.shared.of(at?.to_owned()).read_owned().await)
    }

    pub async fn ends_a_shared_one(&self, at: Option<&str>) -> Option<OwnedRwLockWriteGuard<()>> {
        Some(self.shared.of(at?.to_owned()).write_owned().await)
    }

    pub fn internet(&self) -> &Internet {
        &self.internet
    }

    pub fn guarded(&self) -> Option<&ScopedHttpClient> {
        self.internet.sender()
    }

    fn client_for_an_account(&self, account: &Account) -> Result<ConnectorClient> {
        let away = || Error::Unreachable(account.signs_in_at().to_owned());
        let http = self.internet.sender().cloned().ok_or_else(away)?;
        Ok(ConnectorClient::strict(http))
    }

    pub fn clients(&self) -> &ConnectorClients {
        &self.clients
    }

    fn open_client(&self, server: &Url) -> Result<ConnectorClient> {
        self.clients.open(server).map_err(|_| unreachable(server))
    }

    fn guarded_client(&self, server: &Url) -> Result<ConnectorClient> {
        let made = self.clients.guarded(server);
        made.map_err(|_| unreachable(server))
    }

    async fn greet_from_the_right_client(
        &self,
        server: &Url,
        network: Option<Network>,
    ) -> Result<(ConnectorClient, Greeting)> {
        let access = self.clients.access(server, network);
        if access != Access::Open {
            let client = self.guarded_client(server)?;
            match greet(&client, server).await {
                Err(Error::LeadsNearby(_)) if access == Access::Undecided => {}
                greeting => return Ok((client, greeting?)),
            }
        }
        let client = self.open_client(server)?;
        let greeting = greet(&client, server).await?;
        Ok((client, greeting))
    }

    async fn post(
        &self,
        its: &SignsInAt<'_>,
        who: &ClientAt,
        at: &str,
        fields: &[(&str, &str)],
    ) -> Result<(reqwest::Response, Option<Network>)> {
        let server = safe(its.server)?;
        if let Some(account) = its.made_for {
            let client = self.client_for_an_account(account)?;
            let reply = post(&client, &server, who, at, fields).await?;
            return Ok((reply, its.network));
        }
        let access = self.clients.access(&server, its.network);
        if access == Access::Open {
            let client = self.open_client(&server)?;
            let reply = post(&client, &server, who, at, fields).await?;
            return Ok((reply, its.network));
        }
        let guarded = self.guarded_client(&server)?;
        match post(&guarded, &server, who, at, fields).await {
            Err(Error::LeadsNearby(why)) if access == Access::Undecided => {
                let client = self.client_if_its_local(&server, why).await?;
                let network = self.clients.learned(&server, &client);
                let reply = post(&client, &server, who, at, fields).await?;
                Ok((reply, network))
            }
            answer => Ok((answer?, its.network)),
        }
    }

    async fn client_if_its_local(&self, server: &Url, why: String) -> Result<ConnectorClient> {
        let (client, _) = self.greet_from_the_right_client(server, None).await?;
        match client.is_guarded() {
            true => Err(Error::LeadsNearby(why)),
            false => Ok(client),
        }
    }

    pub async fn begin(
        &self,
        place: Place,
        network: Option<Network>,
        redirect: String,
    ) -> Result<(String, Attempt)> {
        if !comes_back_to_this_device(&redirect) {
            return Err(refused("that isn't an address sign-in can come back to"));
        }
        match place {
            Place::Server(server) => self.begin_at(&server, network, redirect).await,
            Place::Account(account) | Place::Shipped(account) => begin_with(*account, redirect),
            Place::Nowhere => Err(refused("there's nothing to sign in to")),
        }
    }

    pub fn is_guarded_on_the_internet(&self, server: &str) -> bool {
        let access = |at| self.clients.access(&at, Some(Network::Internet));
        safe(server).is_ok_and(|at| access(at) == Access::Guarded)
    }

    pub async fn check_access(&self, server: &str, network: Option<Network>) -> Checked {
        let Ok(at) = safe(server) else {
            return Checked::default();
        };
        let greeted = self.greet_from_the_right_client(&at, network).await;
        let Ok((client, greeting)) = greeted else {
            return Checked::default();
        };
        let access = match greeting.status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                let found = found(&client, &at, &greeting).await;
                match found.is_ok_and(|found| found.issuer.lets_apps_in()) {
                    true => ServerAccess::NeedsSignIn,
                    false => ServerAccess::Refused,
                }
            }
            status if status.is_success() => ServerAccess::Open,
            _ => ServerAccess::NoAnswer,
        };
        let learned = self.clients.learned(&at, &client);
        Checked {
            access,
            network: learned.filter(|_| access == ServerAccess::NeedsSignIn),
        }
    }

    async fn begin_at(
        &self,
        server: &str,
        network: Option<Network>,
        redirect: String,
    ) -> Result<(String, Attempt)> {
        let at = safe(server)?;
        let (http, greeting) = self.greet_from_the_right_client(&at, network).await?;
        let Found {
            resource,
            issuer: found,
        } = found(&http, &at, &greeting).await?;
        let scope = part(&greeting.challenge, "scope").or_else(|| {
            let scopes = resource.map(|resource| resource.scopes_supported);
            scopes
                .filter(|scopes| !scopes.is_empty())
                .map(|scopes| scopes.join(" "))
        });
        let scope = scope.map(|scope| {
            if found.can_stay_signed_in() && !stays_signed_in(&scope) {
                format!("{scope} {STAYS_SIGNED_IN}")
            } else {
                scope
            }
        });
        let url = safe_for(&at, &found.authorization_endpoint)?;
        if !http.may_open_in_a_browser(&url).await {
            return Err(leads_nearby(&at, &url));
        }
        let client = client(&http, &at, &found, &redirect, scope.as_deref()).await?;
        let attempt = Attempt {
            server: server.to_owned(),
            issuer: found.issuer,
            answers_name_it: found.authorization_response_iss_parameter_supported,
            state: random_token(),
            verifier: random_token(),
            redirect,
            scope,
            made_for: None,
            network: self.clients.learned(&at, &http),
            client,
        };
        Ok((attempt.asks_at(url), attempt))
    }

    pub async fn finish(&self, whose: ToolOwner, attempt: Attempt, back: &str) -> Result<Session> {
        let back = Url::parse(back)
            .map_err(|_| refused("that isn't the address you were sent back to. Copy all of it"))?;
        let said: BTreeMap<_, _> = back.query_pairs().collect();
        let get = |name: &str| said.get(name).map(AsRef::<str>::as_ref);
        if get("state") != Some(&attempt.state) {
            return Err(refused(
                "that answer belongs to another sign-in. Start again",
            ));
        }
        let is_from_its_issuer = match get("iss") {
            Some(iss) if attempt.made_for.is_some() => origin_of(iss) == attempt.issuer,
            Some(iss) => iss == attempt.issuer,
            None => !attempt.answers_name_it,
        };
        if !is_from_its_issuer {
            return Err(refused("that answer came from somewhere else. Start again"));
        }
        match get("error") {
            Some("access_denied") => return Err(refused("you said no to its question")),
            Some(_) => return Err(refused("it couldn't sign you in. Start again")),
            None => {}
        }
        let code = get("code").ok_or_else(|| refused("its answer had no code in it"))?;
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &attempt.redirect),
            ("code_verifier", &attempt.verifier),
        ];
        fields.extend(resource(attempt.made_for.as_ref(), &attempt.server));
        let its = attempt.signs_in_at();
        let exchanged = self.exchange(whose, &its, &attempt.client, &fields).await;
        let (granted, network) = exchanged.map_err(|error| match error {
            Error::Over => refused("that sign-in took too long. Start again"),
            error => error,
        })?;
        let mut session = Session {
            network,
            who: granted.who(),
            user_id: granted.user_id(),
            name: granted.user_name(),
            since_ms: Some(now_ms()),
            signed_in_ms: now_ms(),
            scope: granted.scope_or(attempt.scope),
            server: attempt.server,
            made_for: attempt.made_for,
            client: attempt.client,
            tokens: Some(tokens(granted, None)),
        };
        match self.who(&session).await {
            Ok(who) => session.who = who.or(session.who),
            Err(error) => {
                if let Err(error) = self.revoke(whose, &session, Ends::OnlyIt).await {
                    tracing::warn!("exception.message" = %error, "couldn't end a sign-in");
                }
                return Err(error);
            }
        }
        Ok(session)
    }

    async fn who(&self, session: &Session) -> Result<Option<String>> {
        let account = session.made_for.as_ref();
        let Some((account, who)) = account.and_then(|its| Some((its, its.who()?))) else {
            return Ok(None);
        };
        let at = safe(who.url())?;
        let word = account.word_for(at.host_str().unwrap_or_default());
        let (Some(word), Some(value)) = (word, session.access()) else {
            return Ok(None);
        };
        let token = Token {
            word: word.to_owned(),
            value: value.to_owned(),
        };
        let http = self.client_for_an_account(account)?.http;
        let keyed = http.with(&at, [(AUTHORIZATION, token.header())]);
        let keyed = keyed.map_err(|_| unreachable(&at))?;
        let asking = http.client().get(at.clone()).timeout(LONGEST);
        let asking = asking.header(ACCEPT, "application/json");
        let reply = keyed.sends(asking).await.map_err(|_| unreachable(&at))?;
        if !reply.status().is_success() {
            return Err(unreachable(&at));
        }
        let said: Value = read(reply).await.ok_or_else(|| unreachable(&at))?;
        let who_it_is = who.is_in(&said).map(str::to_owned);
        let nobody = || refused("it didn't say who signed in. Start again");
        who_it_is.map(Some).ok_or_else(nobody)
    }

    pub async fn renew(&self, whose: ToolOwner, session: &mut Session) -> Result<()> {
        let old = session.tokens.clone().and_then(|tokens| tokens.refresh);
        let old = old.ok_or(Error::Over)?;
        let mut fields = vec![("grant_type", "refresh_token"), ("refresh_token", &*old)];
        fields.extend(resource(session.made_for.as_ref(), &session.server));
        let its = session.signs_in_at();
        let exchanged = self.exchange(whose, &its, &session.client, &fields).await;
        let (granted, network) = exchanged?;
        session.network = network;
        if granted.says_its_scope() {
            session.scope = granted.scope_or(None);
        }
        let was = session.user_id.take();
        session.user_id = granted.user_id().or(was.clone());
        let user_changed = was.is_some() && session.user_id != was;
        let new_name = granted.user_name();
        if user_changed {
            session.who = granted.who();
            session.name = new_name;
            let after = session.since_ms.map_or(0, |since| since + 1);
            session.since_ms = Some(now_ms().max(after));
        } else {
            session.name = new_name.or(session.name.take());
        }
        session.tokens = Some(tokens(granted, Some(old)));
        if let Some(its) = self.built_in.of(whose, session.made_for.as_ref()) {
            session.client.id.clone_from(&its.app()?.id);
        }
        Ok(())
    }

    pub fn is_renewed_to_end(&self, whose: ToolOwner, session: &Session) -> bool {
        let is_ended_with_its_token = self.built_in.of(whose, session.made_for.as_ref()).is_some();
        is_ended_with_its_token && session.is_over() && session.can_be_renewed()
    }

    pub async fn revoke(&self, whose: ToolOwner, session: &Session, ends: Ends) -> Result<Ended> {
        let Some(tokens) = &session.tokens else {
            return Ok(Ended::There);
        };
        if self.built_in.of(whose, session.made_for.as_ref()).is_some() {
            return self.revoke_with_a_secret(whose, session, ends).await;
        }
        let Some(at) = &session.client.revocation_endpoint else {
            return Ok(Ended::OnlyHere);
        };
        let (token, kind) = match &tokens.refresh {
            Some(refresh) => (refresh, "refresh_token"),
            None => (&tokens.access, "access_token"),
        };
        let fields = [("token", &**token), ("token_type_hint", kind)];
        let its = session.signs_in_at();
        let (reply, _) = self.post(&its, &session.client, at, &fields).await?;
        match reply.status() {
            status if status.is_success() => Ok(Ended::There),
            status => Err(refused(format!("it answered {status}"))),
        }
    }

    async fn revoke_with_a_secret(
        &self,
        whose: ToolOwner,
        session: &Session,
        ends: Ends,
    ) -> Result<Ended> {
        let made_for = session.made_for.as_ref();
        let (Some(its), Some(access)) = (self.built_in.of(whose, made_for), session.access())
        else {
            return Ok(Ended::There);
        };
        let app = its.app_of(&session.client.id)?;
        let at = safe(&its.ends_at(app, ends))?;
        let account = made_for.ok_or(Error::WrongApp)?;
        let http = self.client_for_an_account(account)?.http;
        let keyed = http.with_basic(&at, &app.id, &app.secret);
        let keyed = keyed.map_err(|_| unreachable(&at))?;
        let asking = http.client().delete(at.clone());
        let asking = asking
            .timeout(LONGEST)
            .header(ACCEPT, "application/json")
            .header(CONTENT_TYPE, "application/json")
            .body(json!({"access_token": access}).to_string());
        let reply = keyed.sends(asking).await.map_err(|_| unreachable(&at))?;
        let is_its_app = !session.client.id.is_empty();
        match reply.status() {
            status if status.is_success() => Ok(Ended::There),
            StatusCode::NOT_FOUND if is_its_app => Ok(Ended::There),
            StatusCode::NOT_FOUND => Ok(Ended::OnlyHere),
            status => Err(refused(format!("it answered {status}"))),
        }
    }

    fn client_with_its_secret(
        &self,
        whose: ToolOwner,
        made_for: Option<&Account>,
        client: &ClientAt,
    ) -> Result<ClientAt> {
        let Some(its) = self.built_in.of(whose, made_for) else {
            return Ok(client.clone());
        };
        let app = its.app_of(&client.id)?;
        Ok(ClientAt {
            id: app.id.clone(),
            secret: Some(app.secret.clone()),
            sends_secret_in_body: true,
            ..client.clone()
        })
    }

    async fn exchange(
        &self,
        whose: ToolOwner,
        its: &SignsInAt<'_>,
        client: &ClientAt,
        fields: &[(&str, &str)],
    ) -> Result<(Granted, Option<Network>)> {
        let made_for = its.made_for;
        let away = || match Url::parse(&client.token_endpoint) {
            Ok(at) => unreachable(&at),
            Err(_) => Error::Unreachable("it".to_owned()),
        };
        let client = &self.client_with_its_secret(whose, made_for, client)?;
        let at = &client.token_endpoint;
        let (reply, network) = self.post(its, client, at, fields).await?;
        let status = reply.status();
        let said: Option<Value> = read(reply).await;
        let code = said.as_ref().and_then(|said| said["error"].as_str());
        if status.is_success() && code.is_none() {
            let granted = said.and_then(|said| serde_json::from_value(said).ok());
            return granted.map(|granted| (granted, network)).ok_or_else(away);
        }
        match code.unwrap_or_default() {
            "invalid_client" if client.shared_at().is_some() => Err(Error::CouldntReadMeh),
            code if WRONG_APP.contains(&code) => match self.built_in.of(whose, made_for) {
                Some(_) => Err(Error::WrongApp),
                None => Err(refused("it no longer knows meh. Sign in again")),
            },
            code if OVER.contains(&code) => Err(Error::Over),
            _ if status.is_server_error() || matches!(status.as_u16(), 408 | 429) => Err(away()),
            code => {
                let is_usual = USUAL_CODES.contains(&code);
                tracing::error!(
                    "error.type" = if is_usual { code } else { "another" },
                    "http.response.status_code" = status.as_u16(),
                    "a sign-in was refused"
                );
                Err(refused("it refused that sign-in. Start again"))
            }
        }
    }
}

async fn found(http: &ConnectorClient, at: &Url, greeting: &Greeting) -> Result<Found> {
    let resource = resource_of(http, at, &greeting.challenge).await?;
    let has_sign_in = resource
        .as_ref()
        .is_some_and(|resource| !resource.authorization_servers.is_empty());
    if greeting.status.is_success() && !has_sign_in {
        return Err(refused(
            "it lets everybody in, so there's nothing to sign in to",
        ));
    }
    let issuer = resource
        .as_ref()
        .and_then(|resource| resource.authorization_servers.first().cloned())
        .unwrap_or_else(|| at.origin().ascii_serialization());
    let issuer = issuer_of(http, at, &issuer).await?;
    Ok(Found { resource, issuer })
}

async fn greet(http: &ConnectorClient, server: &Url) -> Result<Greeting> {
    let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "meh", "version": meh_link::release::VERSION},
    }});
    check(http, server, server).await?;
    let asking = http
        .http
        .client()
        .post(server.clone())
        .timeout(LONGEST)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json, text/event-stream")
        .body(hello.to_string());
    let reply = asking
        .send()
        .await
        .map_err(|error| failed(server, server, &error))?;
    let challenges = reply.headers().get_all(WWW_AUTHENTICATE).iter();
    let challenges: Vec<_> = challenges.filter_map(|it| it.to_str().ok()).collect();
    Ok(Greeting {
        status: reply.status(),
        challenge: that_signs_in(&challenges).to_owned(),
    })
}

async fn resource_of(
    http: &ConnectorClient,
    server: &Url,
    challenge: &str,
) -> Result<Option<Resource>> {
    let named = part(challenge, "resource_metadata");
    let named = named.and_then(|url| safe_for(server, &url).ok());
    let usual = well_known(server, "oauth-protected-resource");
    let is_named = named.is_some();
    for (at, is_named) in named
        .into_iter()
        .map(|at| (at, is_named))
        .chain(usual.into_iter().map(|at| (at, false)))
    {
        let found = match get::<Resource>(http, server, &at).await {
            Err(Error::LeadsNearby(_)) if is_named => None,
            found => found?,
        };
        let Some(found) = found else {
            continue;
        };
        let is_its = found.resource.as_deref().is_none_or(|resource| {
            Url::parse(resource).is_ok_and(|url| url.origin() == server.origin())
        });
        if !is_its {
            return Err(refused("its sign-in is for another server"));
        }
        return Ok(Some(found));
    }
    Ok(None)
}

async fn issuer_of(http: &ConnectorClient, server: &Url, issuer: &str) -> Result<Issuer> {
    let at = safe(issuer)?;
    let mut places = well_known(&at, "oauth-authorization-server");
    places.extend(well_known(&at, "openid-configuration"));
    let path = at.path().trim_end_matches('/');
    places.extend(
        at.join(&format!("{path}/.well-known/openid-configuration"))
            .ok(),
    );
    let mut goes_by_another_name = false;
    for place in places {
        let Some(found) = get::<Issuer>(http, server, &place).await? else {
            continue;
        };
        if found.issuer != issuer {
            goes_by_another_name = true;
            continue;
        }
        let methods = &found.code_challenge_methods_supported;
        if !methods.iter().any(|method| method == "S256") {
            return Err(refused(
                "its sign-in is too old to be safe. Use a key instead",
            ));
        }
        return Ok(found);
    }
    Err(refused(if goes_by_another_name {
        "its sign-in goes by another name than it says, so meh won't use it. Use a key instead"
    } else {
        "it doesn't say how to sign in. Use a key instead"
    }))
}

async fn client(
    http: &ConnectorClient,
    server: &Url,
    issuer: &Issuer,
    redirect: &str,
    scope: Option<&str>,
) -> Result<ClientAt> {
    let token_endpoint = safe_for(server, &issuer.token_endpoint)?;
    check(http, server, &token_endpoint).await?;
    let revocation_endpoint = issuer.revocation_endpoint.clone();
    let mut revocation_endpoint = revocation_endpoint.and_then(|at| safe_for(server, &at).ok());
    if let Some(at) = &revocation_endpoint
        && let Err(Error::LeadsNearby(_) | Error::Refused(_)) = check(http, server, at).await
    {
        revocation_endpoint = None;
    }
    let reads = issuer.client_id_metadata_document_supported;
    let client = match &issuer.registration_endpoint {
        Some(at) if !reads || !is_published(redirect) => {
            register(http, server, at, redirect, scope).await?
        }
        _ if reads => Registered::as_published(),
        _ => {
            return Err(refused(
                "it only lets in apps that it knows, and meh isn't one. Use a key instead",
            ));
        }
    };
    let method = client.token_endpoint_auth_method.as_deref();
    Ok(ClientAt {
        id: client.client_id,
        secret: client.client_secret.filter(|_| method != Some("none")),
        sends_secret_in_body: method == Some("client_secret_post"),
        token_endpoint: token_endpoint.into(),
        revocation_endpoint: revocation_endpoint.map(Into::into),
    })
}

async fn register(
    http: &ConnectorClient,
    server: &Url,
    at: &str,
    redirect: &str,
    scope: Option<&str>,
) -> Result<Registered> {
    let mut who = about_meh(&[redirect]);
    if let Some(scope) = scope {
        who["scope"] = scope.into();
    }
    let at = safe_for(server, at)?;
    check(http, server, &at).await?;
    let post = http.http.client().post(at.clone()).timeout(LONGEST);
    let post = post.header(CONTENT_TYPE, "application/json");
    let reply = post.body(who.to_string()).send().await;
    let reply = reply.map_err(|error| failed(server, &at, &error))?;
    if !reply.status().is_success() {
        return Err(refused("it doesn't let meh sign in. Use a key instead"));
    }
    read(reply).await.ok_or_else(|| unreachable(server))
}

async fn get<T: DeserializeOwned>(
    http: &ConnectorClient,
    server: &Url,
    at: &Url,
) -> Result<Option<T>> {
    let at = &safe_for(server, at.as_str())?;
    check(http, server, at).await?;
    let asking = http
        .http
        .client()
        .get(at.clone())
        .timeout(LONGEST)
        .header(ACCEPT, "application/json");
    let reply = asking.send().await;
    let reply = reply.map_err(|error| failed(server, at, &error))?;
    if reply.status().is_server_error() {
        return Err(unreachable(at));
    }
    if !reply.status().is_success() {
        return Ok(None);
    }
    Ok(read(reply).await)
}

async fn check(http: &ConnectorClient, server: &Url, at: &Url) -> Result<()> {
    let checked = http.check(at).await;
    checked.map_err(|why| failed(server, at, &*why))
}

fn failed(server: &Url, at: &Url, error: &(dyn std::error::Error + 'static)) -> Error {
    match was_kept_from_nearby(error) {
        true => leads_nearby(server, at),
        false if was_kept_from_cloud_metadata(error) => refused(METADATA),
        false => unreachable(at),
    }
}

fn leads_nearby(server: &Url, at: &Url) -> Error {
    let why = match at.host_str().filter(|_| at.host() == server.host()) {
        Some(host) => format!(
            "{host} leads to your gateway's local network now, so meh didn't connect. If you moved \
             it there, remove it and add it again"
        ),
        None => "its sign-in leads to your gateway's local network, but it's on the internet \
                 itself, so meh won't use it"
            .to_owned(),
    };
    Error::LeadsNearby(why)
}

async fn post(
    http: &ConnectorClient,
    server: &Url,
    client: &ClientAt,
    at: &str,
    fields: &[(&str, &str)],
) -> Result<reqwest::Response> {
    let at = safe(at)?;
    check(http, server, &at).await?;
    let http = &http.http;
    let post = http.client().post(at.clone()).timeout(LONGEST);
    let mut keyed = None;
    let mut fields = fields.to_vec();
    fields.push(("client_id", &client.id));
    match &client.secret {
        Some(secret) if client.sends_secret_in_body => {
            fields.push(("client_secret", secret));
        }
        Some(secret) => {
            let quote = |text: &str| -> String {
                url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
            };
            let its = http.with_basic(&at, &quote(&client.id), &quote(secret));
            keyed = Some(its.map_err(|_| unreachable(&at))?);
        }
        None => {}
    }
    let post = post
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json")
        .body(form(&fields));
    match keyed {
        Some(keyed) => {
            let reply = keyed.sends(post).await;
            reply.map_err(|error| failed(server, &at, &error))
        }
        None => {
            let reply = post.send().await;
            reply.map_err(|error| failed(server, &at, &error))
        }
    }
}

async fn read<T: DeserializeOwned>(reply: reqwest::Response) -> Option<T> {
    serde_json::from_slice(&at_most(LARGEST, reply).await?).ok()
}

fn about_meh(redirects: &[&str]) -> Value {
    json!({
        "client_name": "meh",
        "client_uri": "https://meh.tools",
        "application_type": "native",
        "redirect_uris": redirects,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    })
}

fn unreachable(at: &Url) -> Error {
    Error::Unreachable(at.host_str().unwrap_or("it").to_owned())
}

fn stays_signed_in(scope: &str) -> bool {
    scope.split(' ').any(|scope| scope == STAYS_SIGNED_IN)
}

fn is_loopback(url: &Url) -> bool {
    let is_any_of_its_own = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.to_canonical().is_unspecified(),
        _ => false,
    };
    is_any_of_its_own || is_this_device(url)
}

fn safe(url: &str) -> Result<Url> {
    let url = address::read(url).map_err(refused)?;
    let is_private = url.scheme() == "https" || url.scheme() == "http" && is_loopback(&url);
    if is_private {
        Ok(url)
    } else {
        Err(refused(format!(
            "{url} isn't encrypted, so meh won't sign in there"
        )))
    }
}

fn safe_for(server: &Url, url: &str) -> Result<Url> {
    let url = safe(url)?;
    if is_loopback(&url) && !is_loopback(server) {
        return Err(refused(
            "its sign-in points at your gateway itself, so meh won't use it",
        ));
    }
    Ok(url)
}

fn well_known(at: &Url, name: &str) -> Vec<Url> {
    let path = at.path().trim_end_matches('/');
    let with_path = format!("/.well-known/{name}{path}");
    let without = format!("/.well-known/{name}");
    let mut all = vec![with_path];
    if !path.is_empty() {
        all.push(without);
    }
    all.iter().filter_map(|path| at.join(path).ok()).collect()
}

fn that_signs_in<'a>(challenges: &[&'a str]) -> &'a str {
    let is_bearer = |its: &&&str| {
        let scheme = its.split(' ').next();
        scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer"))
    };
    let names_it = |its: &&&str| part(its, "resource_metadata").is_some();
    let from_bearer = |its: &'a str| {
        let at = its.to_ascii_lowercase().find("bearer ").unwrap_or(0);
        &its[at..]
    };
    let challenges: Vec<_> = challenges.iter().map(|its| from_bearer(its)).collect();
    let its = challenges.iter().filter(is_bearer).find(names_it);
    let its = its.or_else(|| challenges.iter().find(is_bearer));
    its.or(challenges.first()).copied().unwrap_or_default()
}

fn part(challenge: &str, name: &str) -> Option<String> {
    let start = challenge.find(&format!("{name}=\""))? + name.len() + 2;
    let value = challenge[start..].split('"').next()?;
    (!value.is_empty()).then(|| value.to_owned())
}

fn email(id_token: &str) -> Option<String> {
    let claims = URL_SAFE_NO_PAD.decode(id_token.split('.').nth(1)?).ok()?;
    let claims: Value = serde_json::from_slice(&claims).ok()?;
    claims["email"].as_str().map(str::to_owned)
}

fn tokens(granted: Granted, before: Option<String>) -> Tokens {
    Tokens {
        access: granted.access_token,
        refresh: granted.refresh_token.or(before),
        ends_ms: granted
            .expires_in
            .map(|seconds| now_ms().saturating_add(seconds.saturating_mul(1000))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::{Request, State},
        http::{HeaderMap, StatusCode},
        middleware::{Next, from_fn_with_state},
        response::{AppendHeaders, IntoResponse, Redirect, Response},
        routing::{get, post},
    };
    use meh_link::{
        listen::encrypt,
        oauth_callback::{PORTS, redirect},
        tls::GatewayCertificate,
    };
    use std::{
        net::{IpAddr, SocketAddr},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };
    use tokio::net::TcpListener;

    mod networks;

    fn whose() -> ToolOwner {
        meh_proto::id::ConnectorId::made_at(1).into()
    }

    type Asked = Arc<Mutex<Vec<BTreeMap<String, String>>>>;

    #[derive(Clone)]
    struct Server {
        at: String,
        asked: Asked,
        registered: Arc<Mutex<Vec<Value>>>,
        resource: String,
        pkce: Vec<String>,
        registers: bool,
        turns_apps_away: bool,
        forgets_meh: Arc<AtomicBool>,
        also_says: Value,
        scope: String,
        grants: Value,
        revokes: StatusCode,
        metadata: String,
        issuer: String,
        heard: Arc<Mutex<Vec<String>>>,
        turned_away_with: StatusCode,
        redirects_login_to: Option<String>,
    }

    async fn hear(State(server): State<Server>, asked: Request, next: Next) -> Response {
        let path = asked.uri().path().to_owned();
        server.heard.lock().unwrap().push(path);
        next.run(asked).await
    }

    async fn mcp(State(server): State<Server>, headers: HeaderMap) -> impl IntoResponse {
        if headers.contains_key(AUTHORIZATION) {
            return (StatusCode::OK, [(WWW_AUTHENTICATE, String::new())]);
        }
        let challenge = format!(
            "Bearer resource_metadata=\"{}\", scope=\"{}\"",
            server.metadata, server.scope
        );
        (server.turned_away_with, [(WWW_AUTHENTICATE, challenge)])
    }

    async fn two_ways(State(server): State<Server>) -> impl IntoResponse {
        let bearer = format!(
            "Bearer resource_metadata=\"{}\", scope=\"read\"",
            server.metadata
        );
        let both = [
            (WWW_AUTHENTICATE, "Basic realm=\"its\"".to_owned()),
            (WWW_AUTHENTICATE, bearer),
        ];
        (StatusCode::UNAUTHORIZED, AppendHeaders(both))
    }

    async fn metadata(State(server): State<Server>) -> Json<Value> {
        Json(json!({"resource": server.resource, "authorization_servers": [server.issuer]}))
    }

    async fn issuer(State(server): State<Server>) -> Response {
        if let Some(elsewhere) = &server.redirects_login_to {
            return Redirect::temporary(elsewhere).into_response();
        }
        let at = &server.at;
        let mut said = json!({
            "issuer": format!("{at}/login"),
            "authorization_endpoint": format!("{at}/authorize?from=meh"),
            "token_endpoint": format!("{at}/token"),
            "code_challenge_methods_supported": server.pkce,
        });
        if server.registers {
            said["registration_endpoint"] = format!("{at}/register").into();
        }
        let also = server.also_says.as_object().unwrap().clone();
        said.as_object_mut().unwrap().extend(also);
        Json(said).into_response()
    }

    async fn register(
        State(server): State<Server>,
        Json(who): Json<Value>,
    ) -> (StatusCode, Json<Value>) {
        if server.turns_apps_away {
            let why = json!({"error": "invalid_client_metadata"});
            return (StatusCode::BAD_REQUEST, Json(why));
        }
        server.registered.lock().unwrap().push(who);
        let client = json!({"client_id": "meh-1", "client_secret": "s3cret",
            "token_endpoint_auth_method": "client_secret_basic"});
        (StatusCode::CREATED, Json(client))
    }

    async fn token(
        State(server): State<Server>,
        headers: HeaderMap,
        asked: String,
    ) -> (StatusCode, Json<Value>) {
        let asked = url::form_urlencoded::parse(asked.as_bytes());
        let asked: BTreeMap<_, _> = asked.into_owned().collect();
        let basic = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("meh-1:s3cret")
        );
        let sent = headers
            .get(AUTHORIZATION)
            .map(|sent| sent.to_str().unwrap());
        let is_registered = asked["client_id"] != PUBLISHED_AT;
        assert_eq!(sent, is_registered.then_some(&*basic));
        if server.forgets_meh.load(Ordering::Relaxed) {
            let forgot = json!({"error": "invalid_client"});
            return (StatusCode::UNAUTHORIZED, Json(forgot));
        }
        let renews = asked["grant_type"] == "refresh_token";
        server.asked.lock().unwrap().push(asked.clone());
        if renews && asked["refresh_token"] != "refresh-1" {
            let over = json!({"error": "invalid_grant"});
            return (StatusCode::BAD_REQUEST, Json(over));
        }
        let claims = URL_SAFE_NO_PAD.encode(json!({"email": "dana@acme.dev"}).to_string());
        let granted = if renews {
            json!({"access_token": "access-2", "refresh_token": "refresh-2", "expires_in": 60,
                "scope": server.grants})
        } else {
            json!({"access_token": "access-1", "refresh_token": "refresh-1", "expires_in": 60,
                "id_token": format!("x.{claims}.x"), "scope": server.grants})
        };
        (StatusCode::OK, Json(granted))
    }

    async fn revoke(State(server): State<Server>) -> StatusCode {
        server.revokes
    }

    async fn serve(change: impl FnOnce(&mut Server)) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let (server, router) = server_at(at, change);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        server
    }

    async fn serve_encrypted(host: &str, change: impl FnOnce(&mut Server)) -> Server {
        serve_encrypted_at([127, 0, 0, 1].into(), host, change).await
    }

    async fn serve_encrypted_at(
        ip: IpAddr,
        host: &str,
        change: impl FnOnce(&mut Server),
    ) -> Server {
        serve_encrypted_on((ip, 0).into(), host, change).await
    }

    async fn serve_encrypted_on(
        address: SocketAddr,
        host: &str,
        change: impl FnOnce(&mut Server),
    ) -> Server {
        let certificate = GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let listener = TcpListener::bind(address).await.unwrap();
        let listener = encrypt(listener, config.into(), None).unwrap();
        let at = format!("https://{host}:{}", listener.address.port());
        let (server, router) = server_at(at, change);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        server
    }

    const ELSEWHERE: &str = "mcp.example";

    fn sign_ins_that_reach_elsewhere() -> Services {
        let http = || {
            meh_link::tls::internet()
                .tls_danger_accept_invalid_certs(true)
                .resolve(ELSEWHERE, ([127, 0, 0, 1], 0).into())
        };
        Services::through(http, Internet::nowhere(), BuiltIn::default())
    }

    fn server_at(at: String, change: impl FnOnce(&mut Server)) -> (Server, Router) {
        let mut server = Server {
            resource: format!("{at}/mcp"),
            asked: Asked::default(),
            registered: Arc::default(),
            pkce: vec!["S256".into()],
            registers: true,
            turns_apps_away: false,
            forgets_meh: Arc::default(),
            also_says: json!({}),
            scope: "read write".into(),
            grants: Value::Null,
            revokes: StatusCode::OK,
            metadata: format!("{at}/its-metadata"),
            issuer: format!("{at}/login"),
            heard: Arc::default(),
            turned_away_with: StatusCode::UNAUTHORIZED,
            redirects_login_to: None,
            at,
        };
        change(&mut server);
        let router = Router::new()
            .route("/mcp", post(mcp))
            .route("/its-metadata", get(metadata))
            .route("/two-ways", post(two_ways))
            .route("/.well-known/oauth-protected-resource/mcp", get(metadata))
            .route("/open", post(|| async { "hello" }))
            .route("/.well-known/oauth-protected-resource/open", get(metadata))
            .route("/free", post(|| async { "hello" }))
            .route(
                "/.well-known/oauth-protected-resource/free",
                get(|| async { Json(json!({"error": "not found"})) }),
            )
            .route("/plain", post(|| async { "hello" }))
            .route("/.well-known/oauth-authorization-server/login", get(issuer))
            .route("/register", post(register))
            .route("/token", post(token))
            .route("/revoke", post(revoke))
            .layer(from_fn_with_state(server.clone(), hear))
            .with_state(server.clone());
        (server, router)
    }

    const REDIRECT: &str = "http://127.0.0.1:5000/auth/callback";

    #[tokio::test]
    async fn signing_in_and_staying_signed_in() {
        let server = serve(|_| {}).await;
        let sign_ins = Services::default();
        let address = format!("{}/mcp", server.at);
        let (url, attempt) = sign_ins
            .begin_at(&address, None, REDIRECT.into())
            .await
            .unwrap();
        let url = Url::parse(&url).unwrap();
        let asks: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(asks["from"], "meh");
        assert_eq!(asks["resource"], address);
        assert_eq!(asks["scope"], "read write");
        assert_eq!(asks["client_id"], "meh-1");
        let who = server.registered.lock().unwrap()[0].clone();
        assert_eq!(who["scope"], "read write");
        assert_eq!(who["application_type"], "native");
        assert_eq!(who["redirect_uris"], json!([REDIRECT]));

        let back = format!("{REDIRECT}?code=the-code&state={}", asks["state"]);
        let mut session = sign_ins.finish(whose(), attempt, &back).await.unwrap();
        assert_eq!(session.who.as_deref(), Some("dana@acme.dev"));
        assert_eq!(session.access(), Some("access-1"));
        let verifier = server.asked.lock().unwrap()[0]["code_verifier"].clone();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        assert_eq!(asks["code_challenge"], challenge);

        assert!(session.needs_renewing());
        sign_ins.renew(whose(), &mut session).await.unwrap();
        assert_eq!(session.access(), Some("access-2"));
        let mut again = Session::read(&session.kept()).unwrap();
        let over = sign_ins.renew(whose(), &mut again).await;
        assert!(matches!(over, Err(Error::Over)));
        again.end();
        assert!(again.is_over() && !again.needs_renewing());
    }

    async fn signed_in_to(server: &Server) -> Session {
        let sign_ins = Services::default();
        let address = format!("{}/mcp", server.at);
        let (_, attempt) = sign_ins
            .begin_at(&address, None, REDIRECT.into())
            .await
            .unwrap();
        let back = format!("{REDIRECT}?code=the-code&state={}", attempt.state);
        sign_ins.finish(whose(), attempt, &back).await.unwrap()
    }

    #[tokio::test]
    async fn a_session_keeps_what_was_granted_and_what_was_asked_if_that_isnt_said() {
        let too_long = "read ".repeat(LONGEST_SCOPE);
        for (asked, grants, kept) in [
            ("read write", json!(null), vec!["read", "write"]),
            ("read write", json!("read"), vec!["read"]),
            ("read write", json!(["read"]), vec![]),
            ("read offline_access", json!(null), vec!["read"]),
            ("read offline_access", json!(""), vec![]),
            ("read", json!(too_long), vec![]),
        ] {
            let server = serve(|server| {
                (server.scope, server.grants) = (asked.into(), grants);
            });
            assert_eq!(signed_in_to(&server.await).await.scopes(), kept, "{asked}");
        }

        let before = now_ms();
        let first = serve(|server| server.grants = json!("read write")).await;
        let first = signed_in_to(&first).await;
        let since = first.since_ms.unwrap();
        assert!((before..=now_ms()).contains(&since));
        for (grants, kept) in [
            (json!("read"), vec!["read"]),
            (json!(null), vec!["read", "write"]),
            (json!(["read"]), vec![]),
            (json!(too_long), vec![]),
        ] {
            let server = serve(|server| server.grants = grants.clone()).await;
            let mut session = first.clone();
            session.client.token_endpoint = format!("{}/token", server.at);
            Services::default()
                .renew(whose(), &mut session)
                .await
                .unwrap();
            assert_eq!(session.scopes(), kept);
            assert_eq!(session.since_ms, Some(since), "renewing isn't signing in");
        }
    }

    #[tokio::test]
    async fn a_session_from_an_older_mehd_has_no_date_and_gets_none() {
        let session = signed_in_to(&serve(|_| {}).await).await;
        let mut kept: Value = serde_json::from_str(&session.kept()).unwrap();
        let fields = kept.as_object_mut().unwrap();
        for new in ["since_ms", "scope"] {
            fields.remove(new).unwrap();
        }
        let mut old = Session::read(&kept.to_string()).unwrap();
        assert_eq!(old.access(), Some("access-1"));
        Services::default().renew(whose(), &mut old).await.unwrap();
        assert_eq!((old.since_ms, old.scopes()), (None, vec![]));
    }

    #[tokio::test]
    async fn ending_a_session_says_if_the_service_did_too() {
        let ends = async |also: Value| {
            let server = serve(|server| server.also_says = also).await;
            let session = signed_in_to(&server).await;
            Services::default()
                .revoke(whose(), &session, Ends::All)
                .await
                .ok()
        };
        let here = serve(|_| {}).await;
        let offers = json!({"revocation_endpoint": format!("{}/revoke", here.at)});
        assert_eq!(ends(json!({})).await, Some(Ended::OnlyHere));
        assert_eq!(ends(offers).await, Some(Ended::There));
        let broken = serve(|server| server.revokes = StatusCode::BAD_GATEWAY).await;
        let offers = json!({"revocation_endpoint": format!("{}/revoke", broken.at)});
        assert_eq!(ends(offers).await, None);
        let mut over = signed_in_to(&here).await;
        over.end();
        let ended = Services::default()
            .revoke(whose(), &over, Ends::All)
            .await
            .unwrap();
        assert_eq!(ended, Ended::There, "there was nothing left to end");
    }

    #[test]
    fn a_server_elsewhere_cant_send_meh_to_what_runs_beside_the_gateway() {
        let at = |url: &str| Url::parse(url).unwrap();
        let (elsewhere, here) = (
            at("https://mcp.example/mcp"),
            at("http://127.0.0.1:9000/mcp"),
        );
        for beside in [
            "http://127.0.0.1:8080/token",
            "http://localhost:8080/token",
            "http://[::1]:8080/token",
            "http://2130706433/token",
        ] {
            assert!(safe_for(&elsewhere, beside).is_err(), "{beside}");
            assert!(safe_for(&here, beside).is_ok(), "{beside}");
        }
        assert!(safe_for(&elsewhere, "https://login.example/token").is_ok());
        assert!(safe_for(&here, "http://login.example/token").is_err());
    }

    #[tokio::test]
    async fn signing_in_elsewhere_never_reaches_what_runs_beside_the_gateway() {
        type Lure = fn(&mut Server, &str);
        let refused: [(&str, Lure); 5] = [
            ("issuer", |server, beside| {
                server.issuer = format!("{beside}/login");
            }),
            ("issuer with an address for a path", |server, beside| {
                let beside = beside.strip_prefix("https:").unwrap();
                server.issuer = format!("{}{beside}", server.at);
            }),
            ("authorization", |server, beside| {
                server.also_says = json!({"authorization_endpoint": format!("{beside}/authorize")});
            }),
            ("token", |server, beside| {
                server.also_says = json!({"token_endpoint": format!("{beside}/token")});
            }),
            ("registration", |server, beside| {
                server.also_says = json!({"registration_endpoint": format!("{beside}/register")});
            }),
        ];
        let sign_ins = sign_ins_that_reach_elsewhere();
        let beside = serve_encrypted("127.0.0.1", |_| {}).await;
        for (what, lure) in refused {
            let server = serve_encrypted(ELSEWHERE, |server| lure(server, &beside.at)).await;
            let address = format!("{}/mcp", server.at);
            let begun = sign_ins.begin_at(&address, None, REDIRECT.into()).await;
            let refused = begun.map(|(url, _)| url).unwrap_err().to_string();
            assert!(refused.contains("your gateway itself"), "{what}: {refused}");
        }

        let ignored: [(&str, Lure); 3] = [
            ("nothing", |_, _| {}),
            ("metadata", |server, beside| {
                server.metadata = format!("{beside}/its-metadata");
            }),
            ("revocation", |server, beside| {
                server.also_says = json!({"revocation_endpoint": format!("{beside}/revoke")});
            }),
        ];
        for (what, lure) in ignored {
            let server = serve_encrypted(ELSEWHERE, |server| lure(server, &beside.at)).await;
            let address = format!("{}/mcp", server.at);
            let begun = sign_ins.begin_at(&address, None, REDIRECT.into()).await;
            let (_, attempt) = begun.map_err(|error| format!("{what}: {error}")).unwrap();
            let back = format!("{REDIRECT}?code=the-code&state={}", attempt.state);
            let session = sign_ins.finish(whose(), attempt, &back).await.unwrap();
            sign_ins.revoke(whose(), &session, Ends::All).await.unwrap();
        }
        assert_eq!(*beside.heard.lock().unwrap(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn an_answer_from_elsewhere_is_refused() {
        let server = serve(|_| {}).await;
        let sign_ins = Services::default();
        let address = format!("{}/mcp", server.at);
        for wrong in ["code=c&state=other", "code=c"] {
            let (_, attempt) = sign_ins
                .begin_at(&address, None, REDIRECT.into())
                .await
                .unwrap();
            let back = format!("{REDIRECT}?{wrong}");
            assert!(
                sign_ins.finish(whose(), attempt, &back).await.is_err(),
                "{wrong}"
            );
        }
        let (_, attempt) = sign_ins
            .begin_at(&address, None, REDIRECT.into())
            .await
            .unwrap();
        let state = attempt.state.clone();
        let back = format!("{REDIRECT}?code=c&state={state}&iss=https://evil.example");
        assert!(sign_ins.finish(whose(), attempt, &back).await.is_err());
        assert!(server.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_sign_in_asks_to_stay_where_it_can() {
        let sign_ins = Services::default();
        for (challenge, listed, asked) in [
            (
                "read",
                json!(["read", "offline_access"]),
                "read offline_access",
            ),
            (
                "offline_access read",
                json!(["offline_access"]),
                "offline_access read",
            ),
            ("read", json!(["read"]), "read"),
            ("read", json!(null), "read"),
            ("", json!(["offline_access"]), ""),
        ] {
            let server = serve(|server| {
                server.scope = challenge.into();
                server.also_says = json!({"scopes_supported": listed});
            });
            let address = format!("{}/mcp", server.await.at);
            let (url, _) = sign_ins
                .begin_at(&address, None, REDIRECT.into())
                .await
                .unwrap();
            let asks: BTreeMap<_, _> = Url::parse(&url)
                .unwrap()
                .query_pairs()
                .into_owned()
                .collect();
            let get = |name: &str| asks.get(name).map(String::as_str);
            assert_eq!(get("scope"), Some(asked).filter(|asked| !asked.is_empty()));
            assert_eq!(get("prompt"), None);
        }
    }

    #[tokio::test]
    async fn a_server_that_says_hello_to_anybody_can_still_have_a_sign_in() {
        let server = serve(|_| {}).await;
        let sign_ins = Services::default();
        let begin = async |path: &str| {
            let address = format!("{}{path}", server.at);
            let begun = sign_ins.begin_at(&address, None, REDIRECT.into()).await;
            begun.map(|(url, _)| url).map_err(|error| error.to_string())
        };
        let page = begin("/open").await.unwrap();
        assert!(page.starts_with(&format!("{}/authorize", server.at)));
        for free in ["/free", "/plain"] {
            assert_eq!(
                begin(free).await.unwrap_err(),
                "it lets everybody in, so there's nothing to sign in to",
                "{free}"
            );
        }
    }

    #[tokio::test]
    async fn a_server_wants_a_sign_in_if_it_turns_you_away_and_meh_could_sign_in() {
        let sign_ins = Services::default();
        let wants_one = async |server: &Server, path: &str| {
            let address = format!("{}{path}", server.at);
            let checked = sign_ins.check_access(&address, None).await;
            checked.access == ServerAccess::NeedsSignIn
        };
        let server = serve(|_| {}).await;
        assert!(wants_one(&server, "/mcp").await);
        assert!(!wants_one(&server, "/open").await, "it works without one");
        assert!(!wants_one(&server, "/free").await);
        assert!(
            server.registered.lock().unwrap().is_empty(),
            "it only looks"
        );
        let server = serve(|server| server.registers = false).await;
        assert!(!wants_one(&server, "/mcp").await, "meh can't sign in there");
        let server = serve(|server| {
            server.registers = false;
            server.also_says = json!({"client_id_metadata_document_supported": true});
        })
        .await;
        assert!(
            wants_one(&server, "/mcp").await,
            "it reads what meh published"
        );
        let server = serve(|server| server.pkce = vec![]).await;
        assert!(!wants_one(&server, "/mcp").await, "it isn't safe");
    }

    #[test]
    fn a_server_elsewhere_cant_send_a_sign_in_to_this_computer_by_any_name() {
        let elsewhere = Url::parse("https://mcp.acme.dev/mcp").unwrap();
        for host in [
            "localhost",
            "localhost.",
            "its.localhost",
            "127.0.0.2",
            "0.0.0.0",
            "[::1]",
            "[::]",
            "[::ffff:127.0.0.1]",
        ] {
            let url = format!("https://{host}/authorize");
            assert!(safe_for(&elsewhere, &url).is_err(), "{host}");
        }
        safe_for(&elsewhere, "https://login.acme.dev/authorize").unwrap();
    }

    #[tokio::test]
    async fn what_a_server_says_badly_counts_as_not_said() {
        let sign_ins = Services::default();
        let server = serve(|server| {
            server.also_says = json!({
                "authorization_response_iss_parameter_supported": "true",
                "scopes_supported": "read offline_access",
                "revocation_endpoint": {"url": "https://login.example/revoke"},
            });
        });
        let server = server.await;
        let address = format!("{}/mcp", server.at);
        let (url, attempt) = sign_ins
            .begin_at(&address, None, REDIRECT.into())
            .await
            .unwrap();
        assert!(!url.contains("offline_access"));
        let back = format!("{REDIRECT}?code=the-code&state={}", attempt.state);
        let session = sign_ins.finish(whose(), attempt, &back).await.unwrap();
        assert_eq!(session.client.revocation_endpoint, None);

        for (field, wrong, why) in [
            ("registration_endpoint", json!(7), "apps that it knows"),
            ("code_challenge_methods_supported", json!("S256"), "too old"),
        ] {
            let server = serve(|server| server.also_says = json!({field: wrong})).await;
            let address = format!("{}/mcp", server.at);
            let refused = sign_ins.begin_at(&address, None, REDIRECT.into()).await;
            let refused = refused.map(drop).unwrap_err().to_string();
            assert!(refused.contains(why), "{refused}");
        }

        let resource = json!({"authorization_servers": ["https://login.example"],
            "scopes_supported": "read"});
        let resource: Resource = serde_json::from_value(resource).unwrap();
        assert_eq!(resource.authorization_servers.len(), 1);
        assert!(resource.scopes_supported.is_empty());
    }

    #[tokio::test]
    async fn a_server_reads_what_meh_published_if_it_can_and_registers_it_if_not() {
        let sign_ins = Services::default();
        let listed = redirect(PORTS[1]);
        for (registers, reads, comes_back, id) in [
            (false, true, &*listed, PUBLISHED_AT),
            (true, true, &listed, PUBLISHED_AT),
            (true, false, &listed, "meh-1"),
            (false, true, REDIRECT, PUBLISHED_AT),
            (true, true, REDIRECT, "meh-1"),
        ] {
            let server = serve(|server| {
                server.registers = registers;
                server.also_says = json!({"client_id_metadata_document_supported": reads});
            });
            let server = server.await;
            let address = format!("{}/mcp", server.at);
            let (url, attempt) = sign_ins
                .begin_at(&address, None, comes_back.into())
                .await
                .unwrap();
            let url = Url::parse(&url).unwrap();
            let asks: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
            assert_eq!(asks["client_id"], id);
            assert_eq!(asks["redirect_uri"], comes_back);

            let back = format!("{comes_back}?code=the-code&state={}", attempt.state);
            let session = sign_ins.finish(whose(), attempt, &back).await.unwrap();
            let mut session = Session::read(&session.kept()).unwrap();
            sign_ins.renew(whose(), &mut session).await.unwrap();
            assert_eq!(session.access(), Some("access-2"));
            let asked = server.asked.lock().unwrap();
            assert_eq!(asked.len(), 2);
            assert!(asked.iter().all(|asked| asked["client_id"] == id));
        }
        let closed = serve(|server| server.turns_apps_away = true).await;
        let address = format!("{}/mcp", closed.at);
        let refused = sign_ins.begin_at(&address, None, REDIRECT.into()).await;
        let refused = refused.map(drop).unwrap_err().to_string();
        assert_eq!(refused, "it doesn't let meh sign in. Use a key instead");
    }

    #[tokio::test]
    async fn sign_ins_could_end_together_only_at_one_server_and_for_one_person() {
        let reads = json!({"client_id_metadata_document_supported": true});
        let session = async || {
            let server = serve(|server| {
                (server.registers, server.also_says) = (false, reads.clone());
            });
            signed_in_to(&server.await).await
        };
        let (one, elsewhere) = (session().await, session().await);
        let now = now_ms();
        assert!(one.could_end_with(&one.clone(), now));
        assert!(!one.could_end_with(&elsewhere, now));
        let with = |change: fn(&mut Session)| {
            let mut other = one.clone();
            change(&mut other);
            other.could_end_with(&one, now)
        };
        assert!(with(|it| it.who = None), "nobody said who");
        assert!(!with(|it| it.who = Some("bob@acme.dev".into())));
        assert!(!with(|it| it.client.id = "meh-1".into()));
        assert!(!with(Session::end));
        assert!(!with(|it| {
            let tokens = it.tokens.as_mut().unwrap();
            (tokens.refresh, tokens.ends_ms) = (None, Some(0));
        }));
    }

    #[tokio::test]
    async fn a_server_that_cant_read_who_meh_is_right_now_ends_nothing() {
        let server = serve(|server| {
            server.registers = false;
            server.also_says = json!({"client_id_metadata_document_supported": true});
        });
        let server = server.await;
        let sign_ins = Services::default();
        let mut session = signed_in_to(&server).await;
        server.forgets_meh.store(true, Ordering::Relaxed);
        let renewed = sign_ins.renew(whose(), &mut session).await.unwrap_err();
        assert_eq!(
            renewed.to_string(),
            "it couldn't read who meh is. Try again"
        );
        assert_eq!(session.access(), Some("access-1"));

        server.forgets_meh.store(false, Ordering::Relaxed);
        sign_ins.renew(whose(), &mut session).await.unwrap();
        assert_eq!(session.access(), Some("access-2"));
    }

    #[test]
    fn what_meh_published_is_what_it_says_when_it_registers() {
        let published = include_str!("../../../../../web/site/public/oauth/client-metadata.json");
        let published: Value = serde_json::from_str(published).unwrap();
        let mut redirects = PORTS.map(redirect).to_vec();
        redirects.push(REDIRECT.replace(":5000", ""));
        assert!(
            PORTS
                .map(redirect)
                .iter()
                .all(|at| comes_back_to_this_device(at))
        );
        let redirects: Vec<_> = redirects.iter().map(String::as_str).collect();
        let mut said = about_meh(&redirects);
        said["client_id"] = PUBLISHED_AT.into();
        assert_eq!(published, said);
    }

    #[tokio::test]
    async fn a_server_can_name_its_sign_in_after_another_way_in() {
        let server = serve(|_| {}).await;
        let address = format!("{}/two-ways", server.at);
        let sign_ins = Services::default();
        let (url, _) = sign_ins
            .begin_at(&address, None, REDIRECT.into())
            .await
            .unwrap();
        let url = Url::parse(&url).unwrap();
        assert!(url.path().ends_with("/authorize"));
        let mut asks = url.query_pairs();
        assert!(asks.any(|(name, value)| name == "scope" && value == "read"));
    }

    #[test]
    fn what_other_ways_in_say_isnt_mixed_with_the_sign_in() {
        let named = "Bearer resource_metadata=\"https://a.example/its\"";
        let other = "DPoP scope=\"another\"";
        for all in [[named, other], [other, named]] {
            assert_eq!(that_signs_in(&all), named);
        }
        let plain = "bearer scope=\"read\"";
        assert_eq!(that_signs_in(&[other, plain]), plain);
        let anothers = "DPoP resource_metadata=\"https://a.example/another\"";
        assert_eq!(that_signs_in(&[plain, anothers]), plain);
        assert_eq!(that_signs_in(&[plain, named]), named);
        let in_one = format!("{other}, {named}");
        assert_eq!(that_signs_in(&[other, &in_one]), named);
        assert_eq!(that_signs_in(&[other]), other);
        assert_eq!(that_signs_in(&[]), "");
    }

    #[tokio::test]
    async fn an_answer_has_to_name_its_issuer_exactly() {
        let sign_ins = Services::default();
        let quiet = serve(|_| {}).await;
        let named = json!({"authorization_response_iss_parameter_supported": true});
        let named = serve(|server| server.also_says = named).await;
        let finish = async |server: &Server, rest: &str| {
            let address = format!("{}/mcp", server.at);
            let (_, attempt) = sign_ins
                .begin_at(&address, None, REDIRECT.into())
                .await
                .unwrap();
            let back = format!("{REDIRECT}?state={}{rest}", attempt.state);
            let finished = sign_ins.finish(whose(), attempt, &back).await;
            finished.map(drop).map_err(|error| error.to_string())
        };
        let elsewhere = Err("that answer came from somewhere else. Start again".to_owned());
        for server in [&quiet, &named] {
            let right = format!("&iss={}/login", server.at);
            assert_eq!(finish(server, &format!("&code=c{right}")).await, Ok(()));
            assert_eq!(
                finish(server, &format!("&code=c{right}/")).await,
                elsewhere,
                "a slash makes it another issuer"
            );
        }
        assert_eq!(finish(&quiet, "&code=c").await, Ok(()));
        assert_eq!(finish(&named, "&code=c").await, elsewhere);
        assert_eq!(finish(&named, "&error=access_denied").await, elsewhere);
        assert_eq!(quiet.asked.lock().unwrap().len(), 2);
        assert_eq!(named.asked.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_server_that_isnt_safe_to_sign_in_to_is_refused() {
        let sign_ins = Services::default();
        let begin = async |address: String, redirect: &str| {
            let begun = sign_ins
                .begin(Place::Server(address), None, redirect.into())
                .await;
            begun.map(drop).map_err(|error| error.to_string())
        };
        let elsewhere = serve(|server| server.resource = "https://other.example/mcp".into()).await;
        let refused = begin(format!("{}/mcp", elsewhere.at), REDIRECT).await;
        assert_eq!(refused.unwrap_err(), "its sign-in is for another server");

        let old = serve(|server| server.pkce.clear()).await;
        let refused = begin(format!("{}/mcp", old.at), REDIRECT).await;
        assert!(refused.unwrap_err().contains("too old to be safe"));

        let renamed = serve(|server| server.issuer.push('/')).await;
        let refused = begin(format!("{}/mcp", renamed.at), REDIRECT).await;
        assert!(refused.unwrap_err().contains("goes by another name"));

        let closed = serve(|server| server.registers = false).await;
        let refused = begin(format!("{}/mcp", closed.at), REDIRECT).await;
        assert!(refused.unwrap_err().contains("Use a key instead"));

        let fine = serve(|_| {}).await;
        let refused = begin(format!("{}/mcp", fine.at), "https://evil.example/").await;
        assert!(refused.is_err());
        let refused = begin("http://mcp.example/mcp".into(), REDIRECT).await;
        assert!(refused.unwrap_err().contains("isn't encrypted"));
    }
}
