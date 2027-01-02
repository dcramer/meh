mod clones;
mod identity;
mod remote_head;
mod visits;

pub use clones::{CloneError, Clones, Contents, EntryKind, RepositoryClone, TreeEntry};
pub use identity::{KnownRepository, LookError, github_id, sources};
pub use visits::{Visit, Visited};

use crate::{
    now_ms,
    shared::{
        error::{Error, Result},
        repositories::Looks,
    },
};
use meh_daemon_common::{
    git_credentials::CredentialHelper,
    secrets::{Hears, heard},
};
use meh_link::{
    api::Hidden,
    release::downloads,
    scoped_http::{RedirectPolicy, ScopedHttpClient},
    shared::{GITHUB, GITHUB_IS_OFF, ToolOwner},
};
use meh_proto::extension::ExtensionId;
use reqwest::{RequestBuilder, Response, StatusCode, header::HeaderMap};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fmt::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use url::Url;
use visits::Visits;

const NAME: &str = "GitHub";
const SIGNED_OUT: Error = Error::SignedOut(NAME);
const NAMED_AT_ONCE: usize = 100;
const MOST_OF_RELEASES: usize = 8 * 1024 * 1024;
const NAMES_LAST: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
pub struct Places {
    pub site: String,
    pub api: String,
}

impl Places {
    pub fn is_pretend() -> bool {
        std::env::var_os("MEH_GITHUB").is_some()
    }

    pub fn usual() -> Self {
        match std::env::var("MEH_GITHUB") {
            Ok(at) => Self {
                site: at.clone(),
                api: at,
            },
            Err(_) => Self {
                site: "https://github.com".into(),
                api: "https://api.github.com".into(),
            },
        }
    }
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
    http: ScopedHttpClient,
    git: ScopedHttpClient,
    renamed: Mutex<BTreeMap<String, Called>>,
    places: Places,
    clones: Clones,
    visits: Visits,
    token: Mutex<Result<Hidden>>,
    points: Mutex<Option<Points>>,
    page_points: Mutex<Option<Points>>,
    anonymous_points: Mutex<Option<Points>>,
    credential_helper: OnceLock<CredentialHelper>,
    looks: Looks,
    hears: OnceLock<Hears>,
    turns_away: AtomicBool,
}

pub struct Asks {
    ask: RequestBuilder,
    token: Result<Hidden>,
}

impl Asks {
    pub fn header(self, name: &str, value: &str) -> Self {
        let ask = self.ask.header(name, value);
        Self { ask, ..self }
    }

    pub fn timeout(self, limit: Duration) -> Self {
        let ask = self.ask.timeout(limit);
        Self { ask, ..self }
    }
}

pub fn whose() -> ToolOwner {
    let id = GITHUB.parse::<ExtensionId>();
    id.expect("it's the ID of what ships").into()
}

pub fn is_off() -> Error {
    refused(GITHUB_IS_OFF)
}

pub fn refused(why: impl Into<String>) -> Error {
    Error::Refused(why.into())
}

fn unreachable<E>(_: E) -> Error {
    Error::Unreachable(NAME)
}

impl GitHub {
    pub fn new(places: Places, clones: PathBuf) -> Self {
        let http = downloads(&places.api)
            .timeout(Duration::from_secs(30))
            .user_agent("meh");
        let http = ScopedHttpClient::made(http, RedirectPolicy::AnywhereWithoutTheKey);
        let git = meh_link::tls::internet()
            .connect_timeout(Duration::from_secs(10))
            .tcp_keepalive(Duration::from_secs(15));
        let git = ScopedHttpClient::made(git, RedirectPolicy::Never);
        Self(Arc::new(Inner {
            git: git.expect("the client's settings are fixed"),
            renamed: Mutex::default(),
            http: http.expect("the client's settings are fixed"),
            places,
            visits: Visits::new(
                clones.with_file_name(crate::base::GatewayStorage::VISITED_REPOSITORIES),
            ),
            clones: Clones::new(clones),
            token: Mutex::new(Err(SIGNED_OUT)),
            points: Mutex::default(),
            page_points: Mutex::default(),
            anonymous_points: Mutex::default(),
            credential_helper: OnceLock::new(),
            looks: Looks::default(),
            hears: OnceLock::new(),
            turns_away: AtomicBool::default(),
        }))
    }

    pub fn is_broken(&self) -> bool {
        self.0.token.is_poisoned()
            || self.0.points.is_poisoned()
            || self.0.page_points.is_poisoned()
            || self.0.anonymous_points.is_poisoned()
            || self.0.looks.is_broken()
            || self.0.renamed.is_poisoned()
    }

