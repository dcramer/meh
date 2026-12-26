use axum::{
    Router,
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use meh_testing::{Committed, Folder, GitQuery, GitServer};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::net::TcpListener;

pub struct There {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub fetches: u32,
    pub is_private: bool,
    pub is_gone: bool,
    pub old_names: BTreeMap<String, Option<u64>>,
}

#[derive(Clone)]
pub struct RemoteRepository(Arc<Mutex<There>>, Arc<Folder>);

impl RemoteRepository {
    pub async fn starts(id: u64, name: &str) -> (Self, String) {
        let there = There {
            id,
            name: name.to_owned(),
            commit: String::new(),
            fetches: 0,
            is_private: false,
            is_gone: false,
            old_names: BTreeMap::new(),
        };
        let its = Self(Arc::new(Mutex::new(there)), Arc::new(Folder::new()));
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

    pub fn loses_its_history(&self) {
        let folder = self.1.join(format!("{}.git", self.there().name));
        std::fs::remove_dir_all(folder).unwrap();
    }

    pub fn is_renamed(&self, to: &str) {
        let mut there = self.there();
        let folder = |name: &str| self.1.join(format!("{name}.git"));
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
    let path = uri.path();
    if let Some(asked) = path.strip_prefix("/repos/") {
        let (asked, wants_commit) = match asked.split_once("/commits/") {
            Some((name, _)) => (name, true),
            None => (asked, false),
        };
        let is_it = |name: &str| name.eq_ignore_ascii_case(asked);
        let old = its.old_names.iter().find(|(name, _)| is_it(name));
        let is_there = is_it(&its.name) || old.is_some();
        return match old {
            _ if !is_there => nothing(),
            _ if wants_commit => its.commit.clone().into_response(),
            Some((name, Some(id))) => about(*id, name, false),
            _ => about(its.id, &its.name, its.is_private),
        };
    }
    if !path.starts_with(&format!("/{}.git/", its.name)) {
        return nothing();
    }
    let asked = String::from_utf8_lossy(&body);
    let is_whole = asked.contains(&format!("want {}", its.commit)) && asked.contains("done");
    its.fetches += u32::from(is_whole);
    let header = |name: &str| {
        let value = headers.get(name).map(|value| value.to_str().unwrap());
        value.unwrap_or_default().to_owned()
    };
    let reply = repository.server().answer(GitQuery {
        method: method.as_str(),
        path,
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
