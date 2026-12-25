use meh_telemetry::{Setting, Uuid, follow, leaving, start, testing::build_in};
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
