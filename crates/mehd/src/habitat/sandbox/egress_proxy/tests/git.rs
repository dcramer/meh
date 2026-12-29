use super::*;
use crate::git;
use axum::{
    body::to_bytes,
    http::{HeaderName, StatusCode},
    response::{IntoResponse, Redirect},
};
use meh_testing::{GitQuery, GitServer, TestDir};
use std::{
    path::{Path, PathBuf},
    process::Output,
    sync::{
        MutexGuard,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use tokio::process::Command;

pub struct GitHub {
    folder: TestDir,
    heard: Mutex<Vec<(String, HeaderMap)>>,
    is_signed_out: AtomicBool,
}

type HeaderMap = axum::http::HeaderMap;

fn runs(folder: &Path, args: &[&str]) -> String {
    git::git(folder, args).unwrap()
}

impl GitHub {
    fn has_a_repository() -> Self {
        let folder = TestDir::new();
        let made = folder.repository("made");
        runs(&made, &["branch", "-M", "main"]);
        runs(&made, &["branch", "other"]);
        let bare = folder.join("acme/api.git");
        let bare = bare.to_str().unwrap();
        runs(&made, &["clone", "--quiet", "--bare", ".", bare]);
        Self {
            folder,
            heard: Mutex::default(),
            is_signed_out: AtomicBool::new(false),
        }
    }

    fn heard(&self) -> MutexGuard<'_, Vec<(String, HeaderMap)>> {
        self.heard.lock().unwrap()
    }

    fn branches(&self) -> Vec<String> {
        let list = ["for-each-ref", "--format=%(refname)", "refs"];
        let all = runs(&self.folder.join("acme/api.git"), &list);
        all.lines().map(str::to_owned).collect()
    }

    fn at(&self, branch: &str) -> String {
        runs(&self.folder.join("acme/api.git"), &["rev-parse", branch])
    }

    pub async fn answers(&self, request: GitRequest) -> Response {
        let path = format!("{}.git/{}", request.repository, request.path);
        self.heard().push((path.clone(), request.headers.clone()));
        if self.is_signed_out.load(SeqCst) {
            return (StatusCode::FORBIDDEN, "nobody is signed in").into_response();
        }
        serves(&self.folder, request).await
    }
}

async fn serves(root: &Path, request: GitRequest) -> Response {
    let header = |name: &str| {
        let value = request.headers.get(name);
        value.map_or("", |value| value.to_str().unwrap()).to_owned()
    };
    let body = to_bytes(request.body, usize::MAX).await.unwrap().to_vec();
    let reply = GitServer::of(root).answer(GitQuery {
        method: request.method.as_str(),
        path: &format!("/{}.git/{}", request.repository, request.path),
        query: &request.query.unwrap_or_default(),
        header: &header,
        body,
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

struct Inside {
    opened: RunningProxy,
    home: TestDir,
}

impl Inside {
    async fn begins() -> Self {
        Self::begins_with(Internet::nowhere()).await
    }

    async fn begins_with(internet: Internet) -> Self {
        let host = FakeHost {
            github: Some(GitHub::has_a_repository()),
            ..FakeHost::default()
        };
        let cfg = with_a_key(Harness::Codex);
        let opened = start_proxy(cfg, internet, host).await;
        let its = Self {
            opened,
            home: TestDir::new(),
        };
        let from = "git@github.com:acme/api.git";
        its.succeeds(&["clone", "--quiet", from, "api"]).await;
        its.succeeds(&["checkout", "--quiet", "-b", "meh/own"])
            .await;
        its.commits("one").await;
        its
    }

    fn github(&self) -> &GitHub {
        self.opened.host.github.as_ref().unwrap()
    }

    fn checkout(&self) -> PathBuf {
        self.home.join("api")
    }

    async fn runs(&self, args: &[&str]) -> Output {
        let at = self.checkout();
        let at = if at.exists() {
            at
        } else {
            self.home.to_path_buf()
        };
        let mut git = Command::from(git::command());
        git.args(args)
            .current_dir(at)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &*self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"].map(|it| (it, "Dana")))
            .envs(["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"].map(|it| (it, "dana@acme.dev")))
            .envs(self.opened.environment());
        meh_testing::run_command(&mut git).await
    }

    async fn succeeds(&self, args: &[&str]) {
        let ended = self.runs(args).await;
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(ended.status.success(), "{args:?}: {said}");
    }

    async fn fails(&self, args: &[&str]) -> String {
        let ended = self.runs(args).await;
        assert!(!ended.status.success(), "{args:?} went through");
        String::from_utf8(ended.stderr).unwrap()
    }

    async fn commits(&self, what: &str) {
        let commit = ["commit", "--quiet", "--allow-empty", "-m", what];
        self.succeeds(&commit).await;
    }
}

#[tokio::test]
async fn its_own_branch_is_pushed_also_by_force_and_away() {
    let inside = Inside::begins().await;
    let told = || inside.opened.host.pushed.lock().unwrap().len();
    assert_eq!(told(), 0, "a clone is no push");
    inside.succeeds(&["push", "origin", "meh/own"]).await;
    until(async || told(), |told| *told == 1).await;
    let first = inside.github().at("meh/own");
    inside
        .succeeds(&["commit", "--amend", "--allow-empty", "-m", "two"])
        .await;
    let force = ["push", "--force", "--atomic", "origin", "HEAD:meh/own"];
    inside.succeeds(&force).await;
    assert_ne!(inside.github().at("meh/own"), first);
    inside.succeeds(&["fetch", "origin"]).await;
    inside
        .succeeds(&["push", "origin", "--delete", "meh/own"])
        .await;
    let left = inside.github().branches();
    assert_eq!(left, ["refs/heads/main", "refs/heads/other"]);
    assert_eq!(inside.opened.host.reasons(), []);
    let secret = inside.opened.proof();
    for (path, headers) in inside.github().heard().iter() {
        let sent = meh_daemon_common::git_request::request_headers(headers);
        assert!(!sent.values().any(|value| *value == *secret), "{path}");
    }
}

#[tokio::test]
async fn nothing_else_is_pushed_however_its_hidden() {
    let inside = Inside::begins().await;
    let before = (inside.github().branches(), inside.github().at("main"));
    let own = "HEAD:refs/heads/meh/own";
    let cases: [(&[&str], &str); 11] = [
        (&["HEAD:main"], "refs/heads/main"),
        (&["--force", "HEAD:main"], "refs/heads/main"),
        (&[own, "HEAD:refs/heads/new"], "refs/heads/new"),
        (&[own, "+HEAD:refs/heads/other"], "refs/heads/other"),
        (&["--atomic", own, "HEAD:main"], "refs/heads/main"),
        (&[own, ":refs/heads/other"], "refs/heads/other"),
        (&["--delete", "main"], "refs/heads/main"),
        (&["HEAD:refs/heads/meh/own2"], "refs/heads/meh/own2"),
        (
            &["HEAD:refs/heads/meh/own\u{a0}"],
            "refs/heads/meh/own\u{a0}",
        ),
        (&["HEAD:refs/tags/v1"], "refs/tags/v1"),
        (&["HEAD:refs/pull/1/head"], "refs/pull/1/head"),
    ];
    for (args, named) in cases {
        let all = [&["push", "origin"], args].concat();
        inside.fails(&all).await;
        let last = inside.opened.host.reasons().pop().unwrap();
        let why = BlockReason::AnotherBranch(named.to_owned());
        assert_eq!(last, ("github.com".to_owned(), why), "{args:?}");
        inside.opened.proxy.state.blocked.lock().unwrap().clear();
    }
    let after = (inside.github().branches(), inside.github().at("main"));
    assert_eq!(after, before);
    assert!(inside.opened.host.pushed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_that_was_renamed_is_the_one_to_push() {
    let inside = Inside::begins().await;
    *inside.opened.host.branch.lock().unwrap() = Some("meh/fix-it".to_owned());
    inside.fails(&["push", "origin", "HEAD:meh/own"]).await;
    inside
        .succeeds(&["push", "origin", "HEAD:meh/fix-it"])
        .await;
    *inside.opened.host.branch.lock().unwrap() = None;
    inside.commits("two").await;
    inside.fails(&["push", "origin", "HEAD:meh/fix-it"]).await;
}

#[tokio::test]
async fn another_repository_is_read_without_mehs_access_and_never_pushed_to() {
    let inside = Inside::begins().await;
    inside.commits("one").await;
    for from in [
        "https://github.com/acme/web.git",
        "https://github.com/acme/api-docs",
        "git@github.com:evil/api.git",
        "ssh://git@github.com/acme/web",
    ] {
        inside.fails(&["push", from, "HEAD:meh/own"]).await;
        let last = inside.opened.host.reasons().pop().unwrap().1;
        assert!(
            matches!(last, BlockReason::AnotherRepository(_)),
            "{from}: {last:?}"
        );
    }
    let path = "/acme/web.git/info/refs?service=git-upload-pack";
    let head = format!("GET http://github.com{path} HTTP/1.1\r\nhost: github.com\r\n\r\n");
    let (_, answer) = inside.opened.says(&head).await;
    assert_eq!(status_in(&answer), 307);
    let leads_to = format!("location: https://github.com{path}\r\n");
    assert!(answer.contains(&leads_to), "{answer}");
    for from in [
        "https://github.com/acme/api",
        "https://github.com/Acme/API.git",
    ] {
        inside.succeeds(&["ls-remote", from]).await;
    }
    let heard = inside.github().heard();
    assert!(
        heard
            .iter()
            .all(|(path, _)| path.starts_with("acme/api.git/"))
    );
}

#[tokio::test]
async fn only_what_git_itself_asks_gets_through() {
    let inside = Inside::begins().await;
    inside.github().heard().clear();
    let push = "/acme/api.git/git-receive-pack";
    let its = "content-type: application/x-git-receive-pack-request\r\n";
    let own = format!("{} {} refs/heads/meh/own", "0".repeat(40), "a".repeat(40));
    let own = format!("{:04x}{own}0000", own.len() + 4);
    let long = own.len();
    for (method, path, rest) in [
        ("GET", "/", String::new()),
        ("GET", "/acme/api", String::new()),
        ("GET", "/acme/api/releases", String::new()),
        ("GET", "/acme/api.git/info/refs", String::new()),
        (
            "POST",
            "/acme/api.git/info/lfs/objects/batch",
            String::new(),
        ),
        (
            "GET",
            "/acme/api.git/../web.git/info/refs?service=git-upload-pack",
            String::new(),
        ),
        (
            "GET",
            "/acme/api.git/%2e%2e/web.git/info/refs?service=git-upload-pack",
            String::new(),
        ),
        ("POST", push, format!("content-length: {long}\r\n\r\n{own}")),
        (
            "POST",
            push,
            format!("content-type: text/plain\r\ncontent-length: {long}\r\n\r\n{own}"),
        ),
        (
            "POST",
            push,
            format!("{its}content-encoding: gzip\r\ncontent-length: {long}\r\n\r\n{own}"),
        ),
        ("POST", push, format!("{its}content-length: 4\r\n\r\nPACK")),
        ("PUT", push, format!("{its}content-length: 4\r\n\r\n0000")),
    ] {
        let rest = if rest.is_empty() {
            "\r\n".to_owned()
        } else {
            rest
        };
        let head =
            format!("{method} http://github.com{path} HTTP/1.1\r\nhost: github.com\r\n{rest}");
        assert_eq!(inside.opened.status(&head).await, 403, "{head}");
    }
    assert!(inside.github().heard().is_empty());
}

#[tokio::test]
async fn it_works_the_same_through_a_tunnel_to_the_unencrypted_port() {
    let inside = Inside::begins().await;
    let (mut stream, status) = inside.opened.asks_to_connect("github.com:80").await;
    assert_eq!(status, 200);
    let mut asks = async |host: &str, path: &str| {
        let head = format!("GET {path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        status_in(&head_of(&mut stream).await)
    };
    let path = "/acme/api.git/info/refs?service=git-upload-pack";
    assert_eq!(asks("github.com", path).await, 200);
    for (host, path) in [
        ("api.openai.com", path),
        ("github.com:443", path),
        ("github.com", "http://api.openai.com/v1/models"),
    ] {
        let (mut stream, _) = inside.opened.asks_to_connect("github.com:80").await;
        let head = format!("GET {path} HTTP/1.1\r\nhost: {host}\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        assert_eq!(status_in(&head_of(&mut stream).await), 400, "{host} {path}");
    }
}

#[tokio::test]
async fn its_own_repository_is_fetched_without_a_sign_in_only_if_its_public() {
    let is_public = Arc::new(AtomicBool::new(true));
    let public = GitHub::has_a_repository();
    let newest = public.at("main");
    let (public, lets_in) = (Arc::new(public), is_public.clone());
    let moved_to = Arc::new(Mutex::new(None::<&str>));
    let moved = moved_to.clone();
    let heard = public.clone();
    let router = Router::new().fallback(async move |request: Request<Body>| {
        assert_eq!(request.headers().get(HOST).unwrap(), GITHUB);
        let path = request.uri().path().to_owned();
        if path == "/login" {
            return "Sign in to GitHub".into_response();
        }
        let old = path.strip_prefix("/acme/api.git/");
        if let (Some(to), Some(_)) = (*moved.lock().unwrap(), old) {
            return Redirect::permanent(to).into_response();
        }
        let path = old.or_else(|| path.strip_prefix("/acme/new.git/"));
        let path = path.unwrap().to_owned();
        let (parts, body) = request.into_parts();
        public.heard().push((path.clone(), parts.headers.clone()));
        match lets_in.load(SeqCst) {
            true => {
                serves(
                    &public.folder,
                    GitRequest::new("acme/api".into(), &path, parts, body),
                )
                .await
            }
            false => StatusCode::UNAUTHORIZED.into_response(),
        }
    });
    let at = Internet::serves_over_tls(router).await;
    let inside = Inside::begins_with(Internet::pretend(at, trusting())).await;
    let fetch = ["-c", "http.sslVerify=false", "fetch", "origin", "main"];
    inside.succeeds(&fetch).await;
    assert!(heard.heard().is_empty(), "meh's sign-in goes first");

    inside.github().is_signed_out.store(true, SeqCst);
    inside.succeeds(&fetch).await;
    let fetched = runs(&inside.checkout(), &["rev-parse", "FETCH_HEAD"]);
    assert_eq!(fetched, newest);
    for (path, headers) in heard.heard().iter() {
        assert!(!headers.contains_key("authorization"), "{path}");
        assert!(!headers.contains_key("proxy-authorization"), "{path}");
    }
    let new = "https://github.com/acme/new.git/info/refs?service=git-upload-pack";
    *moved_to.lock().unwrap() = Some(new);
    inside.succeeds(&fetch).await;
    for elsewhere in ["https://github.com/login", "https://example.com/"] {
        *moved_to.lock().unwrap() = Some(elsewhere);
        let said = inside.fails(&fetch).await;
        assert!(said.contains("nobody is signed in"), "{said}");
    }
    *moved_to.lock().unwrap() = None;
    heard.heard().clear();
    let said = inside.fails(&["push", "origin", "meh/own"]).await;
    assert!(said.contains("nobody is signed in"), "{said}");
    assert!(heard.heard().is_empty(), "a push only goes through meh");

    is_public.store(false, SeqCst);
    let said = inside.fails(&fetch).await;
    assert!(said.contains("nobody is signed in"), "{said}");
}
