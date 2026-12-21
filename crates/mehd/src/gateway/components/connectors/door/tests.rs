use super::*;
use crate::gateway::bench::{
    Bench, Worker,
    acme::{Acme, package},
    project, with_a_thread,
};
use axum::{
    body::Body,
    http::{HeaderName, Method},
};
use meh_link::api::{Report, extensions::RunsOn, members::RemoveDevice, settings::Change};
use meh_proto::extension::Package;
use serde_json::Value;

const THINGS: &str = "https://acme.dev/things";

struct Runs {
    acme: Acme,
    worker: DeviceId,
    link: u64,
    asks: AskThroughDoor,
    bench: Bench,
}

fn with_commands(version: &str, change: impl FnOnce(&mut Value)) -> Package {
    package(|ours| {
        ours["api"] = json!(3);
        let get = json!({"linux-x64": {"url": "https://acme.dev/acme", "sha256": "0a".repeat(32)}});
        ours["commands"] = json!({"acme": {"version": version, "get": get}});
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

impl Runs {
    async fn begins() -> Self {
        Self::with(with_commands("1.0.0", |_| ())).await
    }

    async fn with(package: Package) -> Self {
        let (acme, bench) = Acme::opens().await;
        let mark = mark(&package);
        acme.keeps(package);
        let (worker, link, thread) = with_a_thread(&bench);
        let its = bench.gateway.index().threads[&thread].project;
        bench.gateway.set(project(its, "api")).unwrap();
        acme.signs_in().await;
        let asks = AskThroughDoor {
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
            asks,
            bench,
        }
    }

    async fn sends(&self, method: Method, url: &str, headers: &[(&str, &str)]) -> (u16, String) {
        let answer = self.carries(self.worker, method, url, headers);
        let answer = meh_testing::soon(answer).await;
        let status = answer.status().as_u16();
        let said = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
        let said = String::from_utf8(said.unwrap().into()).unwrap();
        (status, said.trim().to_owned())
    }

    fn carries(
        &self,
        worker: DeviceId,
        method: Method,
        url: &str,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Response> + Send + use<> {
        self.carries_with(worker, method, url, headers, String::new())
    }

    fn carries_with(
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
        let errand = ThroughDoor {
            asked: AskThroughDoor {
                url: url.to_owned(),
                ..self.asks.clone()
            },
            method,
            headers: headers.iter().map(named).collect(),
            body: Body::from(body),
        };
        carry(self.acme.gateway.clone(), worker, None, errand)
    }

    async fn gets(&self, url: &str) -> (u16, String) {
        self.sends(Method::GET, url, &[]).await
    }

    fn whose(&self) -> Whose {
        Whose::Extension(self.acme.id)
    }

    fn loses_the_thread(&self) {
        let thread = self.asks.thread;
        let gone = vec![Report::ThreadGone { thread }];
        let gateway = &self.bench.gateway;
        gateway.report(self.worker, self.link, gone).unwrap();
    }

    fn kept(&self) -> Vec<Call> {
        let whose = self.whose();
        let read = |db: &rusqlite::Connection| Ok(connector_calls::of(db, whose, 9)?);
        let gateway = &self.bench.gateway;
        gateway.with(|core| core.view().read(read).unwrap())
    }
}

#[tokio::test]
async fn the_gateway_adds_the_token_and_nobody_gets_to_see_it() {
    let runs = Runs::begins().await;
    let says = json!({"you": "sent access-1"});
    runs.acme.says(
        THINGS,
        200,
        Some("<https://acme.dev/things?at=access-1>"),
        says,
    );
    let headers = [("authorization", "Bearer key"), ("cookie", "key")];
    let answer = runs.carries(runs.worker, Method::GET, THINGS, &headers);
    let answer = meh_testing::soon(answer).await;
    assert_eq!(
        answer.headers()["link"],
        "<https://acme.dev/things?at=********>"
    );
    assert!(answer.headers().contains_key(FROM_THE_SERVICE));
    let said = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
    assert_eq!(said.unwrap(), r#"{"you":"sent ********"}"#);
    runs.acme
        .says("https://eu.acme.dev/a", 404, None, "no such thing");
    let missing = (404, "no such thing".to_owned());
    assert_eq!(runs.gets("https://eu.acme.dev/a").await, missing);
    let sent = runs.acme.asked().into_iter();
    let sent: Vec<_> = sent.map(|it| it.authorization.unwrap()).collect();
    assert_eq!(sent, ["Bearer access-1", "Acme-Bearer access-1"]);
}

#[tokio::test]
async fn a_token_sent_as_a_password_is_hidden_in_both_forms() {
    let runs = Runs::with(with_commands("1.0.0", |ours| {
        ours["account"]["hosts"]["acme.dev"] = json!("Basic you");
    }));
    let runs = runs.await;
    let encoded = "eW91OmFjY2Vzcy0x";
    let says = format!("Basic {encoded} is access-1");
    runs.acme.says(THINGS, 200, None, says);
    let hidden = "Basic **************** is ********".to_owned();
    assert_eq!(runs.gets(THINGS).await, (200, hidden));
    let sent = runs.acme.asked().pop().unwrap();
    assert_eq!(sent.authorization, Some(format!("Basic {encoded}")));
}

#[tokio::test]
async fn it_goes_to_the_hosts_of_the_account_and_never_to_the_servers() {
    let mut package = with_commands("1.0.0", |ours| {
        ours["account"]["hosts"]["mcp.acme.dev"] = json!("Bearer");
    });
    let servers =
        json!({"mcpServers": {"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}}});
    package.files = [("mcp.json".to_owned(), servers.to_string().into())].into();
    let runs = Runs::with(package).await;
    let state = runs.acme.gateway.index().state;
    let kept = &state.extensions[runs.acme.id.as_str()];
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
        let (status, why) = runs.gets(url).await;
        assert_eq!(status, 403, "{url}");
        assert!(why.ends_with("isn't behind acme's sign-in"), "{url}: {why}");
    }
    assert!(runs.acme.asked().is_empty());
}

#[tokio::test]
async fn only_the_device_with_that_thread_gets_through() {
    let runs = Runs::begins().await;
    let another = Worker::joins(&runs.acme.gateway, 3).id;
    let asked = runs.carries(another, Method::GET, THINGS, &[]);
    let refused = meh_testing::soon(asked).await;
    assert_eq!(refused.status(), 403);
    assert!(!refused.headers().contains_key(FROM_THE_SERVICE));
    assert!(runs.acme.asked().is_empty());
}

#[tokio::test]
async fn a_run_ends_with_what_it_was_opened_for() {
    let refused = |why: &str| (403, why.to_owned());
    let runs = Runs::with(with_a_program()).await;
    runs.acme.says(THINGS, 200, None, "all");
    let runs_on = |runs_on| {
        let extension = runs.acme.id.to_string();
        let change = Change::ExtensionRunsOn { extension, runs_on };
        runs.bench.gateway.set(change).unwrap();
    };
    let devices = [].into();
    runs_on(RunsOn::Only { devices });
    assert_eq!(
        runs.gets(THINGS).await,
        refused("acme isn't for this device in meh")
    );
    assert!(runs.acme.asked().is_empty());
    runs_on(RunsOn::Every);
    assert_eq!(runs.gets(THINGS).await, (200, "all".to_owned()));

    let runs = Runs::begins().await;
    runs.acme.says(THINGS, 200, None, "all");
    assert_eq!(runs.gets(THINGS).await.0, 200);
    runs.acme.turned(false);
    assert_eq!(
        runs.gets(THINGS).await,
        refused("Acme is turned off in meh")
    );
    runs.acme.turned(true);
    assert_eq!(runs.gets(THINGS).await, refused(CHANGED));

    let runs = Runs::begins().await;
    runs.acme.signs_out().await;
    assert_eq!(
        runs.gets(THINGS).await,
        refused("Acme is signed out in meh. Sign in under Settings > Extensions")
    );
    runs.acme.signs_in().await;
    assert_eq!(runs.gets(THINGS).await, refused(CHANGED));

    let runs = Runs::begins().await;
    runs.acme.keeps(with_commands("1.0.1", |_| ()));
    assert_eq!(runs.gets(THINGS).await, refused(CHANGED));
    runs.acme.removes();
    assert_eq!(
        runs.gets(THINGS).await,
        refused("acme was removed from meh")
    );
    assert!(runs.acme.asked().is_empty());
}

#[tokio::test]
async fn what_waits_for_an_answer_is_refused_as_soon_as_it_may_not() {
    let ends: [fn(&Runs); 5] = [
        |runs| runs.acme.turned(false),
        |runs| runs.acme.removes(),
        |runs| {
            let device = runs.worker;
            runs.bench.gateway.set(RemoveDevice { device }).unwrap();
        },
        |runs| runs.bench.gateway.hold("laptop").unwrap(),
        |runs| runs.loses_the_thread(),
    ];
    for end in ends {
        let runs = Runs::begins().await;
        runs.acme.asked();
        runs.acme.holds_its_answers();
        let waits = runs.carries(runs.worker, Method::POST, THINGS, &[]);
        let waits = tokio::spawn(waits);
        runs.acme.is_asked_for(THINGS).await;
        end(&runs);
        let answer = meh_testing::soon(waits).await.unwrap();
        assert_eq!(answer.status(), 403);
        assert_eq!(runs.acme.asked().len(), 1, "nothing is repeated");
    }
}

#[tokio::test]
async fn a_service_that_wants_a_new_sign_in_says_so() {
    let runs = Runs::begins().await;
    runs.acme.says(THINGS, 401, None, "invalid token");
    let why = "acme.dev doesn't accept your sign-in. Run it again, or sign in to it again in meh";
    assert_eq!(runs.gets(THINGS).await, (403, why.to_owned()));
    let is_over = async || {
        let gateway = &runs.acme.gateway;
        let its = gateway.with(|core| sign_ins::of(&core.view(), runs.whose()));
        its.unwrap().is_over
    };
    let ends = meh_testing::until(is_over, |is_over| *is_over);
    runs.acme.while_it_works(ends).await;
    let why = "acme.dev wants you to sign in to it again in meh";
    assert_eq!(runs.gets(THINGS).await, (403, why.to_owned()));
}

#[tokio::test]
async fn an_account_that_expired_meanwhile_is_renewed_and_then_used() {
    let runs = Runs::begins().await;
    runs.acme.says(THINGS, 200, None, "all");
    runs.acme.renews();
    runs.acme.signs_in_for(0).await;
    runs.acme.grants_for(9999);
    let runs = Runs {
        asks: AskThroughDoor {
            opened_for: runs.acme.drawn_for(),
            ..runs.asks.clone()
        },
        ..runs
    };
    let gets = runs.acme.while_it_works(runs.gets(THINGS)).await;
    assert_eq!(gets, (200, "all".to_owned()));
    let sent = runs.acme.asked().pop().unwrap();
    assert_eq!(sent.authorization.unwrap(), "Bearer access-3");
}

#[tokio::test]
async fn an_answer_the_token_could_hide_in_is_refused() {
    let runs = Runs::begins().await;
    let encoded = |how| Some(("content-encoding", how));
    runs.acme.says_with(THINGS, 200, encoded("gzip"), "packed");
    let why = "acme.dev answered in a form meh can't check";
    assert_eq!(runs.gets(THINGS).await, (502, why.to_owned()));
    runs.acme.says_with(THINGS, 200, encoded("Identity"), "all");
    assert_eq!(runs.gets(THINGS).await, (200, "all".to_owned()));
}

#[tokio::test]
async fn what_a_command_changed_is_in_the_list_of_calls() {
    let runs = Runs::begins().await;
    runs.acme.says(THINGS, 200, None, "ok");
    assert_eq!(runs.gets(THINGS).await.0, 200);
    assert_eq!(runs.kept(), []);
    assert_eq!(runs.sends(Method::PUT, THINGS, &[]).await.0, 200);
    assert_eq!(runs.sends(Method::PUT, THINGS, &[]).await.0, 200);
    let gone = "https://acme.dev/gone?secret=1";
    assert_eq!(runs.sends(Method::DELETE, gone, &[]).await.0, 404);
    let kept = runs.kept();
    let told = kept
        .iter()
        .map(|it| (&*it.did.tool, it.did.error.as_deref()));
    let told: Vec<_> = told.collect();
    let deleted = ("DELETE acme.dev/gone", Some("It answered 404"));
    assert_eq!(told, [deleted, ("PUT acme.dev/things", None)]);
    assert!(kept.iter().all(|it| it.thread == runs.asks.thread));
}

#[tokio::test]
async fn a_change_with_graphql_is_listed_by_its_name_and_a_question_isnt() {
    let runs = Runs::begins().await;
    let url = "https://acme.dev/graphql";
    runs.acme.says(url, 200, None, "ok");
    for query in ["{ viewer { login } }", "mutation { addComment { id } }"] {
        let asked = json!({"query": query}).to_string();
        let answer = runs.carries_with(runs.worker, Method::POST, url, &[], asked);
        assert_eq!(meh_testing::soon(answer).await.status(), 200);
    }
    let kept = runs.kept();
    let told: Vec<_> = kept.iter().map(|it| &*it.did.tool).collect();
    assert_eq!(told, ["addComment"]);
}