    pub fn use_credential_helper(&self, helper: CredentialHelper) {
        let _ = self.0.credential_helper.set(helper);
    }

    pub fn looks(&self) -> &Looks {
        &self.0.looks
    }

    pub fn git_sender(&self) -> &ScopedHttpClient {
        &self.0.git
    }

    pub fn clones(&self) -> &Clones {
        &self.0.clones
    }

    fn visits(&self) -> &Visits {
        &self.0.visits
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

    pub fn is_heard_by(&self, hears: Hears) {
        let _ = self.0.hears.set(hears);
    }

    pub fn answered_with(&self, token: &Hidden, status: StatusCode) {
        let is_let_in = status.is_success();
        if !is_let_in && status != StatusCode::UNAUTHORIZED {
            return;
        }
        if self.token().as_ref() == Ok(token) {
            self.0.turns_away.store(!is_let_in, Ordering::Relaxed);
        }
        if let Some(hears) = self.0.hears.get() {
            hears(heard(&token.0, is_let_in));
        }
    }

    pub fn use_token(&self, token: Result<Hidden>) {
        let mut now = self.0.token.lock().unwrap();
        if *now != token {
            self.0.turns_away.store(false, Ordering::Relaxed);
        }
        *now = token;
    }

    pub fn token(&self) -> Result<Hidden> {
        self.0.token.lock().unwrap().clone()
    }

    pub fn is_signed_in(&self) -> bool {
        self.token().is_ok()
    }

    pub fn why_not(&self) -> Error {
        self.token().err().unwrap_or(SIGNED_OUT)
    }

    fn turns_us_away(&self) -> bool {
        self.0.turns_away.load(Ordering::Relaxed)
    }

    pub fn pace(&self) -> Pace {
        match pace(*self.0.points.lock().unwrap(), now_ms()) {
            Pace::Usual if self.turns_us_away() => Pace::Slow,
            pace => pace,
        }
    }

    pub fn paced_until_ms(&self) -> Option<u64> {
        let points = *self.0.points.lock().unwrap();
        if self.turns_us_away() && pace(points, now_ms()) == Pace::Usual {
            return Some(u64::MAX);
        }
        points.map(|points| points.until_ms)
    }

    pub fn rest(&self, path: &str) -> Asks {
        let token = self.token();
        self.rest_with(path, token)
    }

    pub fn rest_anonymously(&self, path: &str) -> Asks {
        self.rest_with(path, Err(SIGNED_OUT))
    }

    fn rest_with(&self, path: &str, token: Result<Hidden>) -> Asks {
        let its = &self.0;
        let ask = its.http.client().get(format!("{}{path}", its.places.api));
        Asks { ask, token }
    }

    fn points_of(&self, is_signed_in: bool) -> &Mutex<Option<Points>> {
        match is_signed_in {
            true => &self.0.page_points,
            false => &self.0.anonymous_points,
        }
    }

    fn limited_until(&self, is_signed_in: bool) -> Option<u64> {
        let points = *self.points_of(is_signed_in).lock().unwrap();
        let is_stopped = pace(points, now_ms()) == Pace::Stopped;
        points.filter(|_| is_stopped).map(|points| points.until_ms)
    }

    fn limited(&self, is_signed_in: bool) -> Error {
        match (is_signed_in, self.limited_until(is_signed_in)) {
            (false, until_ms) if !self.is_signed_in() => Error::LimitedAnonymously(until_ms),
            (_, None) => Error::Limited(NAME),
            (_, Some(until_ms)) => Error::LimitedUntil(NAME, until_ms),
        }
    }

    async fn sends(&self, ask: RequestBuilder, token: &Hidden) -> Result<Response> {
        let api = Url::parse(&self.0.places.api).map_err(unreachable)?;
        let keyed = self.0.http.with_bearer(&api, &token.0);
        let keyed = keyed.map_err(unreachable)?;
        keyed.sends(ask).await.map_err(unreachable)
    }

    pub async fn releases(&self, repository: &str) -> Result<Vec<Value>> {
        let ask = self.rest_anonymously(&format!("/repos/{repository}/releases?per_page=30"));
        let mut reply = self.answered(ask).await.map_err(|why| match why {
            Error::NotFound(_) => refused(format!("GitHub can't find {repository}")),
            Error::LimitedAnonymously(Some(until_ms)) => Error::LimitedUntil(NAME, until_ms),
            Error::LimitedAnonymously(None) => Error::Limited(NAME),
            why => why,
        })?;
        let mut all = vec![];
        while let Some(more) = reply.chunk().await.map_err(unreachable)? {
            all.extend_from_slice(&more);
            if all.len() > MOST_OF_RELEASES {
                return Err(refused(format!(
                    "the response for {repository} is too large"
                )));
            }
        }
        serde_json::from_slice(&all).map_err(unreachable)
    }

    pub async fn answered(&self, Asks { ask, token }: Asks) -> Result<Response> {
        let is_signed_in = token.is_ok();
        if self.limited_until(is_signed_in).is_some() {
            return Err(self.limited(is_signed_in));
        }
        let reply = match &token {
            Ok(token) => self.sends(ask, token).await?,
            Err(_) => ask.send().await.map_err(unreachable)?,
        };
        let status = reply.status();
        if let Some(points) = points(reply.headers(), status, now_ms()) {
            *self.points_of(is_signed_in).lock().unwrap() = Some(points);
        }
        if let Ok(token) = &token {
            self.answered_with(token, status);
        }
        match status.as_u16() {
            200 => Ok(reply),
            401 if is_signed_in => Err(SIGNED_OUT),
            403 if !is_signed_in || self.limited_until(true).is_some() => {
                Err(self.limited(is_signed_in))
            }
            429 => Err(self.limited(is_signed_in)),
            status @ 400..500 => {
                let why = match token {
                    Err(why) => format!("GitHub can't find that, or it's private. {why}"),
                    Ok(_) => "GitHub can't find that, or your account can't see it".to_owned(),
                };
                Err(match status {
                    404 | 410 | 422 => Error::NotFound(why),
                    _ => refused(why),
                })
            }
            _ => Err(Error::Unreachable(NAME)),
        }
    }

    pub async fn ask(&self, query: &str, variables: Value) -> Result<(Value, Vec<Value>)> {
        let token = self.token()?;
        if self.pace() == Pace::Stopped {
            return Err(Error::Limited(NAME));
        }
        let post = self
            .0
            .http
            .client()
            .post(format!("{}/graphql", self.0.places.api));
        let post = post
            .header("content-type", "application/json")
            .body(json!({"query": query, "variables": variables}).to_string());
        let reply = self.sends(post, &token).await?;
        let status = reply.status();
        if let Some(points) = points(reply.headers(), status, now_ms()) {
            *self.0.points.lock().unwrap() = Some(points);
        }
        self.answered_with(&token, status);
        match status.as_u16() {
            200 => {}
            401 => return Err(SIGNED_OUT),
            403 | 429 if self.pace() == Pace::Stopped => {
                return Err(Error::Limited(NAME));
            }
            _ => return Err(Error::Unreachable(NAME)),
        }
        let bytes = reply.bytes().await.map_err(unreachable)?;
        let mut said: Value = serde_json::from_slice(&bytes).map_err(unreachable)?;
        let errors = said["errors"].as_array().cloned().unwrap_or_default();
        if errors.iter().any(|error| error["type"] == "RATE_LIMITED") {
            return Err(Error::Limited(NAME));
        }
        Ok((said["data"].take(), errors))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, http::HeaderMap as Headers};
    use meh_daemon_common::secrets::mark_of;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn a_refused_token_is_told_about_and_goes_on_being_used_more_slowly() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let lets_in = Arc::new(AtomicBool::new(false));
        let answers = lets_in.clone();
        let router = Router::new().fallback(async move |headers: Headers| {
            assert_eq!(headers["authorization"], "Bearer gho-1");
            match answers.load(Ordering::Relaxed) {
                true => (StatusCode::OK, "{}"),
                false => (StatusCode::UNAUTHORIZED, ""),
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let site = at.clone();
        let github = GitHub::new(Places { site, api: at }, "/dev/null".into());
        let told = Arc::new(Mutex::new(vec![]));
        let hears = told.clone();
        github.is_heard_by(Arc::new(move |said| {
            hears.lock().unwrap().push((said.mark, said.is_let_in))
        }));
        github.use_token(Ok(Hidden("gho-1".into())));
        for is_let_in in [false, true] {
            lets_in.store(is_let_in, Ordering::Relaxed);
            let asked = github.ask("query { a }", json!({})).await;
            let read = github.answered(github.rest("/a")).await;
            assert_eq!((asked.is_ok(), read.is_ok()), (is_let_in, is_let_in));
            let said = (mark_of("gho-1"), is_let_in);
            assert_eq!(
                std::mem::take(&mut *told.lock().unwrap()),
                [said.clone(), said]
            );
            assert!(github.is_signed_in());
            let pace = if is_let_in { Pace::Usual } else { Pace::Slow };
            assert_eq!(github.pace(), pace);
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
