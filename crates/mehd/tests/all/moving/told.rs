use super::*;
use meh_link::api::{
    connectors::SetConnectorKey,
    devices::{GetDebugReport, GetReport},
};
use std::sync::{Arc, Mutex};

const SECRET: &str = "hush-4f2a-hush";

struct Sentry {
    got: Arc<Mutex<Vec<u8>>>,
    address: String,
}

impl Sentry {
    async fn start() -> Self {
        let got = Arc::new(Mutex::new(vec![]));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0));
        let listener = listener.await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let kept = got.clone();
        let keeps = move |body: axum::body::Bytes| async move {
            kept.lock().unwrap().extend_from_slice(&body);
            "{}"
        };
        let app = axum::Router::new().fallback(keeps);
        tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        let address = format!("http://meh@localhost:{port}/1");
        Self { got, address }
    }

    fn heard(&self, what: &str) -> bool {
        let got = self.got.lock().unwrap();
        got.windows(what.len()).any(|it| it == what.as_bytes())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_is_only_in_the_gateways_database() {
    let sentry = Sentry::start().await;
    let mut net = Net::new().await;
    let app = net.app.clone();
    for computer in [&mut net.atlas, &mut net.gpu, &mut net.laptop] {
        computer.stop();
        computer.traces_to = Some(sentry.address.clone());
        computer.run(&[]);
    }
    linked(&app, &[&net.atlas, &net.gpu, &net.laptop]).await;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    let id = net.with_secret().await;

    let index = app.ask(GetIndex::OURS).await.unwrap();
    let connector = *index.state.connectors.keys().next().unwrap();
    let sets = async |value: &str| {
        app.ask(SetConnectorKey {
            connector,
            name: "TOKEN".into(),
            value: Hidden(value.to_owned()),
        })
        .await
    };
    sets(SECRET).await.unwrap();
    let too_long = sets(&SECRET.repeat(2000)).await.unwrap_err();
    assert!(too_long.to_string().contains("16 KB"), "{too_long}");
    let database = rusqlite::Connection::open(net.atlas.home.join("gateway.db")).unwrap();
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON secrets
                  BEGIN SELECT RAISE(ABORT, 'disk full'); END";
    database.execute_batch(refuse).unwrap();
    let refused = sets(&format!("{SECRET}-too")).await.unwrap_err();
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    drop(database);
    assert!(net.atlas.keeps(SECRET));

    let name = "the last one".to_owned();
    let of = Named::Project(id);
    change(&app, [Asks::Set(Change::Name { of, name })]).await;
    let mut said = format!("{too_long} {refused} {refused:?}");
    while !said.contains("the last one") {
        said += &serde_json::to_string(&news.next().await.unwrap()).unwrap();
    }
    let report = app.ask(GetDebugReport {}).await.unwrap();
    assert!(report.contains("mehd"), "{report}");
    said += &report;
    for computer in [&net.atlas, &net.gpu] {
        let device = computer.device();
        said += &json!(app.ask(GetReport { device }).await.unwrap()).to_string();
    }
    said += &json!(app.ask(GetIndex::OURS).await.unwrap()).to_string();
    said += &json!(app.ask(GetLog::default()).await.unwrap()).to_string();
    assert!(said.contains("set TOKEN for docs"), "it says who set it");
    assert!(!said.contains(SECRET));

    let heard = async || sentry.heard("/secrets");
    meh_testing::until(heard, |heard| *heard).await;
    assert!(!sentry.heard(SECRET));

    let holds = net.atlas.files_with(SECRET);
    let database = net.atlas.home.join("gateway.db");
    let is_the_database = |file: &PathBuf| file.with_extension("db") == database;
    assert!(
        !holds.is_empty() && holds.iter().all(is_the_database),
        "{holds:?}"
    );
    for computer in [&net.gpu, &net.laptop] {
        assert_eq!(computer.files_with(SECRET), NOWHERE);
    }

    sets("another").await.unwrap();
    let left = async || net.atlas.files_with(SECRET);
    meh_testing::until(left, |left| left.is_empty()).await;
}
