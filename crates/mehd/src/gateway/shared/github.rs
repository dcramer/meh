use crate::{
    gateway::shared::{
        signing_in::{comes_back_to_this_device, random},
        trouble::{Result, Trouble},
    },
    now_ms,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::api::{GitHub as Account, Hidden};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt::{self, Write},
    sync::{Arc, Mutex},
    time::Duration,
};

const NAME: &str = "GitHub";
const BUILT_IN: Option<&str> = option_env!("MEH_GITHUB_APP");
const SCOPE: &str = "repo workflow";
const MARGIN_MS: u64 = 20 * 60 * 1000;
const NAMED_AT_ONCE: usize = 100;
const NAMES_LAST: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    id: String,
    secret: String,
}

impl App {
    pub fn read(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace().map(str::to_owned);
        let (id, secret) = (words.next()?, words.next()?);
        words.next().is_none().then_some(Self { id, secret })
    }
}

#[derive(Clone)]
pub struct Places {
    pub site: String,
    pub api: String,
    pub app: Option<App>,
}

impl Places {
    pub fn usual() -> Self {
        let app = BUILT_IN.and_then(App::read);
        match std::env::var("MEH_GITHUB") {
            Ok(at) => Self {
                site: at.clone(),
                api: at,
                app,
            },
            Err(_) => Self {
                site: "https://github.com".into(),
                api: "https://api.github.com".into(),
                app,
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Session {
    pub who: String,
    access: String,
    refresh: Option<String>,
    ends_ms: Option<u64>,
    #[serde(default)]
    is_over: bool,
}

impl Session {
    pub fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub fn kept(&self) -> String {
        serde_json::to_string(self).expect("a session is always valid JSON")
    }

    pub fn access(&self) -> Option<Hidden> {
        let works = !self.is_over && self.ends_ms.is_none_or(|ends| ends > now_ms());
        works.then(|| Hidden(self.access.clone()))
    }

    pub fn renews_ms(&self, was_refused: bool) -> Option<u64> {
        let before_it_ends = self.ends_ms.map(|ends| ends.saturating_sub(MARGIN_MS));
        let at = if was_refused { Some(0) } else { before_it_ends };
        at.filter(|_| !self.is_over)
    }

    pub fn end(&mut self) {
        self.is_over = true;
    }

    pub fn end_soon(&mut self) {
        self.ends_ms = Some(now_ms() + 60_000);
    }

    pub fn account(&self) -> Account {
        Account {
            who: Some(self.who.clone()),
            is_over: self.is_over,
            cannot_sign_in: false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Attempt {
    state: String,
    verifier: String,
    redirect: String,
}

impl fmt::Debug for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a sign-in to GitHub")
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Granted {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Points {
    left: u64,
    of: u64,
    until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Usual,
    Slow,
    Stopped,
}

fn pace(points: Option<Points>, now_ms: u64) -> Pace {
    match points.filter(|points| points.until_ms > now_ms) {
        Some(Points { left: 0, .. }) => Pace::Stopped,
        Some(Points { left, of, .. }) if left * 5 < of => Pace::Slow,
        _ => Pace::Usual,
    }
}

fn points(headers: &HeaderMap, status: StatusCode, now_ms: u64) -> Option<Points> {
    let number = |name: &str| headers.get(name)?.to_str().ok()?.parse::<u64>().ok();
    let may_say_no = matches!(status.as_u16(), 200 | 403 | 429);
    if let Some(wait) = number("retry-after").filter(|_| may_say_no) {
        return Some(Points {
            left: 0,
            of: 1,
            until_ms: now_ms + wait * 1000,
        });
    }
    Some(Points {
        left: number("x-ratelimit-remaining")?,
        of: number("x-ratelimit-limit")?,
        until_ms: number("x-ratelimit-reset")? * 1000,
    })
}

#[derive(Clone)]
pub struct GitHub(Arc<Inner>);

struct Called {
    now: String,
    as_of_ms: u64,
}

struct Inner {
    http: reqwest::Client,
    git: reqwest::Client,
    renamed: Mutex<BTreeMap<String, Called>>,
    places: Places,
    token: Mutex<Option<Hidden>>,
    points: Mutex<Option<Points>>,
    page_points: Mutex<Option<Points>>,
}

pub fn refused(why: impl Into<String>) -> Trouble {
    Trouble::Refused(why.into())
}

fn couldnt(code: &str) -> Trouble {
    tracing::error!("error.type" = code, "GitHub refused a sign-in");
    refused("GitHub couldn't sign you in. Try again")
}

fn unreachable<E>(_: E) -> Trouble {
    Trouble::Unreachable(NAME)
}

impl GitHub {
    pub fn new(places: Places) -> Self {
        let http = meh_link::tls::internet()
            .timeout(Duration::from_secs(30))
            .user_agent("meh");
        let git = meh_link::tls::internet()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none());
        Self(Arc::new(Inner {
            git: git.build().expect("the client's settings are fixed"),
            renamed: Mutex::default(),
            http: http.build().expect("the client's settings are fixed"),
            places,
            token: Mutex::default(),
            points: Mutex::default(),
            page_points: Mutex::default(),
        }))
    }

    pub fn is_broken(&self) -> bool {
        self.0.token.is_poisoned()
            || self.0.points.is_poisoned()
            || self.0.page_points.is_poisoned()
            || self.0.renamed.is_poisoned()
    }

    pub fn git_client(&self) -> &reqwest::Client {
        &self.0.git
    }

    pub fn site(&self) -> &str {
        &self.0.places.site
    }

    pub fn now_called(&self, repository: &str) -> String {
        let renamed = self.0.renamed.lock().unwrap();
        let now = renamed
            .get(&repository.to_ascii_lowercase())
            .map(|called| called.now.clone());
        now.unwrap_or_else(|| repository.to_owned())
    }

    pub async fn learn_names(&self, repositories: &[String]) -> Result<()> {
        let oldest = now_ms().saturating_sub(NAMES_LAST.as_millis() as u64);
        let unsure: Vec<_> = {
            let renamed = self.0.renamed.lock().unwrap();
            let is_sure = |name: &&String| {
                let called = renamed.get(&name.to_ascii_lowercase());
                called.is_some_and(|called| called.as_of_ms > oldest)
            };
            repositories.iter().filter(|name| !is_sure(name)).collect()
        };
        for some in unsure.chunks(NAMED_AT_ONCE) {
            let mut query = "query {".to_owned();
            for (at, name) in some.iter().enumerate() {
                let (owner, name) = name.split_once('/').unwrap_or_default();
                let (owner, name) = (json!(owner), json!(name));
                let _ = write!(
                    query,
                    " r{at}: repository(owner: {owner}, name: {name}) {{ nameWithOwner }}"
                );
            }
            query.push('}');
            let (said, _) = self.ask(&query, json!({})).await?;
            for (at, before) in some.iter().enumerate() {
                let now = said[format!("r{at}")]["nameWithOwner"].as_str();
                self.is_now_called(before, now.unwrap_or(before));
            }
        }
        Ok(())
    }

    pub fn is_now_called(&self, before: &str, now: &str) {
        let mut renamed = self.0.renamed.lock().unwrap();
        let called = Called {
            now: now.to_owned(),
            as_of_ms: now_ms(),
        };
        renamed.insert(before.to_ascii_lowercase(), called);
    }

    fn app(&self) -> Result<&App> {
        let app = self.0.places.app.as_ref();
        app.ok_or_else(|| refused("this build of meh can't sign in to GitHub"))
    }

    pub fn can_sign_in(&self) -> bool {
        self.0.places.app.is_some()
    }

    pub fn account(&self, session: Option<&Session>) -> Account {
        let account = session.map(Session::account).unwrap_or_default();
        let cannot_sign_in = !self.can_sign_in();
        let is_lost = cannot_sign_in && session.is_some() && self.token().is_none();
        Account {
            cannot_sign_in,
            is_over: account.is_over || is_lost,
            ..account
        }
    }

    pub fn use_token(&self, token: Option<Hidden>) {
        *self.0.token.lock().unwrap() = token;
    }

    pub fn token(&self) -> Option<Hidden> {
        self.0.token.lock().unwrap().clone()
    }

    pub fn pace(&self) -> Pace {
        pace(*self.0.points.lock().unwrap(), now_ms())
    }

    pub fn paced_until_ms(&self) -> Option<u64> {
        let points = *self.0.points.lock().unwrap();
        points.map(|points| points.until_ms)
    }

    async fn send<T: serde::de::DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let request = request.header("accept", "application/json");
        let reply = request.send().await.map_err(unreachable)?;
        let bytes = reply.bytes().await.map_err(unreachable)?;
        serde_json::from_slice(&bytes).map_err(unreachable)
    }

    fn form(&self, path: &str, fields: &[(&str, &str)]) -> RequestBuilder {
        let mut all = url::form_urlencoded::Serializer::new(String::new());
        let body = all.extend_pairs(fields).finish();
        let post = self.0.http.post(format!("{}{path}", self.0.places.site));
        post.header("content-type", "application/x-www-form-urlencoded")
            .body(body)
    }

    pub fn begin(&self, redirect: String) -> Result<(String, Attempt)> {
        if !comes_back_to_this_device(&redirect) {
            return Err(refused("that isn't an address sign-in can come back to"));
        }
        let app = self.app()?;
        let attempt = Attempt {
            state: random(),
            verifier: random(),
            redirect,
        };
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&attempt.verifier));
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.extend_pairs([
            ("client_id", &*app.id),
            ("redirect_uri", &attempt.redirect),
            ("scope", SCOPE),
            ("state", &attempt.state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        let (site, query) = (&self.0.places.site, query.finish());
        Ok((format!("{site}/login/oauth/authorize?{query}"), attempt))
    }

    pub async fn finish(&self, attempt: Attempt, back: &str) -> Result<Session> {
        let back = url::Url::parse(back).map_err(|_| {
            refused("that isn't the address GitHub sent you back to. Copy all of it")
        })?;
        let said: BTreeMap<_, _> = back.query_pairs().collect();
        let get = |name: &str| said.get(name).map(AsRef::<str>::as_ref);
        if get("state") != Some(&attempt.state) {
            return Err(refused(
                "that answer belongs to another sign-in. Start again",
            ));
        }
        match get("error") {
            Some("access_denied") => return Err(refused("you said no to GitHub's question")),
            Some(code) => return Err(couldnt(code)),
            None => {}
        }
        let code = get("code").ok_or_else(|| refused("GitHub's answer had no code in it"))?;
        let app = self.app()?;
        let fields = [
            ("client_id", &*app.id),
            ("client_secret", &app.secret),
            ("code", code),
            ("redirect_uri", &attempt.redirect),
            ("code_verifier", &attempt.verifier),
        ];
        let asked = self.form("/login/oauth/access_token", &fields);
        let granted: Granted = self.send(asked).await?;
        match granted.error.as_deref() {
            None => {}
            Some("bad_verification_code") => {
                return Err(refused("that sign-in took too long. Start again"));
            }
            Some(code) => return Err(couldnt(code)),
        }
        let mut session = session(granted, None)?;
        session.who = self.who(&session.access).await?;
        Ok(session)
    }

    pub async fn renew(&self, old: &mut Session) -> Result<()> {
        let refresh = old.refresh.clone().ok_or(Trouble::SignedOut(NAME))?;
        let app = self.app()?;
        let fields = [
            ("client_id", &*app.id),
            ("client_secret", &app.secret),
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
        ];
        let asked = self.form("/login/oauth/access_token", &fields);
        let granted: Granted = self.send(asked).await?;
        match granted.error.as_deref() {
            None => {
                let who = old.who.clone();
                *old = Session {
                    who,
                    ..session(granted, Some(refresh))?
                };
                Ok(())
            }
            Some("bad_refresh_token" | "incorrect_client_credentials") => {
                Err(Trouble::SignedOut(NAME))
            }
            Some(_) => Err(Trouble::Unreachable(NAME)),
        }
    }

    pub async fn revoke(&self, session: &Session) -> Result<()> {
        let app = self.app()?;
        let path = format!("{}/applications/{}/grant", self.0.places.api, app.id);
        let ask = self.0.http.delete(path);
        let ask = ask
            .basic_auth(&app.id, Some(&app.secret))
            .header("content-type", "application/json")
            .body(json!({"access_token": session.access}).to_string());
        let reply = ask.send().await.map_err(unreachable)?;
        match reply.status().is_success() {
            true => Ok(()),
            false => Err(refused("GitHub didn't end the sign-in")),
        }
    }

    pub fn rest(&self, method: Method, path: &str) -> RequestBuilder {
        let ask = self
            .0
            .http
            .request(method, format!("{}{path}", self.0.places.api));
        match self.token() {
            Some(token) => ask.bearer_auth(token.0),
            None => ask,
        }
    }

    pub async fn answered(&self, ask: RequestBuilder) -> Result<Response> {
        let is_signed_in = self.token().is_some();
        let is_stopped = || {
            let points = *self.0.page_points.lock().unwrap();
            is_signed_in && pace(points, now_ms()) == Pace::Stopped
        };
        if is_stopped() {
            return Err(Trouble::Limited(NAME));
        }
        let reply = ask.send().await.map_err(unreachable)?;
        let status = reply.status();
        if is_signed_in && let Some(points) = points(reply.headers(), status, now_ms()) {
            *self.0.page_points.lock().unwrap() = Some(points);
        }
        match status.as_u16() {
            200 => Ok(reply),
            401 if is_signed_in => {
                self.use_token(None);
                Err(Trouble::SignedOut(NAME))
            }
            403 | 429 if !is_signed_in || is_stopped() => Err(Trouble::Limited(NAME)),
            400..500 if !is_signed_in => Err(refused(
                "GitHub can't find that. If it's private, sign in to GitHub under Settings > Connectors",
            )),
            400..500 => Err(refused(
                "GitHub can't find that, or your account can't see it",
            )),
            _ => Err(Trouble::Unreachable(NAME)),
        }
    }

    async fn who(&self, token: &str) -> Result<String> {
        let ask = self.0.http.get(format!("{}/user", self.0.places.api));
        let said: Value = self.send(ask.bearer_auth(token)).await?;
        let who = said["login"].as_str().map(str::to_owned);
        who.ok_or_else(|| refused("GitHub couldn't sign you in. Try again"))
    }

    pub async fn ask(&self, query: &str, variables: Value) -> Result<(Value, Vec<Value>)> {
        let token = self.token().ok_or(Trouble::SignedOut(NAME))?;
        if self.pace() == Pace::Stopped {
            return Err(Trouble::Limited(NAME));
        }
        let post = self.0.http.post(format!("{}/graphql", self.0.places.api));
        let post = post
            .bearer_auth(&token.0)
            .header("content-type", "application/json")
            .body(json!({"query": query, "variables": variables}).to_string());
        let reply = post.send().await.map_err(unreachable)?;
        let status = reply.status();
        if let Some(points) = points(reply.headers(), status, now_ms()) {
            *self.0.points.lock().unwrap() = Some(points);
        }
        match status.as_u16() {
            200 => {}
            401 => {
                self.use_token(None);
                return Err(Trouble::SignedOut(NAME));
            }
            403 | 429 if self.pace() == Pace::Stopped => return Err(Trouble::Limited(NAME)),
            _ => return Err(Trouble::Unreachable(NAME)),
        }
        let bytes = reply.bytes().await.map_err(unreachable)?;
        let mut said: Value = serde_json::from_slice(&bytes).map_err(unreachable)?;
        let errors = said["errors"].as_array().cloned().unwrap_or_default();
        if errors.iter().any(|error| error["type"] == "RATE_LIMITED") {
            return Err(Trouble::Limited(NAME));
        }
        Ok((said["data"].take(), errors))
    }
}

fn session(granted: Granted, before: Option<String>) -> Result<Session> {
    let access = granted.access_token.ok_or(Trouble::Unreachable(NAME))?;
    Ok(Session {
        who: String::new(),
        access,
        refresh: granted.refresh_token.or(before),
        ends_ms: granted.expires_in.map(|seconds| now_ms() + seconds * 1000),
        is_over: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_an_id_and_its_secret() {
        assert_eq!(BUILT_IN.and_then(App::read), None, "tests have none");
        let app = App::read(" one its-secret\n").unwrap();
        assert_eq!((&*app.id, &*app.secret), ("one", "its-secret"));
        for wrong in ["", " ", "none", "one its secret"] {
            assert_eq!(App::read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn it_slows_down_before_points_run_out() {
        let reply = |pairs: &[(&'static str, &str)]| {
            let each = pairs.iter();
            let each =
                each.map(|(name, value)| ((*name).try_into().unwrap(), value.parse().unwrap()));
            each.collect::<HeaderMap>()
        };
        let left = |left: &str| {
            reply(&[
                ("x-ratelimit-remaining", left),
                ("x-ratelimit-limit", "5000"),
                ("x-ratelimit-reset", "100"),
            ])
        };
        let at = |headers: &HeaderMap, status: u16, now| {
            let status = StatusCode::from_u16(status).unwrap();
            pace(points(headers, status, 0), now)
        };
        assert_eq!(at(&left("4000"), 200, 0), Pace::Usual);
        assert_eq!(at(&left("999"), 200, 0), Pace::Slow);
        assert_eq!(at(&left("0"), 200, 99_999), Pace::Stopped);
        assert_eq!(at(&left("0"), 200, 100_000), Pace::Usual, "they're back");
        let told_to_wait = reply(&[("retry-after", "60"), ("x-ratelimit-remaining", "4000")]);
        assert_eq!(at(&told_to_wait, 403, 59_999), Pace::Stopped);
        assert_eq!(at(&told_to_wait, 403, 60_000), Pace::Usual);
        assert_eq!(at(&told_to_wait, 200, 59_999), Pace::Stopped);
        assert_eq!(at(&HeaderMap::new(), 200, 0), Pace::Usual);
    }
}
