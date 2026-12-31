use meh_telemetry::{
    Ours, Setting, Uuid, follow, follow_with_ours, leaving, set_redacted_names, start,
    testing::build_in,
};
use receiver::receiver;

#[path = "shared/receiver.rs"]
mod receiver;

fn go_wrong(when: &str) {
    let why = std::io::Error::other("fatal: secret-plan isn't in /home/dana/secret/plan.md");
    meh_telemetry::report!(why, "couldn't save {when}");
}

#[test]
fn a_device_follows_the_setting_without_starting_again() {
    let _telemetry = start("mehd");
    let (port, told) = receiver();
    let hears = || meh_testing::next_from(&told);
    build_in(&format!("http://key@127.0.0.1:{port}/7"));
    let mut setting = Setting {
        share: false,
        install: Some(Uuid::from_u128(7)),
    };

    go_wrong("before it knows");
    follow(&setting);
    go_wrong("before a yes");
    leaving();

    setting.share = true;
    follow(&setting);
    go_wrong("after a yes");
    let report = hears();
    assert!(report.contains("/api/7/envelope/"), "{report}");
    assert!(report.contains("couldn't save after a yes"), "{report}");
    assert!(
        report.contains("Custom { kind: Other, error: … }"),
        "{report}"
    );
    assert!(report.contains("app_start_time"), "{report}");
    assert!(!report.contains("secret"), "{report}");
    {
        let turn = tracing::info_span!(
            target: "mehd",
            "invoke_agent",
            sentry.op = "gen_ai.invoke_agent",
            sentry.name = "invoke_agent Codex",
            sentry.trace = "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-1",
            gen_ai.request.model = "gpt-6-luna",
            gen_ai.conversation.id = "secret",
        );
        let _in = turn.enter();
    }
    let report = hears();
    assert!(report.contains("invoke_agent Codex"), "{report}");
    let install = r#""user":{"id":"00000000-0000-0000-0000-000000000007"}"#;
    assert!(report.contains(install), "{report}");
    assert!(report.contains("gpt-6-luna"), "{report}");
    assert!(report.contains(r#""public_key":"key""#), "{report}");
    assert!(!report.contains("secret"), "{report}");

    setting.share = false;
    follow(&setting);
    go_wrong("after a no");
    leaving();
    setting.share = true;
    follow(&setting);
    go_wrong("after another yes");
    let report = hears();
    assert!(
        report.contains("couldn't save after another yes"),
        "{report}"
    );
}

#[test]
fn follow_with_ours_redirects_silences_and_redacts_in_one_step() {
    let _telemetry = start("mehd-runner");
    let (built_in_port, built_in_rx) = receiver();
    let (notice_port, notice_rx) = receiver();
    build_in(&format!("http://built@127.0.0.1:{built_in_port}/7"));
    let install = Some(Uuid::from_u128(9));
    let notice_dsn = format!("http://notice@127.0.0.1:{notice_port}/8");

    set_redacted_names(["PhoenixProj".to_owned(), "WorkLaptop".to_owned()]);
    follow_with_ours(
        &Setting {
            share: true,
            install,
        },
        Ours::At(notice_dsn),
    );
    let err = std::io::Error::other("broken on PhoenixProj at WorkLaptop");
    meh_telemetry::report!(err, "couldn't run PhoenixProj on WorkLaptop");
    let report = meh_testing::next_from(&notice_rx);
    assert!(report.contains("/api/8/envelope/"), "{report}");
    assert!(report.contains("sentry_key=notice"), "{report}");
    assert!(report.contains("couldn't run [name] on [name]"), "{report}");
    assert!(!report.contains("PhoenixProj"), "{report}");
    assert!(!report.contains("WorkLaptop"), "{report}");
    assert!(
        built_in_rx.try_recv().is_err(),
        "must not transiently send to built-in DSN"
    );

    follow_with_ours(
        &Setting {
            share: true,
            install,
        },
        Ours::Nowhere,
    );
    go_wrong("while notice silenced");
    leaving();
    assert!(
        notice_rx.try_recv().is_err(),
        "Ours::Nowhere must stop sending even when share is true"
    );
    assert!(
        built_in_rx.try_recv().is_err(),
        "Ours::Nowhere must not fall back to built-in DSN"
    );

    follow_with_ours(
        &Setting {
            share: true,
            install,
        },
        Ours::BuiltIn,
    );
    go_wrong("after notice restored built-in");
    let report = meh_testing::next_from(&built_in_rx);
    assert!(report.contains("/api/7/envelope/"), "{report}");
    assert!(
        report.contains("couldn't save after notice restored built-in"),
        "{report}"
    );

    sentry::metrics::distribution("process.memory.usage", 42_000_000.0)
        .attribute("service.name", "mehd-runner")
        .attribute("process.uptime", 300_u64)
        .capture();
    leaving();
    let metric = loop {
        let envelope = meh_testing::next_from(&built_in_rx);
        if envelope.contains("process.memory.usage") {
            break envelope;
        }
    };
    assert!(metric.contains("mehd-runner"), "{metric}");
    assert!(metric.contains(&Uuid::from_u128(9).to_string()), "{metric}");
}
