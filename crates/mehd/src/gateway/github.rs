use super::{
    kept::{Result, Source, Trouble},
    sign_in::{comes_back_to_this_device, random},
};
use crate::now_ms;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::{
    api::{GitHub as Account, Hidden},
    build::hex,
};
use meh_proto::{
    event::PrState,
    pr::{
        Check, CheckState, Comment, MergeMethod, Mergeable, NewPr, PrChange, PrDetail, PrId,
        Review, Size, Verdict,
    },
};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::HeaderMap};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

const NAME: &str = "GitHub";
const BUILT_IN: Option<&str> = option_env!("MEH_GITHUB_APP");
const SCOPE: &str = "repo workflow";
const MARGIN_MS: u64 = 20 * 60 * 1000;
const PEEKED_AT_ONCE: usize = 100;
const READ_AT_ONCE: usize = 20;
const PAGES: usize = 20;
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

    pub fn needs_renewing(&self, was_refused: bool) -> bool {
        let ends_soon = self.ends_ms.is_some_and(|ends| ends < now_ms() + MARGIN_MS);
        !self.is_over && (ends_soon || was_refused)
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

pub struct Attempt {
    state: String,
    verifier: String,
    redirect: String,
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
    let is_refused = matches!(status.as_u16(), 403 | 429);
    if let Some(wait) = number("retry-after").filter(|_| is_refused) {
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

fn refused(why: impl Into<String>) -> Trouble {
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
        let now = renamed.get(repository).map(|called| called.now.clone());
        now.unwrap_or_else(|| repository.to_owned())
    }

    pub async fn learn_names(&self, repositories: &[String]) -> Result<()> {
        let oldest = now_ms().saturating_sub(NAMES_LAST.as_millis() as u64);
        let unsure: Vec<_> = {
            let renamed = self.0.renamed.lock().unwrap();
            let is_sure = |name: &&String| {
                let called = renamed.get(*name);
                called.is_some_and(|called| called.as_of_ms > oldest)
            };
            repositories.iter().filter(|name| !is_sure(name)).collect()
        };
        for some in unsure.chunks(PEEKED_AT_ONCE) {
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
        renamed.insert(before.to_owned(), called);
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

    pub(super) async fn page(&self, method: Method, path: &str) -> Result<Response> {
        self.token().ok_or(Trouble::SignedOut(NAME))?;
        let ask = self.rest(method, path);
        self.answered(ask.header("accept", "application/vnd.github+json"))
            .await
    }

    pub(super) fn rest(&self, method: Method, path: &str) -> RequestBuilder {
        let ask = self
            .0
            .http
            .request(method, format!("{}{path}", self.0.places.api));
        match self.token() {
            Some(token) => ask.bearer_auth(token.0),
            None => ask,
        }
    }

    pub(super) async fn answered(&self, ask: RequestBuilder) -> Result<Response> {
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

    pub(super) async fn ask(&self, query: &str, variables: Value) -> Result<(Value, Vec<Value>)> {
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

    async fn tell(&self, mutation: &str, input: Value) -> Result<Value> {
        let kind = format!("{}{}Input", mutation[..1].to_uppercase(), &mutation[1..]);
        let result = match mutation {
            "createPullRequest" => "pullRequest { number }",
            _ => "clientMutationId",
        };
        let query =
            format!("mutation($input: {kind}!) {{ {mutation}(input: $input) {{ {result} }} }}");
        let (mut said, errors) = self.ask(&query, json!({"input": input})).await?;
        match errors.first() {
            Some(error) => Err(refused(text(&error["message"]))),
            None => Ok(said[mutation].take()),
        }
    }

    pub async fn open(&self, new: &NewPr) -> Result<PrId> {
        let bad = |_| refused("that repository isn't on GitHub");
        let (into, from) = (
            PrId::new(&new.repository, 1).map_err(bad)?,
            PrId::new(&new.from, 1).map_err(bad)?,
        );
        let query =
            "query($owner: String!, $name: String!, $fromOwner: String!, $fromName: String!) {
            into: repository(owner: $owner, name: $name) { id defaultBranchRef { name } }
            from: repository(owner: $fromOwner, name: $fromName) { id parent { id } } }";
        let variables = json!({
            "owner": into.owner(), "name": into.repository(),
            "fromOwner": from.owner(), "fromName": from.repository(),
        });
        let (said, errors) = self.ask(query, variables).await?;
        if let Some(error) = errors.first() {
            return Err(refused(text(&error["message"])));
        }
        let from = &said["from"];
        if ![&from["id"], &from["parent"]["id"]].contains(&&said["into"]["id"]) {
            let (from, into) = (&new.from, &new.repository);
            return Err(refused(format!("{from} isn't a fork of {into}")));
        }
        let input = json!({
            "repositoryId": said["into"]["id"],
            "headRepositoryId": said["from"]["id"],
            "baseRefName": said["into"]["defaultBranchRef"]["name"],
            "headRefName": new.branch,
            "title": new.title,
            "body": new.body,
            "draft": new.draft,
        });
        let opened = self.tell("createPullRequest", input).await?;
        let number = opened["pullRequest"]["number"].as_u64();
        let id = number.and_then(|number| PrId::new(&new.repository, number).ok());
        id.ok_or_else(|| refused("GitHub didn't say which pull request it opened"))
    }

    pub async fn change(&self, pr: &PrDetail, change: &PrChange) -> Result<()> {
        let id = &pr.node;
        let (mutation, input) = match change {
            PrChange::Ready => (
                "markPullRequestReadyForReview",
                json!({"pullRequestId": id}),
            ),
            PrChange::Approve => (
                "addPullRequestReview",
                json!({"pullRequestId": id, "event": "APPROVE"}),
            ),
            PrChange::Comment { text } => ("addComment", json!({"subjectId": id, "body": text})),
            PrChange::Merge => {
                let how = match pr.merges_by {
                    MergeMethod::Merge => "MERGE",
                    MergeMethod::Squash => "SQUASH",
                    MergeMethod::Rebase => "REBASE",
                };
                let input = json!({
                    "pullRequestId": id, "mergeMethod": how, "expectedHeadOid": pr.head,
                });
                ("mergePullRequest", input)
            }
        };
        self.tell(mutation, input).await.map(drop)
    }

    async fn of_each(&self, each: &[(&PrId, &str)]) -> Result<BTreeMap<PrId, Result<Value>>> {
        let mut query = "query {".to_owned();
        for (at, (id, fields)) in each.iter().enumerate() {
            let (owner, name) = (json!(id.owner()), json!(id.repository()));
            let number = id.number();
            let _ = write!(
                query,
                " p{at}: repository(owner: {owner}, name: {name}) {{ viewerDefaultMergeMethod
                pullRequest(number: {number}) {{ number {fields} }} }}"
            );
        }
        query.push('}');
        let (mut said, errors) = self.ask(&query, json!({})).await?;
        let found = each.iter().enumerate().map(|(at, (id, _))| {
            let name = format!("p{at}");
            let why = errors
                .iter()
                .find(|error| error["path"][0] == name.as_str());
            let mut repository = said[&name].take();
            let merges = repository["viewerDefaultMergeMethod"].take();
            let mut pr = repository["pullRequest"].take();
            let found = if pr.is_object() {
                pr["merges"] = merges;
                Ok(pr)
            } else {
                Err(refused(why.map_or_else(
                    || format!("GitHub can't find {id}"),
                    |why| text(&why["message"]),
                )))
            };
            ((*id).clone(), found)
        });
        Ok(found.collect())
    }

    async fn read_some(&self, ids: &[PrId]) -> Result<BTreeMap<PrId, Result<PrDetail>>> {
        let fields = format!("{FIELDS} {}", checks(None));
        let all: Vec<_> = ids.iter().map(|id| (id, fields.as_str())).collect();
        let found = self.of_each(&all).await?;
        let mut every: BTreeMap<&PrId, Vec<Value>> = BTreeMap::new();
        let mut page = found.clone();
        for _ in 0..PAGES {
            let mut more = vec![];
            for id in ids {
                let Some(Ok(pr)) = page.get(id) else {
                    continue;
                };
                let contexts = contexts(pr);
                let so_far = every.entry(id).or_default();
                so_far.extend(nodes(contexts).cloned());
                let info = &contexts["pageInfo"];
                if let (true, Some(end)) = (info["hasNextPage"] == true, info["endCursor"].as_str())
                {
                    more.push((id, checks(Some(end))));
                }
            }
            if more.is_empty() {
                break;
            }
            let more: Vec<_> = more.iter().map(|(id, fields)| (*id, &**fields)).collect();
            page = self.of_each(&more).await?;
        }
        let read = found.iter().map(|(id, pr)| {
            let checks = every.remove(id).unwrap_or_default();
            let odd = || refused(format!("GitHub said something odd about {id}"));
            let pr = pr.as_ref().map_err(Clone::clone);
            (
                id.clone(),
                pr.and_then(|pr| parse(pr, &checks).ok_or_else(odd)),
            )
        });
        Ok(read.collect())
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

impl Source for GitHub {
    type Key = PrId;
    type Value = PrDetail;

    async fn peek(&self, ids: &[PrId]) -> Result<BTreeMap<PrId, Result<String>>> {
        let mut found = BTreeMap::new();
        for some in ids.chunks(PEEKED_AT_ONCE) {
            let each: Vec<_> = some.iter().map(|id| (id, PEEKED)).collect();
            let some = self.of_each(&each).await?;
            let mark = |pr: Value| hex(Sha256::new_with_prefix(pr.to_string()));
            found.extend(some.into_iter().map(|(id, pr)| (id, pr.map(mark))));
        }
        Ok(found)
    }

    async fn read(&self, ids: &[PrId]) -> Result<BTreeMap<PrId, Result<PrDetail>>> {
        let mut found = BTreeMap::new();
        for some in ids.chunks(READ_AT_ONCE) {
            found.extend(self.read_some(some).await?);
        }
        Ok(found)
    }
}

const PEEKED: &str = "updatedAt title isDraft state headRefOid headRepository { nameWithOwner } mergeable mergeStateStatus
    reviewDecision additions deletions
    comments { totalCount } reviews { totalCount } reviewThreads { totalCount }
    commits(last: 1) { nodes { commit { statusCheckRollup { state contexts { totalCount
        checkRunCountsByState { state count } statusContextCountsByState { state count } } } } } }";

const FIELDS: &str = "id url title isDraft state headRefName headRefOid mergeable mergeStateStatus
    headRepository { nameWithOwner }
    reviewDecision viewerDidAuthor additions deletions changedFiles
    latestReviews(first: 30) { nodes { id state body author { login } } }
    reviewThreads(first: 60) { nodes { isResolved
        comments(first: 20) { nodes { id body path line author { login } } } } }
    comments(last: 30) { nodes { id body author { login } } }
    ";

const CHECKS: &str = "nodes {
        __typename
        ... on CheckRun { name status conclusion detailsUrl startedAt
            checkSuite { workflowRun { event workflow { name } } } }
        ... on StatusContext { context state targetUrl }
    } pageInfo { hasNextPage endCursor }";

fn checks(after: Option<&str>) -> String {
    let after = after.map_or_else(String::new, |after| format!(", after: {}", json!(after)));
    format!(
        "commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{
            contexts(first: 100{after}) {{ {CHECKS} }} }} }} }} }}"
    )
}

