use meh_daemon_common::home::Home;
use meh_link::release::Version;
use meh_proto::id::ThreadId;
use mehd::runner::{
    CallContext, HostCall, TelemetryConfig, TelemetryEndpoint, TerminalSpec, TokenBundle,
    client::Runners,
    server::{self, runner_socket},
    starting::{New, Starts},
    transport::Connection,
    wire::{AttachRequest, PROTOCOL_VERSION, RunnerReply, RunnerRequest},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::Duration,
};
use tokio::{net::UnixStream, sync::Notify};

struct SilentHost;

impl HostCall for SilentHost {
    fn call(&self, _: ThreadId, _: CallContext, _: String, _: Value) -> mehd::adapter::Work<Value> {
        Box::pin(async { Value::Null })
    }
}

fn sentry_receiver() -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, told) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (mut got, mut part) = (vec![], [0; 4096]);
            loop {
                let read = stream.read(&mut part).unwrap_or(0);
                got.extend_from_slice(&part[..read]);
                let text = String::from_utf8_lossy(&got);
                let length = text
                    .to_lowercase()
                    .split_once("content-length: ")
                    .and_then(|(_, rest)| rest.lines().next()?.trim().parse::<usize>().ok());
                let body = text.find("\r\n\r\n").map(|at| got.len() - at - 4);
                if read == 0 || body.is_some_and(|body| Some(body) >= length) {
                    break;
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
            let _ = tell.send(String::from_utf8_lossy(&got).into_owned());
        }
    });
    (port, told)
}

fn report_error(label: &str) {
    let err = std::io::Error::other(format!("failed in {label}"));
    meh_telemetry::report!(err, "test error {label}");
}

