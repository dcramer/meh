mod api;
mod command;

use super::{CONNECTORS, Net, Remote, nowhere, remote_in};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::Request,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_daemon_common::internet::Internet;
use meh_gateway::{Apps, Elsewhere};
use meh_link::{
    api::{
        Hidden,
        connectors::{FinishSignIn, SignOut, StartSignIn, WayIn},
        exports::{GoesTo, SendThreadsTo},
        extensions::{ReadAccount, WriteToAccount, Written},
    },
    listen::encrypt,
    shared::ToolOwner,
    tls,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ClickId, ThreadId},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::net::TcpListener;

const APP: &str = "pretend-app";
const BACK: &str = "http://127.0.0.1:5000/auth/callback";
const SENTRY: &str = "sentry";
const INGEST: &str = "o1.ingest.us.sentry.io";
const KEY: &str = "0123456789abcdef0123456789abcdef";
const PROJECTS: u32 = 130;
const SCOPES: [&str; 9] = [
    "alerts:write",
    "dashboard:read",
    "dashboard:write",
    "event:write",
    "org:read",
    "project:write",
    "saved_query:read",
    "saved_query:write",
    "team:write",
];

#[derive(Default)]
struct Seen {
    api: api::Api,
    challenge: String,
    granted: usize,
    called: Vec<String>,
    traces: Vec<Vec<u8>>,
}

#[derive(Clone)]
struct Sentry {
    at: SocketAddr,
    seen: Arc<Mutex<Seen>>,
}

type Fields = BTreeMap<String, String>;

fn refused(why: &str) -> Response {
    let status = match why {
        "invalid_client" => StatusCode::UNAUTHORIZED,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, Json(json!({"error": why}))).into_response()
}