fn contexts(pr: &Value) -> &Value {
    &pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]
}

fn nodes(value: &Value) -> impl Iterator<Item = &Value> {
    value["nodes"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn author(value: &Value) -> String {
    value["author"]["login"]
        .as_str()
        .unwrap_or("ghost")
        .to_owned()
}

fn parse(pr: &Value, checks: &[Value]) -> Option<PrDetail> {
    let state = match pr["state"].as_str()? {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if pr["isDraft"] == true => PrState::Draft,
        _ => PrState::Open,
    };
    let reviews = nodes(&pr["latestReviews"]).filter_map(|review| {
        let verdict = match review["state"].as_str()? {
            "APPROVED" => Verdict::Approved,
            "CHANGES_REQUESTED" => Verdict::ChangesRequested,
            "COMMENTED" => Verdict::Commented,
            _ => return None,
        };
        let (id, body) = (text(&review["id"]), text(&review["body"]));
        Some(Review {
            id,
            author: author(review),
            verdict,
            body,
        })
    });
    let on_code = nodes(&pr["reviewThreads"]).flat_map(|thread| {
        let resolved = thread["isResolved"] == true;
        nodes(&thread["comments"]).map(move |comment| Comment {
            id: text(&comment["id"]),
            author: author(comment),
            body: text(&comment["body"]),
            path: comment["path"].as_str().map(str::to_owned),
            line: comment["line"].as_u64(),
            resolved,
        })
    });
    let on_the_whole = nodes(&pr["comments"]).map(|comment| Comment {
        id: text(&comment["id"]),
        author: author(comment),
        body: text(&comment["body"]),
        path: None,
        line: None,
        resolved: false,
    });
    Some(PrDetail {
        node: text(&pr["id"]),
        number: pr["number"].as_u64()?,
        url: text(&pr["url"]),
        title: text(&pr["title"]),
        branch: text(&pr["headRefName"]),
        head: text(&pr["headRefOid"]),
        from: text(&pr["headRepository"]["nameWithOwner"]),
        state,
        checks: newest(checks.iter())
            .into_iter()
            .filter_map(check)
            .collect(),
        reviews: reviews.collect(),
        comments: on_code.chain(on_the_whole).collect(),
        mergeable: match (pr["mergeable"].as_str(), pr["mergeStateStatus"].as_str()) {
            (Some("CONFLICTING"), _) => Mergeable::Conflicts,
            (Some("MERGEABLE"), Some("BLOCKED")) => Mergeable::Blocked,
            (Some("MERGEABLE"), _) => Mergeable::Yes,
            _ => Mergeable::Unknown,
        },
        changes_requested: pr["reviewDecision"] == "CHANGES_REQUESTED",
        size: size(pr),
        yours: pr["viewerDidAuthor"] == true,
        merges_by: match pr["merges"].as_str() {
            Some("SQUASH") => MergeMethod::Squash,
            Some("REBASE") => MergeMethod::Rebase,
            _ => MergeMethod::Merge,
        },
    })
}

fn size(pr: &Value) -> Option<Size> {
    Some(Size {
        files: pr["changedFiles"].as_u64()?,
        added: pr["additions"].as_u64()?,
        removed: pr["deletions"].as_u64()?,
    })
}

fn newest<'a>(checks: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let which = |check: &Value| {
        let run = &check["checkSuite"]["workflowRun"];
        let name = [&check["name"], &check["context"]].map(text);
        (name, text(&run["workflow"]["name"]), text(&run["event"]))
    };
    let when = |check: &Value| {
        let started = check["startedAt"].as_str().map(str::to_owned);
        (started.is_none() && check["status"] != "COMPLETED", started)
    };
    let mut kept: Vec<&Value> = vec![];
    for check in checks {
        match kept.iter_mut().find(|other| which(other) == which(check)) {
            Some(other) if when(other) < when(check) => *other = check,
            Some(_) => {}
            None => kept.push(check),
        }
    }
    kept
}

