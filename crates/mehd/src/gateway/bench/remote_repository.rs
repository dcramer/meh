use axum::{
    Router,
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use meh_daemon_common::git_credentials::Credential;
use meh_testing::{Committed, GitQuery, GitServer, TestDir};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::net::TcpListener;

pub struct There {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub fetches: u32,
    pub api_requests: u32,
    pub refs_requests: u32,
    pub readable_with: Option<Vec<String>>,
    pub refused: Vec<String>,
    pub is_gone: bool,
    pub api_limit_ends_s: Option<u64>,
    pub old_names: BTreeMap<String, Option<u64>>,
    pub signed_paths: BTreeSet<String>,
    taker_commit: Option<String>,
}

const TAKER: &str = "taker";

#[derive(Clone)]
pub struct RemoteRepository(Arc<Mutex<There>>, Arc<TestDir>);

impl RemoteRepository {
    pub async fn starts(id: u64, name: &str) -> (Self, String) {
        let there = There {
            id,
            name: name.to_owned(),
            commit: String::new(),
            fetches: 0,
            api_requests: 0,
            refs_requests: 0,
            readable_with: None,
            refused: vec![],
            is_gone: false,
            api_limit_ends_s: None,
            old_names: BTreeMap::new(),
            signed_paths: BTreeSet::new(),
            taker_commit: None,
        };
        let its = Self(Arc::new(Mutex::new(there)), Arc::new(TestDir::new()));
        let router = Router::new().fallback(answers).with_state(its.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        (its, at)
    }

    pub fn there(&self) -> MutexGuard<'_, There> {
        self.0.lock().unwrap()
    }

    pub fn fetches(&self) -> u32 {
        self.there().fetches
    }

    fn server(&self) -> GitServer {
        GitServer::of(&**self.1)
    }

    pub fn commits(&self, files: &[Committed<'_>]) {
        let mut there = self.there();
        there.commit = self.server().commit(&there.name, files);
    }

    pub fn pushes(&self, files: &[Committed<'_>]) {
        let mut there = self.there();
        let before = there.commit.clone();
        there.commit = self.server().commit_on(&there.name, &before, files);
    }

    pub fn is_only_readable_with(&self, credentials: &[(&str, &str)]) {
        let each = credentials.iter();
        let each = each.map(|(name, password)| Credential::new(name, password).authorization());
        self.there().readable_with = Some(each.collect());
    }

    pub fn refuses(&self, name: &str, password: &str) {
        let refused = Credential::new(name, password).authorization();
        self.there().refused = vec![refused, format!("Bearer {password}")];
    }

    pub fn was_signed_for(&self, name: &str) -> bool {
        let there = self.there();
        let mut all = there.signed_paths.iter();
        all.any(|path| path.to_lowercase().contains(name))
    }

    pub fn requests(&self) -> (u32, u32) {
        let mut there = self.there();
        let both = (there.api_requests, there.refs_requests);
        (there.api_requests, there.refs_requests) = (0, 0);
        both
    }

    pub fn taker_forks_and_commits(&self, files: &[Committed<'_>]) {
        let mut there = self.there();
        let folder = |name: &str| self.1.join(format!("{name}.git"));
        let copied = std::process::Command::new("cp")
            .arg("-r")
            .args([folder(&there.name), folder(TAKER)])
            .status();
        assert!(copied.unwrap().success());
        there.taker_commit = Some(self.server().commit_on(TAKER, &there.commit, files));
    }

    pub fn taker_commits(&self, files: &[Committed<'_>]) {
        self.there().taker_commit = Some(self.server().commit(TAKER, files));
    }

    pub fn loses_its_history(&self) {
        let folder = self.1.join(format!("{}.git", self.there().name));
        std::fs::remove_dir_all(folder).unwrap();
    }

    pub fn is_renamed(&self, to: &str) {
        let mut there = self.there();
        let folder = |name: &str| self.1.join(format!("{name}.git"));
        std::fs::create_dir_all(folder(to).parent().unwrap()).unwrap();
        std::fs::rename(folder(&there.name), folder(to)).unwrap();
        let old = std::mem::replace(&mut there.name, to.to_owned());
        there.old_names.insert(old, None);
    }

    pub fn is_taken(&self, old_name: &str, by: u64) {
        self.there().old_names.insert(old_name.to_owned(), Some(by));
    }
}

fn about(id: u64, name: &str, is_private: bool) -> Response {
    let about =
        json!({"id": id, "full_name": name, "default_branch": "main", "private": is_private});
    about.to_string().into_response()
}

impl There {
    fn is_let_in(&self, headers: &HeaderMap) -> bool {
        let sent = headers.get("authorization");
        let sent = sent.map(|sent| sent.to_str().unwrap().to_owned());
        let Some(readable_with) = &self.readable_with else {
            return true;
        };
        let is_token_of = |basic: &String| {
            let token = sent.as_ref()?.strip_prefix("Bearer ")?;
            Some(*basic == Credential::new("x-access-token", token).authorization())
        };
        sent.as_ref().is_some_and(|sent| {
            readable_with.contains(sent)
                || readable_with
                    .iter()
                    .any(|its| is_token_of(its) == Some(true))
        })
    }

    fn api(&mut self, path: &str, headers: &HeaderMap) -> Response {
        self.api_requests += 1;
        if let Some(ends_s) = self.api_limit_ends_s {
            let limit = [
                ("x-ratelimit-limit", "60".to_owned()),
                ("x-ratelimit-remaining", "0".to_owned()),
                ("x-ratelimit-reset", ends_s.to_string()),
            ];
            return (StatusCode::FORBIDDEN, limit).into_response();
        }
        let nothing = || StatusCode::NOT_FOUND.into_response();
        let is_private = self.readable_with.is_some();
        let ours = || match self.is_let_in(headers) {
            true => about(self.id, &self.name, is_private),
            false => nothing(),
        };
        let taker = self.old_names.iter();
        let mut taker = taker.filter_map(|(name, by)| Some((name, (*by)?)));
        if let Some(id) = path.strip_prefix("/repositories/") {
            let id: u64 = id.parse().unwrap();
            return match taker.find(|(_, by)| *by == id) {
                _ if id == self.id => ours(),
                Some((name, _)) => about(id, name, false),
                None => nothing(),
            };
        }
        let asked = path.strip_prefix("/repos/").unwrap();
        let is_it = |name: &str| name.eq_ignore_ascii_case(asked);
        if let Some((name, id)) = taker.find(|(name, _)| is_it(name)) {
            return about(id, name, false);
        }
        match is_it(&self.name) || self.old_names.keys().any(|name| is_it(name)) {
            true => ours(),
            false => nothing(),
        }
    }
}

async fn answers(
    Shared(repository): Shared<RemoteRepository>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let mut its = repository.there();
    let nothing = || StatusCode::NOT_FOUND.into_response();
    if its.is_gone {
        return nothing();
    }
    let sent = headers.get("authorization");
    if sent.is_some() {
        its.signed_paths.insert(uri.path().to_owned());
    }
    if sent.is_some_and(|sent| its.refused.iter().any(|refused| sent == refused)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let path = uri.path();
    if path.starts_with("/repos/") || path.starts_with("/repositories/") {
        return its.api(path, &headers);
    }
    let Some((asked, rest)) = path
        .strip_prefix('/')
        .and_then(|path| path.split_once(".git/"))
    else {
        return nothing();
    };
    let is_it = |name: &str| name.eq_ignore_ascii_case(asked);
    let old = its.old_names.iter().find(|(name, _)| is_it(name));
    let (folder, is_ours) = match old {
        Some((_, Some(_))) => (TAKER.to_owned(), false),
        Some((_, None)) => {
            let query = uri.query().unwrap_or_default();
            let to = format!("/{}.git/{rest}?{query}", its.name);
            return (StatusCode::MOVED_PERMANENTLY, [("location", to)]).into_response();
        }
        None if is_it(&its.name) => (its.name.clone(), true),
        None => return nothing(),
    };
    if is_ours && !its.is_let_in(&headers) {
        let asks = [("www-authenticate", "Basic realm=\"GitHub\"")];
        return (StatusCode::UNAUTHORIZED, asks).into_response();
    }
    if !is_ours && its.taker_commit.is_none() {
        return nothing();
    }
    let path = format!("/{folder}.git/{rest}");
    let asked = String::from_utf8_lossy(&body);
    its.refs_requests +=
        u32::from(asked.contains("command=ls-refs") && !asked.contains("refs/meh"));
    let is_whole = asked.contains(&format!("want {}", its.commit)) && asked.contains("done");
    its.fetches += u32::from(is_whole && !asked.contains("filter tree:0"));
    let header = |name: &str| {
        let value = headers.get(name).map(|value| value.to_str().unwrap());
        value.unwrap_or_default().to_owned()
    };
    let reply = repository.server().answer(GitQuery {
        method: method.as_str(),
        path: &path,
        query: uri.query().unwrap_or_default(),
        header: &header,
        body: body.to_vec(),
    });
    let status = StatusCode::from_u16(reply.status).unwrap();
    let headers = reply.headers.iter();
    let headers = headers.map(|(name, value)| {
        let name: HeaderName = name.parse().unwrap();
        (name, value.parse().unwrap())
    });
    let headers: HeaderMap = headers.collect();
    (status, headers, reply.body).into_response()
}
