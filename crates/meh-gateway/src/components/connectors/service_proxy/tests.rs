use super::*;
use crate::test_harness::{
    Bench, Worker,
    acme::{Acme, package},
    project, with_a_thread,
};
use axum::{
    body::Body,
    http::{HeaderName, Method},
};
use meh_link::api::{
    Report, connectors::Act, extensions::DeviceScope, members::RemoveDevice, settings::Change,
};
use meh_proto::extension::Package;
use serde_json::{Value, json};

const THINGS: &str = "https://acme.dev/things";

struct ProxyHarness {
    acme: Acme,
    worker: DeviceId,
    link: u64,
    target: CommandProxyRequest,
    bench: Bench,
}

fn with_commands(version: &str, change: impl FnOnce(&mut Value)) -> Package {
    package(|ours| {
        let get = json!({"linux-x64": {"url": "https://acme.dev/acme", "sha256": "0a".repeat(32)}});
        ours["account"]["commands"] = json!({"acme": {"version": version, "get": get}});
        change(ours);
    })
}

fn with_a_program() -> Package {
    let mut its = with_commands("1.0.0", |_| ());
    let servers = json!({"mcpServers": {"acme": {"command": "node"}}});
    let servers = servers.to_string().into();
    its.files.insert("mcp.json".to_owned(), servers);
    its
}

fn mark(package: &Package) -> String {
    let ours = ours_in(&package.manifest).unwrap();
    ours.commands["acme"].mark()
}

impl ProxyHarness {
    async fn start() -> Self {
        Self::with_package(with_commands("1.0.0", |_| ())).await
    }

    async fn with_package(package: Package) -> Self {
        let (acme, bench) = Acme::opens().await;
        let mark = mark(&package);
        acme.keeps(package);
        let (worker, link, thread) = with_a_thread(&bench);
        let project_id = bench.gateway.index().threads[&thread]
            .target
            .project()
            .unwrap();
        bench.gateway.set(project(project_id, "api")).unwrap();
        acme.signs_in().await;
        let target = CommandProxyRequest {
            thread,
            extension: acme.id,
            command: "acme".to_owned(),
            mark,
            opened_for: acme.drawn_for(),
            url: THINGS.to_owned(),
        };
        Self {
            acme,
            worker,
            link,
            target,
            bench,
        }
    }

    async fn send(&self, method: Method, url: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let response = self.proxy(self.worker, method, url, headers);
        let response = meh_testing::soon(response).await;
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
        let body = String::from_utf8(body.unwrap().into()).unwrap();
        (status, body.trim().to_owned())
    }

