use crate::{
    gateway::shared::trouble::{Result, Trouble},
    now_ms,
};
use meh_link::{
    api::Hidden,
    shared::{GITHUB, GITHUB_IS_OFF, Whose},
};
use meh_proto::extension::ExtensionId;
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::HeaderMap};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

const NAME: &str = "GitHub";
const SIGNED_OUT: Trouble = Trouble::SignedOut(NAME);
const NAMED_AT_ONCE: usize = 100;
const MOST_OF_RELEASES: usize = 8 * 1024 * 1024;
const NAMES_LAST: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
pub struct Places {
    pub site: String,
    pub api: String,
}

impl Places {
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
    http: reqwest::Client,
    git: reqwest::Client,
    renamed: Mutex<BTreeMap<String, Called>>,
    places: Places,
    token: Mutex<Result<Hidden>>,
    points: Mutex<Option<Points>>,
    page_points: Mutex<Option<Points>>,
}

pub fn whose() -> Whose {
    let id = GITHUB.parse::<ExtensionId>();
    id.expect("it's the ID of what ships").into()
}

pub fn is_off() -> Trouble {
    refused(GITHUB_IS_OFF)
}

pub fn refused(why: impl Into<String>) -> Trouble {
    Trouble::Refused(why.into())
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
            token: Mutex::new(Err(SIGNED_OUT)),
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

    fn is_turned_away(&self, with: Option<&Hidden>) -> Trouble {
        let mut token = self.0.token.lock().unwrap();
        if token.as_ref().ok() == with {
            *token = Err(SIGNED_OUT);
        }
        SIGNED_OUT
    }

    pub fn use_token(&self, token: Result<Hidden>) {
        *self.0.token.lock().unwrap() = token;
    }

    pub fn token(&self) -> Result<Hidden> {
        self.0.token.lock().unwrap().clone()
    }

    pub fn is_signed_in(&self) -> bool {
        self.token().is_ok()
    }

    pub fn why_not(&self) -> Trouble {
        self.token().err().unwrap_or(SIGNED_OUT)
    }

    pub fn pace(&self) -> Pace {
        pace(*self.0.points.lock().unwrap(), now_ms())
    }

    pub fn paced_until_ms(&self) -> Option<u64> {
        let points = *self.0.points.lock().unwrap();
        points.map(|points| points.until_ms)
    }

    pub fn rest(&self, method: Method, path: &str) -> RequestBuilder {
        let ask = self
            .0
            .http
            .request(method, format!("{}{path}", self.0.places.api));
        match self.token() {
            Ok(token) => ask.bearer_auth(token.0),
            Err(_) => ask,
        }
    }

    pub async fn releases(&self, repository: &str) -> Result<Vec<Value>> {
        let api = &self.0.places.api;
        let url = format!("{api}/repos/{repository}/releases?per_page=30");
        let as_nobody = self.0.http.get(url).send().await;
        let mut reply = as_nobody.map_err(unreachable)?;
        match reply.status().as_u16() {
            200 => {}
            403 | 429 => return Err(Trouble::Limited(NAME)),
            404 => return Err(refused(format!("GitHub can't find {repository}"))),
            _ => return Err(Trouble::Unreachable(NAME)),
        }
        let mut all = vec![];
        while let Some(more) = reply.chunk().await.map_err(unreachable)? {
            all.extend_from_slice(&more);
            if all.len() > MOST_OF_RELEASES {
                return Err(refused(format!("{repository} has too much to read")));
            }
        }
        serde_json::from_slice(&all).map_err(unreachable)
    }

    pub async fn answered(&self, ask: RequestBuilder) -> Result<Response> {
        let token = self.token();
        let is_signed_in = token.is_ok();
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
            401 if is_signed_in => Err(self.is_turned_away(token.as_ref().ok())),
            403 | 429 if !is_signed_in || is_stopped() => Err(Trouble::Limited(NAME)),
            400..500 if let Err(why) = token => Err(refused(format!(
                "GitHub can't find that, or it's private. {why}"
            ))),
            400..500 => Err(refused(
                "GitHub can't find that, or your account can't see it",
            )),
            _ => Err(Trouble::Unreachable(NAME)),
        }
    }

    pub async fn ask(&self, query: &str, variables: Value) -> Result<(Value, Vec<Value>)> {
        let token = self.token()?;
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
            401 => return Err(self.is_turned_away(Some(&token))),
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

#[cfg(test)]
mod tests {
    use super::*;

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