#[tokio::test]
async fn runner_follows_diagnostics_redacted_names_and_signed_notice_over_connection() {
    let _telemetry = meh_telemetry::start("mehd-runner");
    let (built_in_port, built_in_rx) = sentry_receiver();
    let (notice_port, notice_rx) = sentry_receiver();
    meh_telemetry::testing::build_in(&format!("http://built@127.0.0.1:{built_in_port}/7"));
    let notice_dsn = format!("http://notice@127.0.0.1:{notice_port}/8");
    let install = meh_telemetry::Uuid::from_u128(0xdeadbeef);

    let dir = meh_testing::TestDir::new();
    let home = Home(dir.to_path_buf());
    let stop = Arc::new(Notify::new());
    let stop_runner = stop.clone();
    let serve_home = home.clone();
    let runner_task = tokio::spawn(async move {
        server::serve(
            &serve_home,
            "t001".to_owned(),
            PathBuf::from("mehd"),
            Version::own(),
            Duration::from_secs(60),
            stop_runner.notified(),
        )
        .await
        .unwrap();
    });
    let sock = runner_socket(&home.0.join("run"), "t001");
    meh_testing::until(async || sock.exists(), |exists| *exists).await;

    report_error("before-begin");
    meh_telemetry::leaving();
    assert!(built_in_rx.try_recv().is_err());

    let runners = Runners::new(home.clone(), PathBuf::from("mehd"), Arc::new(SilentHost));
    runners.attach_all(false).await.unwrap();
    runners
        .begin_all(
            BTreeMap::new(),
            TokenBundle::default(),
            Some(TelemetryConfig {
                share: true,
                install: Some(install),
                endpoint: TelemetryEndpoint::BuiltIn,
                redacted_names: Some(vec!["ApolloSecret".to_owned(), "RigZero".to_owned()]),
            }),
        )
        .await;

    report_error("ApolloSecret on RigZero");
    let report = meh_testing::next_from(&built_in_rx);
    assert!(report.contains("/api/7/envelope/"), "{report}");
    assert!(report.contains("test error [name] on [name]"), "{report}");
    assert!(!report.contains("ApolloSecret"), "{report}");
    assert!(!report.contains("RigZero"), "{report}");
    assert!(
        report.contains(&format!(r#""user":{{"id":"{install}"}}"#)),
        "{report}"
    );

    {
        let span = tracing::info_span!(
            target: "mehd",
            "invoke_agent",
            sentry.op = "gen_ai.invoke_agent",
            sentry.name = "invoke_agent Codex",
            sentry.trace = "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-1",
            gen_ai.request.model = "gpt-5",
        );
        let _entered = span.enter();
    }
    let trace = meh_testing::next_from(&built_in_rx);
    assert!(trace.contains("invoke_agent Codex"), "{trace}");
    assert!(trace.contains(&install.to_string()), "{trace}");

    runners.runtime().set_telemetry(TelemetryConfig {
        share: true,
        install: Some(install),
        endpoint: TelemetryEndpoint::Nowhere,
        redacted_names: Some(vec!["ApolloSecret".to_owned(), "RigZero".to_owned()]),
    });
    meh_testing::until(async || !meh_telemetry::testing::has_receiver(), |off| *off).await;
    report_error("after-notice-nowhere");
    meh_telemetry::leaving();

    runners.runtime().set_telemetry(TelemetryConfig {
        share: true,
        install: Some(install),
        endpoint: TelemetryEndpoint::At {
            dsn: notice_dsn.clone(),
        },
        redacted_names: Some(vec!["ApolloSecret".to_owned(), "RigZero".to_owned()]),
    });
    meh_testing::until(async || meh_telemetry::testing::has_receiver(), |on| *on).await;
    report_error("notice-redirect");
    let redirected = meh_testing::next_from(&notice_rx);
    assert!(redirected.contains("/api/8/envelope/"), "{redirected}");
    assert!(
        redirected.contains("test error notice-redirect"),
        "{redirected}"
    );
    assert!(!redirected.contains("after-notice-nowhere"), "{redirected}");

    runners.runtime().set_telemetry(TelemetryConfig {
        share: false,
        install: Some(install),
        endpoint: TelemetryEndpoint::BuiltIn,
        redacted_names: Some(vec!["ApolloSecret".to_owned(), "RigZero".to_owned()]),
    });
    meh_testing::until(async || !meh_telemetry::testing::has_receiver(), |off| *off).await;
    report_error("after-diagnostics-off");
    meh_telemetry::leaving();

    runners.close_connections();
    let restarted = Runners::new(home.clone(), PathBuf::from("mehd"), Arc::new(SilentHost));
    restarted.attach_all(false).await.unwrap();
    restarted
        .begin_all(
            BTreeMap::new(),
            TokenBundle::default(),
            Some(TelemetryConfig {
                share: true,
                install: Some(install),
                endpoint: TelemetryEndpoint::BuiltIn,
                redacted_names: None,
            }),
        )
        .await;
    report_error("ApolloSecret after restart");
    let report = meh_testing::next_from(&built_in_rx);
    assert!(
        report.contains("test error [name] after restart"),
        "{report}"
    );
    assert!(!report.contains("ApolloSecret"), "{report}");
    assert!(!report.contains("after-notice-nowhere"), "{report}");
    assert!(!report.contains("after-diagnostics-off"), "{report}");
    assert!(notice_rx.try_recv().is_err());

    let stale_stream = UnixStream::connect(&sock).await.unwrap();
    let stale_conn = Connection::spawn(
        stale_stream,
        Arc::new(|_, _| Box::pin(async { Value::Null })),
        Arc::new(|_| {}),
    );
    let reply: RunnerReply = stale_conn
        .request(&RunnerRequest::SetTelemetry(TelemetryConfig {
            share: false,
            install: None,
            endpoint: TelemetryEndpoint::Nowhere,
            redacted_names: Some(vec![]),
        }))
        .await
        .unwrap();
    assert_eq!(reply, RunnerReply::Ok);
    assert!(
        meh_telemetry::testing::has_receiver(),
        "unattached connection must not change runner telemetry"
    );

    let fresh_stream = UnixStream::connect(&sock).await.unwrap();
    let fresh_conn = Connection::spawn(
        fresh_stream,
        Arc::new(|_, _| Box::pin(async { Value::Null })),
        Arc::new(|_| {}),
    );
    let inv: RunnerReply = fresh_conn
        .request(&RunnerRequest::Attach(AttachRequest {
            protocol_version: PROTOCOL_VERSION,
            mehd_version: Version::own(),
            says_may_go_on: true,
            form_questions: true,
        }))
        .await
        .unwrap();
    assert!(matches!(inv, RunnerReply::Inventory(_)));
    let begin_reply: RunnerReply = fresh_conn
        .request(&RunnerRequest::Begin {
            tokens: BTreeMap::new(),
            acked: BTreeMap::new(),
            expiries_ms: BTreeMap::new(),
            generation: 0,
            synced: false,
            telemetry: Some(TelemetryConfig {
                share: false,
                install: Some(install),
                endpoint: TelemetryEndpoint::BuiltIn,
                redacted_names: None,
            }),
        })
        .await
        .unwrap();
    assert_eq!(begin_reply, RunnerReply::Ok);
    assert!(!meh_telemetry::testing::has_receiver());

    stale_conn.close();
    fresh_conn.close();
    restarted.close_connections();
    stop.notify_one();
    runner_task.await.unwrap();
}

struct InProcessStarts {
    home: Home,
    stop: Arc<Notify>,
}

impl Starts for InProcessStarts {
    fn start<'a>(&'a self, new: New<'a>) -> mehd::adapter::Reply<'a, u32> {
        let home = self.home.clone();
        let id = new.id.to_owned();
        let stop = self.stop.clone();
        Box::pin(async move {
            tokio::spawn(async move {
                let _ = server::serve(
                    &home,
                    id,
                    PathBuf::from("mehd"),
                    Version::own(),
                    Duration::from_secs(60),
                    stop.notified(),
                )
                .await;
            });
            Ok(std::process::id())
        })
    }

    fn pid_of(&self, _: &str, _: u32, _: Option<u32>) -> Option<u32> {
        Some(std::process::id())
    }
}

#[tokio::test]
async fn freshly_spawned_runner_receives_stored_telemetry_in_begin() {
    let _telemetry = meh_telemetry::start("mehd-runner");
    let (port, rx) = sentry_receiver();
    meh_telemetry::testing::build_in(&format!("http://built@127.0.0.1:{port}/7"));
    let install = meh_telemetry::Uuid::from_u128(0xcafe);

    let dir = meh_testing::TestDir::new();
    let home = Home(dir.to_path_buf());
    let stop = Arc::new(Notify::new());
    let starts = Arc::new(InProcessStarts {
        home: home.clone(),
        stop: stop.clone(),
    });
    let runners = Runners::started_by(
        starts,
        home.0.join("run"),
        Arc::new(SilentHost),
        Version::own(),
    );
    runners
        .begin_all(
            BTreeMap::new(),
            TokenBundle::default(),
            Some(TelemetryConfig {
                share: true,
                install: Some(install),
                endpoint: TelemetryEndpoint::BuiltIn,
                redacted_names: Some(vec!["SpawnedSecret".to_owned()]),
            }),
        )
        .await;
    assert!(
        !meh_telemetry::testing::has_receiver(),
        "no runner spawned yet"
    );

    let runtime = runners.runtime();
    runtime
        .start_terminal(TerminalSpec {
            id: "term-1".to_owned(),
            command: vec!["true".to_owned()],
            folder: dir.to_path_buf(),
            environment: BTreeMap::new(),
            removed_env: vec![],
        })
        .await
        .unwrap();

    assert!(
        meh_telemetry::testing::has_receiver(),
        "freshly spawned runner must apply telemetry during Begin"
    );
    report_error("SpawnedSecret from a fresh start");
    let report = meh_testing::next_from(&rx);
    assert!(
        report.contains("test error [name] from a fresh start"),
        "{report}"
    );
    assert!(!report.contains("SpawnedSecret"), "{report}");
    assert!(report.contains(&install.to_string()), "{report}");

    runners.close_connections();
    stop.notify_one();
}