impl Sentry {
    async fn start() -> Self {
        let certificate = tls::GatewayCertificate::generate().unwrap();
        let config = Arc::new(certificate.server_config().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = encrypt(listener, config.into(), None).unwrap();
        let sentry = Self {
            at: listener.address,
            seen: Arc::default(),
        };
        let its = sentry.clone();
        let router = Router::new().fallback(move |request: Request| its.clone().answers(request));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        sentry
    }

    fn internet(&self) -> Internet {
        let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
        Internet::pretend(self.at, trusting)
    }

    fn approves(&self, page: &str) -> String {
        let page = url::Url::parse(page).unwrap();
        let asked: Fields = page.query_pairs().into_owned().collect();
        let at = "https://sentry.io/oauth/authorize/";
        assert_eq!(page.as_str().split('?').next(), Some(at));
        assert_eq!(asked["client_id"], APP);
        assert_eq!(asked["response_type"], "code");
        assert_eq!(asked["code_challenge_method"], "S256");
        assert_eq!(asked["code_challenge"].len(), 43);
        assert_eq!(asked["redirect_uri"], BACK);
        let mut scopes: Vec<_> = asked["scope"].split(' ').collect();
        scopes.sort_unstable();
        assert_eq!(scopes, SCOPES);
        self.seen.lock().unwrap().challenge = asked["code_challenge"].clone();
        format!("{BACK}?code=the-code&state={}", asked["state"])
    }

    async fn answers(self, request: Request) -> Response {
        let (about, body) = request.into_parts();
        let host = about.uri.host().map(str::to_owned);
        let named = about.headers.get("host");
        let host = host.or(named.map(|it| it.to_str().unwrap().to_owned()));
        if about.uri.path() == api::STREAMS {
            return self.seen.lock().unwrap().api.streams();
        }
        let body = to_bytes(body, 16 * 1024 * 1024).await.unwrap();
        let host = host.unwrap();
        match (&*host, about.uri.path()) {
            ("sentry.io", "/oauth/token/") => {
                self.grants(&url::form_urlencoded::parse(&body).into_owned().collect())
            }
            ("mcp.sentry.dev", "/mcp") => self.serves(&about.headers, &body),
            (INGEST, path) => self.takes(path, &about.headers, body.to_vec()),
            (_, path) if path.starts_with("/api/0/") => {
                let query = about.uri.query().unwrap_or_default();
                let url = format!("https://{host}{path}?{query}");
                let at = url::Url::parse(&url).unwrap();
                match self.reads(&at, &about.headers) {
                    unknown if unknown.status() == StatusCode::NOT_FOUND => {
                        let mut seen = self.seen.lock().unwrap();
                        seen.api.answers(&about.method, &at, &about.headers, &body)
                    }
                    known => known,
                }
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    fn grants(&self, asked: &Fields) -> Response {
        let mut seen = self.seen.lock().unwrap();
        let said = |name: &str| asked.get(name).map(String::as_str);
        if said("client_id") != Some(APP) || said("client_secret").is_some() {
            return refused("invalid_client");
        }
        let was = format!("refresh-{}", seen.granted);
        match said("grant_type") {
            Some("authorization_code") => {
                let verifier = said("code_verifier").unwrap_or_default();
                let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
                if challenge != seen.challenge || said("redirect_uri") != Some(BACK) {
                    return refused("invalid_grant");
                }
            }
            Some("refresh_token") if said("scope").is_some() => return refused("invalid_request"),
            Some("refresh_token") if said("refresh_token") == Some(&was) => {}
            Some("refresh_token") => return refused("invalid_grant"),
            _ => return refused("unsupported_grant_type"),
        }
        seen.granted += 1;
        let number = seen.granted;
        let granted = json!({
            "access_token": format!("sentry-access-{number}"),
            "refresh_token": format!("refresh-{number}"),
            "expires_in": if number == 1 { 0 } else { 60 * 60 },
            "token_type": "Bearer",
            "scope": SCOPES.join(" "),
            "user": {"id": "1", "name": "Dana", "email": "dana@acme.dev"},
        });
        Json(granted).into_response()
    }

    fn reads(&self, at: &url::Url, headers: &HeaderMap) -> Response {
        let sent = headers.get("authorization").map(|it| it.to_str().unwrap());
        let wanted = format!("Bearer sentry-access-{}", self.seen.lock().unwrap().granted);
        if sent != Some(&wanted) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        match (at.host_str().unwrap(), at.path()) {
            ("us.sentry.io", "/api/0/teams/acme/shop/projects/") => {
                let project = json!({"id": "42", "slug": "shop-42"});
                (StatusCode::CREATED, Json(project)).into_response()
            }
            ("sentry.io", "/api/0/organizations/") => paged(at, &[api::organization()], 100),
            ("us.sentry.io" | "sentry.io", "/api/0/organizations/acme/projects/") => {
                let all: Vec<_> = (1..=PROJECTS).map(api::project).collect();
                paged(at, &all, 100)
            }
            ("us.sentry.io", "/api/0/projects/acme/42/keys/") => {
                let query: Fields = at.query_pairs().into_owned().collect();
                let is_known = query.get("status").is_none_or(|its| its == "active");
                let dsn = |user: &str| format!("https://{user}@{INGEST}/42");
                let key = json!({"id": KEY, "public": KEY, "secret": "hush", "isActive": true,
                    "dsn": {"secret": dsn(&format!("{KEY}:hush")), "public": dsn(KEY)}});
                paged(at, &[key][..usize::from(is_known)], 10)
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    fn takes(&self, path: &str, headers: &HeaderMap, body: Vec<u8>) -> Response {
        assert_eq!(path, "/api/42/integration/otlp/v1/traces");
        assert!(headers.get("authorization").is_none());
        assert_eq!(headers["x-sentry-auth"], format!("sentry sentry_key={KEY}"));
        self.seen.lock().unwrap().traces.push(body);
        StatusCode::OK.into_response()
    }

    fn serves(&self, headers: &HeaderMap, body: &[u8]) -> Response {
        let mut seen = self.seen.lock().unwrap();
        let sent = headers.get("authorization").map(|it| it.to_str().unwrap());
        let wanted = format!("Sentry-Bearer sentry-access-{}", seen.granted);
        if sent != Some(&wanted) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let asked: Value = serde_json::from_slice(body).unwrap();
        let result = match asked["method"].as_str().unwrap() {
            "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                "serverInfo": {"name": "sentry", "version": "1"}}),
            "tools/list" => json!({"tools": [{"name": "whoami",
                "inputSchema": {"type": "object"}}]}),
            "tools/call" => {
                let tool = asked["params"]["name"].as_str().unwrap();
                seen.called.push(tool.to_owned());
                json!({"content": [{"type": "text", "text": "dana"}]})
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        Json(json!({"jsonrpc": "2.0", "id": asked["id"], "result": result})).into_response()
    }
}

fn paged(at: &url::Url, all: &[Value], most: usize) -> Response {
    let cursor = at.query_pairs().find(|(name, _)| name == "cursor");
    let start = cursor.map_or(0, |(_, its)| {
        its.split(':').nth(1).unwrap().parse().unwrap()
    });
    let link = |rel: &str, from: usize, is_there: bool| {
        let mut to = at.clone();
        to.set_host(Some("sentry.io")).unwrap();
        let others = at.query_pairs().filter(|(name, _)| name != "cursor");
        let cursor = format!("0:{from}:0");
        to.query_pairs_mut()
            .clear()
            .extend_pairs(others)
            .append_pair("cursor", &cursor);
        format!(r#"<{to}>; rel="{rel}"; results="{is_there}"; cursor="{cursor}""#)
    };
    let end = all.len().min(start + most);
    let links = [
        link("previous", start.saturating_sub(most), start > 0),
        link("next", start + most, end < all.len()),
    ];
    ([("link", links.join(", "))], Json(&all[start..end])).into_response()
}

fn whose() -> ToolOwner {
    SENTRY.parse::<ExtensionId>().unwrap().into()
}

impl Remote {
    async fn signs_in_to(&self, sentry: &Sentry) {
        let (connector, redirect) = (whose(), BACK.to_owned());
        let asked = StartSignIn {
            connector,
            redirect,
        };
        let page = self.app.ask(asked).await.unwrap().url;
        let back = Hidden(sentry.approves(&page));
        self.app
            .ask(FinishSignIn { connector, back })
            .await
            .unwrap();
    }

    async fn asks_sentry(
        &self,
        thread: ThreadId,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let mcp_proxy = self.local_device.mcp_proxy();
        let answer = mcp_proxy
            .handle_agent_request(&self.local_device, thread, CONNECTORS, method, params)
            .await;
        answer.map_err(|why| why.message)
    }

    async fn tools(&self, thread: ThreadId) -> Vec<String> {
        let listed = self.asks_sentry(thread, "tools/list", json!({})).await;
        let listed = listed.unwrap_or_default();
        let tools = listed["tools"].as_array().into_iter().flatten();
        let names = tools.map(|tool| tool["name"].as_str().unwrap().to_owned());
        names.collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_elsewhere_has_sentrys_tools_from_when_you_sign_in_until_you_sign_out() {
    let sentry = Sentry::start().await;
    let elsewhere = Elsewhere {
        internet: sentry.internet(),
        apps: Apps {
            sentry: APP.to_owned(),
            ..Apps::default()
        },
        ..nowhere()
    };
    let remote = remote_in(Net::among(elsewhere).await).await;
    remote.net.works();
    remote.ready().await;
    let thread = remote.start("One").await;
    let is_served = async || remote.local_device.servers(thread).len();
    let state = async || remote.net.gateway.index().services.get(SENTRY).cloned();
    meh_testing::until(state, Option::is_some).await;
    assert_eq!(is_served().await, 0, "nobody signed in");

    remote.signs_in_to(&sentry).await;
    meh_testing::until(is_served, |count| *count == 1).await;
    let tools = async || remote.tools(thread).await;
    let tools = meh_testing::until(tools, |tools| !tools.is_empty()).await;
    assert_eq!(tools, ["sentry_whoami"]);
    let call = json!({"name": tools[0], "arguments": {}});
    let asked = remote.asks_sentry(thread, "tools/call", call.clone()).await;
    assert_eq!(asked.unwrap()["content"][0]["text"], "dana");
    assert_eq!(sentry.seen.lock().unwrap().called, ["whoami"]);
    let its = state().await.unwrap();
    let WayIn::SignedIn { who, .. } = its.way_in else {
        panic!("{its:?}")
    };
    assert_eq!(who.as_deref(), Some("dana@acme.dev"));
    let granted = sentry.seen.lock().unwrap().granted;
    assert_eq!(granted, 2, "the first had run out");

    let connector = whose();
    remote.app.ask(SignOut { connector }).await.unwrap();
    meh_testing::until(is_served, |count| *count == 0).await;
    let asked = remote.asks_sentry(thread, "tools/call", call).await;
    assert!(asked.is_err(), "{asked:?}");
    assert_eq!(sentry.seen.lock().unwrap().called.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_turn_goes_to_the_project_you_picked_in_sentry() {
    let sentry = Sentry::start().await;
    let elsewhere = Elsewhere {
        internet: sentry.internet(),
        apps: Apps {
            sentry: APP.to_owned(),
            ..Apps::default()
        },
        ..nowhere()
    };
    let remote = remote_in(Net::among(elsewhere).await).await;
    remote.net.works();
    remote.ready().await;
    remote.signs_in_to(&sentry).await;
    let extension: ExtensionId = SENTRY.parse().unwrap();
    let drawn_for = remote.net.gateway.index().state.drawn_for(extension);
    let drawn_for = drawn_for.unwrap();
    let reads = |path: &str| {
        let asked = ReadAccount {
            extension,
            url: format!("https://{path}"),
            drawn_for: drawn_for.clone(),
            most_requests: 20,
            within_ms: 30_000,
            max_pages: None,
        };
        remote.app.ask(asked)
    };
    let organizations = reads("sentry.io/api/0/organizations/").await.unwrap();
    let region = &organizations.json[0]["links"]["regionUrl"];
    assert_eq!(region, "https://us.sentry.io");
    let its = "us.sentry.io/api/0/organizations/acme/projects/";
    let projects = reads(its).await.unwrap();
    assert_eq!(projects.requests, 2, "the next page is at sentry.io");
    let projects = projects.json.as_array().unwrap().len();
    assert_eq!(projects, PROJECTS as usize);

    let click = ClickId::made_at(1);
    let kept = remote.net.gateway.index().state.extensions[SENTRY].clone();
    let asked = WriteToAccount {
        extension,
        drawn_for: drawn_for.clone(),
        mark: kept.mark,
        click,
        url: "https://us.sentry.io/api/0/teams/acme/shop/projects/".to_owned(),
        body: json!({"name": "shop-42"}),
    };
    let made = remote.app.ask(asked.clone()).await.unwrap();
    let json = json!({"id": "42", "slug": "shop-42"});
    assert_eq!(made, Written::Answered { status: 201, json });
    let again = remote.app.ask(asked).await.unwrap_err();
    assert!(again.to_string().contains("one change"), "{again}");

    let asked = SendThreadsTo {
        extension,
        drawn_for: drawn_for.clone(),
        url: "https://us.sentry.io/api/0/projects/acme/42/keys/?status=active".to_owned(),
        pointer: "/0/dsn/public".to_owned(),
        label: "shop-42".to_owned(),
        value: json!({"project": "42"}),
        click: Some(click),
    };
    remote.app.ask(asked).await.unwrap();
    let goes_to = remote.net.gateway.index().state.threads_go_to();
    assert!(matches!(goes_to, Some(GoesTo::Extension { id, .. }) if id == extension));
    let thread = remote.start("One").await;
    let traces = async || sentry.seen.lock().unwrap().traces.clone();
    let traces = meh_testing::until(traces, |all| !all.is_empty()).await;
    let its = thread.to_string();
    let names_it = traces[0]
        .windows(its.len())
        .any(|part| part == its.as_bytes());
    assert!(names_it, "an agent finds it by its ID in meh");
    let says_whose = traces[0].windows(7).any(|part| part == b"user.id");
    assert!(says_whose);
    let says_who = traces[0].windows(8).any(|part| part == b"acme.dev");
    assert!(!says_who, "only the ID goes along");
}
