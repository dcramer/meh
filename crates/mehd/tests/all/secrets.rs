use crate::place::{Place, until_heard};
use axum::{Router, body::Bytes, routing::any};
use meh_link::{
    api::{Hidden, devices::GetDebugReport, exports::SetExport, threads::GiveSecret},
    shared::ExportTo,
};
use meh_proto::{event::EventKind, id::ThreadId, thread::Summary};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::net::TcpListener;

const VALUE: &str = "sk_test_everywhere_51d0a";

fn holds(bytes: &[u8]) -> bool {
    bytes
        .windows(VALUE.len())
        .any(|part| part == VALUE.as_bytes())
}

fn has_it(folder: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for one in std::fs::read_dir(folder).into_iter().flatten() {
        let path = one.unwrap().path();
        let Ok(kind) = path.symlink_metadata() else {
            continue;
        };
        if kind.is_dir() {
            found.extend(has_it(&path));
        } else if kind.is_file() && holds(&std::fs::read(&path).unwrap_or_default()) {
            found.push(path);
        }
    }
    found
}

type Traces = Arc<Mutex<Vec<Vec<u8>>>>;

async fn exported(traces: &Traces, tools: &[&str]) -> Vec<u8> {
    let all = async || traces.lock().unwrap().concat();
    let is_in = |all: &[u8], tool: &str| {
        let mut parts = all.windows(tool.len());
        parts.any(|part| part == tool.as_bytes())
    };
    meh_testing::until(all, |all| tools.iter().all(|tool| is_in(all, tool))).await
}

async fn collector() -> (String, Traces) {
    let traces = Arc::new(Mutex::new(vec![]));
    let heard = traces.clone();
    let takes = move |body: Bytes| {
        heard.lock().unwrap().push(body.to_vec());
        async {}
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(any(takes));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (address, traces)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_you_give_is_in_its_file_and_nowhere_else() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    place.stop();
    place.start_with(&[("MEH_LOG", "trace")]);
    place
        .until("meh status", |said| said.out.contains("Listening"))
        .await;
    let (address, traces) = collector().await;
    let to = ExportTo::OpenTelemetry {
        address,
        header: None,
    };
    let export = SetExport { to, key: None };
    place.person().ask(export).await.unwrap();

    let thread = place.start_a_thread("Take payments", "Payments").await;
    place.until_in_a_turn(thread).await;
    let own = place.key_of_the_last_thread();
    let wants = json!({"name": "STRIPE_KEY", "why": "To try a payment."});
    for (key, odd, why) in [
        ("name", json!("../KEY"), "letters, digits and _"),
        ("minutes", json!(1441), "1 to 1440 minutes"),
        ("minutes", json!(0), "1 to 1440 minutes"),
    ] {
        let mut asks = wants.clone();
        asks[key] = odd;
        let refused = place.use_tool(&own, "user_secret", asks);
        assert!(refused.contains(why), "{refused}");
    }
    let asked: serde_json::Value =
        serde_json::from_str(&place.use_tool(&own, "user_secret", wants)).unwrap();
    assert_eq!(asked["asked"], true);
    assert_eq!(asked["next"], "end_turn");
    let asks = |summary: &Summary| summary.secret.is_some();
    place.ends_its_turn(thread, &own).await;
    let request = place.until_thread(thread, asks).await.secret.unwrap();
    exported(&traces, &["user_secret", "thread_send"]).await;
    traces.lock().unwrap().clear();
    assert_eq!(request.minutes, 60);
    let request = request.id;

    let give = async |value: Option<&str>| {
        let value = value.map(|value| Hidden(value.to_owned()));
        let asked = GiveSecret {
            thread,
            request,
            value,
        };
        place.person().ask(asked).await
    };
    for _ in ["once", "again"] {
        give(Some(VALUE)).await.unwrap();
    }
    assert!(give(Some("sk_other")).await.is_err());
    let path = kept(&place, thread);
    until_heard(&place, &path.display().to_string(), 1).await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), VALUE);

    place.until_in_a_turn(thread).await;
    let own = place.key_of_the_last_thread();
    place.ends_its_turn(thread, &own).await;
    assert!(!holds(&exported(&traces, &["thread_send"]).await));

    let report = place.person().ask(GetDebugReport {}).await.unwrap();
    assert!(report.contains("Latest from the log:"), "{report}");
    assert!(!holds(report.as_bytes()));
    let events = place.events(thread).await;
    let given = |kind: &EventKind| matches!(kind, EventKind::SecretGiven { .. });
    assert_eq!(events.iter().filter(|event| given(&event.kind)).count(), 1);
    assert!(!holds(format!("{events:?}").as_bytes()));
    assert_eq!(has_it(&place.folder), std::slice::from_ref(&path));

    place.archive(thread).await;
    assert_eq!(has_it(&place.folder), Vec::<PathBuf>::new());
    assert!(give(Some(VALUE)).await.is_err());
    place.stop();
    assert_eq!(has_it(&place.folder), Vec::<PathBuf>::new());
}

fn kept(place: &Place, thread: ThreadId) -> PathBuf {
    let files = place.folder.join("home/.meh/files");
    files.join(thread.to_string()).join("secrets/STRIPE_KEY")
}