    fn proxy(
        &self,
        worker: DeviceId,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Response> + Send + use<> {
        self.proxy_with_body(worker, method, url, headers, String::new())
    }

    fn proxy_with_body(
        &self,
        worker: DeviceId,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> impl Future<Output = Response> + Send + use<> {
        let named = |(name, value): &(&str, &str)| {
            let name: HeaderName = name.parse().unwrap();
            (name, value.parse().unwrap())
        };
        let request = ServiceRequest {
            target: CommandProxyRequest {
                url: url.to_owned(),
                ..self.target.clone()
            },
            method,
            headers: headers.iter().map(named).collect(),
            body: Body::from(body),
        };
        proxy_request(self.acme.gateway.clone(), worker, None, request)
    }

    async fn get(&self, url: &str) -> (u16, String) {
        self.send(Method::GET, url, &[]).await
    }

    fn drop_thread(&self) {
        let thread = self.target.thread;
        let gone = vec![Report::ThreadGone { thread }];
        let gateway = &self.bench.gateway;
        gateway.report(self.worker, self.link, gone).unwrap();
    }
}

#[tokio::test]
async fn injects_token_and_redacts_it_from_response() {
    let harness = ProxyHarness::start().await;
    let says = json!({"you": "sent access-1"});
    harness.acme.says(
        THINGS,
        200,
        Some("<https://acme.dev/things?at=access-1>"),
        says,
    );
    let headers = [("authorization", "Bearer key"), ("cookie", "key")];
    let answer = harness.proxy(harness.worker, Method::GET, THINGS, &headers);
    let answer = meh_testing::soon(answer).await;
    assert_eq!(
        answer.headers()["link"],
        "<https://acme.dev/things?at=********>"
    );
    assert!(answer.headers().contains_key(FROM_THE_SERVICE));
    let said = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
    assert_eq!(said.unwrap(), r#"{"you":"sent ********"}"#);
    harness
        .acme
        .says("https://eu.acme.dev/a", 404, None, "no such thing");
    let missing = (404, "no such thing".to_owned());
    assert_eq!(harness.get("https://eu.acme.dev/a").await, missing);
    let sent = harness.acme.asked().into_iter();
    let sent: Vec<_> = sent.map(|it| it.authorization.unwrap()).collect();
    assert_eq!(sent, ["Bearer access-1", "Acme-Bearer access-1"]);
}

#[tokio::test]
async fn redacts_basic_auth_token_in_raw_and_encoded_forms() {
    let harness = ProxyHarness::with_package(with_commands("1.0.0", |ours| {
        ours["account"]["hosts"]["acme.dev"] = json!("Basic you");
    }));
    let harness = harness.await;
    let encoded = "eW91OmFjY2Vzcy0x";
    let says = format!("Basic {encoded} is access-1");
    harness.acme.says(THINGS, 200, None, says);
    let hidden = "Basic **************** is ********".to_owned();
    assert_eq!(harness.get(THINGS).await, (200, hidden));
    let sent = harness.acme.asked().pop().unwrap();
    assert_eq!(sent.authorization, Some(format!("Basic {encoded}")));
}

#[tokio::test]
async fn allows_only_configured_account_hosts_and_rejects_mcp_server_host() {
    let mut package = with_commands("1.0.0", |ours| {
        ours["account"]["hosts"]["mcp.acme.dev"] = json!("Bearer");
    });
    let servers =
        json!({"mcpServers": {"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}}});
    package.files = [("mcp.json".to_owned(), servers.to_string().into())].into();
    let harness = ProxyHarness::with_package(package).await;
    let state = harness.acme.gateway.index().state;
    let kept = &state.extensions[harness.acme.id.as_str()];
    assert_eq!(kept.service.as_ref().unwrap().host(), "mcp.acme.dev");
    for url in [
        "https://mcp.acme.dev/mcp",
        "https://evil.dev/",
        "https://deep.eu.acme.dev/",
        "http://acme.dev/",
        "https://acme.dev:8443/",
        "https://you@acme.dev/",
        "https://acme.dev@evil.dev/",
        "https://127.0.0.1/",
        "file:///etc/passwd",
    ] {
        let (status, why) = harness.get(url).await;
        assert_eq!(status, 403, "{url}");
        assert!(why.ends_with("isn't behind acme's sign-in"), "{url}: {why}");
    }
    assert!(harness.acme.asked().is_empty());
}

#[tokio::test]
async fn rejects_requests_from_other_workers() {
    let harness = ProxyHarness::start().await;
    let another = Worker::joins(&harness.acme.gateway, 3).id;
    let asked = harness.proxy(another, Method::GET, THINGS, &[]);
    let refused = meh_testing::soon(asked).await;
    assert_eq!(refused.status(), 403);
    assert!(!refused.headers().contains_key(FROM_THE_SERVICE));
    assert!(harness.acme.asked().is_empty());
}

#[tokio::test]
async fn rejects_when_extension_assignment_project_sign_in_or_version_changes() {
    let refused = |why: &str| (403, why.to_owned());
    let harness = ProxyHarness::with_package(with_a_program()).await;
    harness.acme.says(THINGS, 200, None, "all");
    let runs_on = |runs_on| {
        let extension = harness.acme.id.to_string();
        let from = harness
            .bench
            .gateway
            .index()
            .state
            .runs_on(&extension)
            .clone();
        let change = Change::RunExtensionOn {
            extension,
            from,
            runs_on,
        };
        harness.bench.gateway.set(change).unwrap();
    };
    runs_on(DeviceScope::only([]));
    assert_eq!(
        harness.get(THINGS).await,
        refused("acme isn't for this device in meh")
    );
    assert!(harness.acme.asked().is_empty());
    runs_on(DeviceScope::EVERY);
    assert_eq!(harness.get(THINGS).await, (200, "all".to_owned()));

    let harness = ProxyHarness::start().await;
    harness.acme.says(THINGS, 200, None, "all");
    assert_eq!(harness.get(THINGS).await.0, 200);
    harness.acme.turned(false);
    assert_eq!(
        harness.get(THINGS).await,
        refused("Acme was removed from meh")
    );
    harness.acme.turned(true);
    harness.acme.signs_in().await;
    assert_eq!(harness.get(THINGS).await, refused(CHANGED));

    let harness = ProxyHarness::start().await;
    harness.acme.says(THINGS, 200, None, "all");
    let gateway = &harness.bench.gateway;
    let project = gateway.index().threads[&harness.target.thread]
        .target
        .project()
        .unwrap();
    let turns = |on| {
        let whose = harness.acme.id.into();
        let change = Change::UseInProject { whose, project, on };
        gateway.set(change).unwrap();
    };
    turns(false);
    let why = "acme is turned off for this project in meh. Change that under Settings > Extensions";
    assert_eq!(harness.get(THINGS).await, refused(why));
    assert!(harness.acme.asked().is_empty());
    turns(true);
    assert_eq!(harness.get(THINGS).await, (200, "all".to_owned()));

    let harness = ProxyHarness::start().await;
    harness.acme.signs_out().await;
    assert_eq!(
        harness.get(THINGS).await,
        refused("Acme is signed out in meh. Sign in under Settings > Extensions")
    );
    harness.acme.signs_in().await;
    assert_eq!(harness.get(THINGS).await, refused(CHANGED));

    let harness = ProxyHarness::start().await;
    harness.acme.keeps(with_commands("1.0.1", |_| ()));
    assert_eq!(harness.get(THINGS).await, refused(CHANGED));
    harness.acme.removes();
    assert_eq!(
        harness.get(THINGS).await,
        refused("acme was removed from meh")
    );
    assert!(harness.acme.asked().is_empty());
}

#[tokio::test]
async fn aborts_in_flight_request_when_access_is_revoked() {
    let ends: [fn(&ProxyHarness); 5] = [
        |harness| harness.acme.turned(false),
        |harness| harness.acme.removes(),
        |harness| {
            let device = harness.worker;
            harness.bench.gateway.set(RemoveDevice { device }).unwrap();
        },
        |harness| harness.bench.gateway.freeze("laptop").unwrap(),
        |harness| harness.drop_thread(),
    ];
    for end in ends {
        let harness = ProxyHarness::start().await;
        harness.acme.asked();
        harness.acme.holds_its_answers();
        let waits = harness.proxy(harness.worker, Method::POST, THINGS, &[]);
        let waits = tokio::spawn(waits);
        harness.acme.is_asked_for(THINGS).await;
        end(&harness);
        let answer = meh_testing::soon(waits).await.unwrap();
        assert_eq!(answer.status(), 403);
        assert_eq!(harness.acme.asked().len(), 1, "nothing is repeated");
    }
}

#[tokio::test]
async fn reports_unauthorized_upstream_and_marks_sign_in_needed() {
    let harness = ProxyHarness::start().await;
    harness.acme.says(THINGS, 401, None, "invalid token");
    let why = "acme.dev doesn't accept your sign-in. Run it again, or sign in to it again in meh";
    assert_eq!(harness.get(THINGS).await, (403, why.to_owned()));
    let asks_for_a_sign_in = || {
        let its = &harness.acme.gateway.index().services[harness.acme.id.as_str()];
        its.can.contains(&Act::SignIn)
    };
    assert!(asks_for_a_sign_in());
    harness.acme.says(THINGS, 200, None, "all");
    assert_eq!(harness.get(THINGS).await, (200, "all".to_owned()));
    assert!(!asks_for_a_sign_in());
}

#[tokio::test]
async fn renews_expired_sign_in_before_forwarding() {
    let harness = ProxyHarness::start().await;
    harness.acme.says(THINGS, 200, None, "all");
    harness.acme.renews();
    harness.acme.signs_in_for(0).await;
    harness.acme.grants_for(9999);
    let harness = ProxyHarness {
        target: CommandProxyRequest {
            opened_for: harness.acme.drawn_for(),
            ..harness.target.clone()
        },
        ..harness
    };
    let gets = harness.acme.while_it_works(harness.get(THINGS)).await;
    assert_eq!(gets, (200, "all".to_owned()));
    let sent = harness.acme.asked().pop().unwrap();
    assert_eq!(sent.authorization.unwrap(), "Bearer access-3");
}

#[tokio::test]
async fn rejects_compressed_upstream_responses() {
    let harness = ProxyHarness::start().await;
    let encoded = |how| Some(("content-encoding", how));
    harness
        .acme
        .says_with(THINGS, 200, encoded("gzip"), "packed");
    let why = "acme.dev answered in a form meh can't check";
    assert_eq!(harness.get(THINGS).await, (502, why.to_owned()));
    harness
        .acme
        .says_with(THINGS, 200, encoded("Identity"), "all");
    assert_eq!(harness.get(THINGS).await, (200, "all".to_owned()));
}

#[tokio::test]
async fn forwards_large_request_body_intact() {
    let harness = ProxyHarness::start().await;
    let url = "https://acme.dev/graphql";
    harness.acme.says(url, 200, None, "ok");
    let sent = json!({"query": "mutation { a }", "variables": {"b": "c".repeat(2 * 1024 * 1024)}});
    let answer = harness.proxy_with_body(harness.worker, Method::POST, url, &[], sent.to_string());
    assert_eq!(meh_testing::soon(answer).await.status(), 200);
    let wrote = harness.acme.wrote();
    assert!(
        wrote == [(url.to_owned(), sent)],
        "it was changed on the way"
    );
}
