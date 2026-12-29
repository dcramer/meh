use super::*;
use crate::place::now_ms;
use axum::{extract::State, routing::get};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const RESETS_IN: u64 = 6000;
const ITS_FILE: &str = "signed-in/auth.json";

struct Plan {
    service: Arc<Service>,
    used: AtomicU64,
    resets_at: u64,
}

impl Plan {
    fn windows(&self) -> [(&'static str, u64, u64); 2] {
        [
            ("primary", self.used.load(Relaxed), 300),
            ("secondary", 40, 7 * 24 * 60),
        ]
    }

    fn left(&self) -> Value {
        let windows = self.windows().map(|(name, used, minutes)| {
            let window = json!({"used_percent": used, "limit_window_seconds": minutes * 60,
                "reset_after_seconds": RESETS_IN, "reset_at": self.resets_at});
            (format!("{name}_window"), window)
        });
        let mut left = json!(BTreeMap::from(windows));
        left["allowed"] = json!(true);
        left["limit_reached"] = json!(false);
        json!({"plan_type": "pro", "rate_limit": left})
    }

    async fn answers(&self, headers: HeaderMap, asked: Value) -> Response {
        let is_out = self.used.load(Relaxed) >= 100;
        let mut answer = match is_out {
            true => {
                let why = json!({"type": "usage_limit_reached", "message": "out",
                    "plan_type": "pro", "resets_at": self.resets_at});
                (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": why}))).into_response()
            }
            false => {
                let service = &self.service;
                service.answers(Api::Responses, headers, asked).await
            }
        };
        for (name, used, minutes) in self.windows() {
            let its = [
                ("used-percent", used),
                ("window-minutes", minutes),
                ("reset-at", self.resets_at),
            ];
            for (what, is) in its {
                let header = format!("x-codex-{name}-{what}");
                let header = header.parse::<axum::http::HeaderName>().unwrap();
                answer.headers_mut().insert(header, is.into());
            }
        }
        answer
    }
}

async fn serves_a_plan(plan: Arc<Plan>) -> SocketAddr {
    let account = json!({"accounts": [{"id": "a1", "workspace_backend_origin": "https://chatgpt.com",
        "account_routing_override": "NO_CONSTRAINT"}]});
    let left = |State(plan): State<Arc<Plan>>| async move { Json(plan.left()) };
    let answers = |State(plan): State<Arc<Plan>>, headers, Json(asked)| async move {
        plan.answers(headers, asked).await
    };
    let over_http = async || StatusCode::UPGRADE_REQUIRED;
    let router = Router::new()
        .route(
            "/backend-api/wham/accounts/check",
            get(async || Json(account)),
        )
        .route("/backend-api/wham/usage", get(left))
        .route("/v1/responses", post(answers).get(over_http))
        .with_state(plan);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    at
}

fn signed_in_as(name: &str) -> String {
    let part = |its: Value| URL_SAFE_NO_PAD.encode(its.to_string());
    let email = format!("{name}@acme.dev");
    let account = json!({"chatgpt_plan_type": "pro", "chatgpt_account_id": "a1",
        "chatgpt_user_id": name});
    let claims = json!({"email": email, "exp": now_ms() / 1000 + 86400,
        "https://api.openai.com/auth": account});
    let token = [
        json!({"alg": "none", "typ": "JWT"}),
        claims,
        json!("unsigned"),
    ];
    let token = token.map(part).join(".");
    let tokens = json!({"id_token": token, "access_token": token, "refresh_token": "none",
        "account_id": "a1"});
    json!({"auth_mode": "chatgpt", "tokens": tokens, "last_refresh": "2999-01-01T00:00:00Z"})
        .to_string()
}

fn codex() -> Agent {
    let here = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).to_path_buf();
    let fetched = here.join("../../agents/node_modules/@openai/codex-linux-x64/vendor");
    let program = fetched.join("x86_64-unknown-linux-musl/bin/codex");
    Agent {
        adapter: here.join("tests/all/adapted/codex.mjs"),
        program: program.canonicalize().unwrap(),
        api: Api::Responses,
        always_has_tools: true,
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_does_all_that_meh_asks_of_an_agent() {
    codex().passes().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_in_a_sandbox_through_its_adapter() {
    needs_a_sandbox().await;
    codex().works_in_a_sandbox().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_on_a_plan_until_its_used_up() {
    let agent = codex();
    let mut place = Place::of(&agent).await;
    let resets_at = now_ms() / 1000 + RESETS_IN;
    let plan = Arc::new(Plan {
        service: place.service.clone(),
        used: 12.into(),
        resets_at,
    });
    let at = serves_a_plan(plan.clone()).await;
    let settings = format!(
        "chatgpt_base_url = 'http://{at}/backend-api/'\nopenai_base_url = 'http://{at}/v1'\n\
         [features]\nenable_request_compression = false\n"
    );
    place.folder.write("kept/config.toml", settings);
    place.folder.write(ITS_FILE, signed_in_as("dana"));
    let dana = Account::Subscription {
        email: Some("dana@acme.dev".to_owned()),
        plan: Some("pro".to_owned()),
        organization: None,
    };
    place.account = Some(dana.clone());
    let left = |all: &[Reading]| {
        let left = all.iter().map(|its| {
            assert!(its.is_general() && its.resets_at_ms == Some(resets_at * 1000));
            (its.window.clone(), its.left_percent(0).unwrap())
        });
        left.collect::<BTreeMap<_, _>>()
    };
    let expected = |used: f64| {
        let all = [("5-hour", 100.0 - used), ("week", 60.0)];
        BTreeMap::from(all.map(|(window, left)| (window.to_owned(), left)))
    };

    let probing = place.probes().await;
    let probe = &probing.probe;
    assert_eq!(probe.who().await, Ok(Some(dana)));
    assert_eq!(
        left(&probe.limits().await.unwrap().unwrap()),
        expected(12.0)
    );
    let models = probe.models().await.unwrap();
    assert_eq!(models.iter().filter(|its| its.is_default).count(), 1);
    probing.end().await;

    let mut talks = place.starts(None).await;
    talks.turn("m1", "hello").await;
    assert_eq!(left(&talks.left), expected(12.0));

    plan.used.store(100, Relaxed);
    talks.sends("m2", "and now").await;
    assert_eq!(talks.turn_ends().await, TurnEnd::Interrupted);
    assert_eq!(left(&talks.left), expected(100.0));
    let pauses = talks.said.iter().filter_map(|it| match it {
        DurableOutput::Event(EventKind::Paused {
            window,
            until_ms,
            auto_resume: true,
            tries_again: false,
            ..
        }) => Some((window.as_str(), *until_ms)),
        _ => None,
    });
    let pauses: Vec<_> = pauses.collect();
    assert_eq!(pauses, [("5-hour", resets_at * 1000)]);

    plan.used.store(3, Relaxed);
    talks.turn("m3", "go on").await;
    talks.closes().await;

    place.folder.write(ITS_FILE, signed_in_as("sam"));
    let as_sam = place.tries_to_start(Some(&talks.id)).await;
    assert!(matches!(as_sam, StartResult::NotSignedIn));
    std::fs::remove_file(place.folder.join(ITS_FILE)).unwrap();
    let as_nobody = place.tries_to_start(Some(&talks.id)).await;
    assert!(matches!(as_nobody, StartResult::NotSignedIn));
}