fn check(node: &Value) -> Option<Check> {
    if node["__typename"] == "StatusContext" {
        let state = match node["state"].as_str()? {
            "SUCCESS" => CheckState::Passed,
            "FAILURE" | "ERROR" => CheckState::Failed,
            _ => CheckState::Running,
        };
        let url = node["targetUrl"].as_str().map(str::to_owned);
        return Some(Check {
            name: text(&node["context"]),
            state,
            url,
        });
    }
    let state = match (node["status"].as_str()?, node["conclusion"].as_str()) {
        ("COMPLETED", Some("SUCCESS")) => CheckState::Passed,
        ("COMPLETED", Some("NEUTRAL" | "SKIPPED" | "STALE")) => CheckState::Skipped,
        ("COMPLETED", _) => CheckState::Failed,
        _ => CheckState::Running,
    };
    let url = node["detailsUrl"].as_str().map(str::to_owned);
    Some(Check {
        name: text(&node["name"]),
        state,
        url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::event::Checks;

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
    fn reads_what_github_says() {
        let pr = json!({
            "id": "PR_1", "merges": "SQUASH", "number": 482, "url": "https://github.com/acme/api/pull/482", "title": "Fix",
            "isDraft": false, "state": "OPEN", "headRefName": "meh/fix",
            "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED",
            "reviewDecision": "CHANGES_REQUESTED",
            "additions": 182, "deletions": 40, "changedFiles": 4,
            "latestReviews": {"nodes": [
                {"id": "r1", "state": "CHANGES_REQUESTED", "body": "", "author": {"login": "jo"}},
                {"id": "r2", "state": "DISMISSED", "body": "", "author": {"login": "sam"}},
            ]},
            "reviewThreads": {"nodes": [{"isResolved": false, "comments": {"nodes": [
                {"id": "c1", "body": "Bound it?", "path": "src/a.rs", "line": 52, "author": null},
            ]}}]},
            "comments": {"nodes": [{"id": "c2", "body": "Nice", "author": {"login": "maria"}}]},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "build", "status": "COMPLETED",
                 "conclusion": "SUCCESS", "detailsUrl": "https://x"},
                {"__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS",
                 "conclusion": null, "detailsUrl": null},
                {"__typename": "StatusContext", "context": "ci/old", "state": "ERROR",
                 "targetUrl": null},
            ]}}}}]},
        });
        let every: Vec<_> = nodes(contexts(&pr)).cloned().collect();
        let pr = parse(&pr, &every).unwrap();
        let states: Vec<_> = pr.checks.iter().map(|check| check.state).collect();
        assert_eq!(
            states,
            [CheckState::Passed, CheckState::Running, CheckState::Failed]
        );
        assert_eq!(pr.checks_state(), Checks::Failing);
        assert_eq!(pr.reviews.len(), 1, "a dismissed review no longer counts");
        assert_eq!(pr.comments[0].author, "ghost");
        assert_eq!(
            (pr.comments[0].line, pr.comments[1].path.as_deref()),
            (Some(52), None)
        );
        assert_eq!(pr.mergeable, Mergeable::Blocked);
        assert!(pr.short().changes_requested);
        let size = pr.size.unwrap();
        assert_eq!((size.files, size.added, size.removed), (4, 182, 40));
        assert_eq!((&*pr.node, pr.merges_by), ("PR_1", MergeMethod::Squash));
    }

    #[test]
    fn only_the_last_run_of_a_check_counts() {
        let run = |name: &str, workflow: &str, conclusion: Option<&str>, started: Option<&str>| {
            json!({
                "__typename": "CheckRun",
                "name": name,
                "status": if conclusion.is_some() { "COMPLETED" } else { "QUEUED" },
                "conclusion": conclusion,
                "startedAt": started,
                "checkSuite": {
                    "workflowRun": {"event": "pull_request", "workflow": {"name": workflow}}
                },
            })
        };
        let states = |checks: &[Value]| -> Vec<_> {
            let kept = newest(checks.iter()).into_iter().filter_map(check);
            kept.map(|check| (check.name, check.state)).collect()
        };
        let failed = run(
            "title",
            "Lint",
            Some("FAILURE"),
            Some("2026-12-15T10:00:00Z"),
        );
        let passed = run(
            "title",
            "Lint",
            Some("SUCCESS"),
            Some("2026-12-15T10:05:00Z"),
        );
        let title = |state| vec![("title".to_owned(), state)];
        for both in [[&failed, &passed], [&passed, &failed]] {
            let both = both.map(Clone::clone);
            assert_eq!(states(&both), title(CheckState::Passed));
        }
        let again = run("title", "Lint", None, None);
        assert_eq!(states(&[failed.clone(), again]), title(CheckState::Running));
        let other = run(
            "title",
            "Docs",
            Some("SUCCESS"),
            Some("2026-12-15T10:05:00Z"),
        );
        assert_eq!(states(&[failed, other]).len(), 2);
    }

    #[test]
    fn a_new_pull_request_with_no_checks_is_fine() {
        let pr = json!({"number": 1, "state": "OPEN", "isDraft": true, "url": "u", "commits":
            {"nodes": [{"commit": {"statusCheckRollup": null}}]}});
        let every: Vec<_> = nodes(contexts(&pr)).cloned().collect();
        let pr = parse(&pr, &every).unwrap();
        assert_eq!(
            (pr.state, pr.checks_state()),
            (PrState::Draft, Checks::None)
        );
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
        assert_eq!(at(&HeaderMap::new(), 200, 0), Pace::Usual);
    }
}
