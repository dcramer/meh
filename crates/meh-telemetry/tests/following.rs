use meh_telemetry::{Setting, Uuid, follow, leaving, start, test};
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
    let mut setting = Setting {
        share: false,
        dsn: Some(format!("http://key@127.0.0.1:{port}/7")),
        full: false,
        install: Some(Uuid::from_u128(7)),
    };
    let trying = tokio::runtime::Builder::new_current_thread();
    let trying = { trying }.enable_all().build().unwrap();

    go_wrong("before it knows");
    follow(&setting);
    go_wrong("before a yes");
    leaving();
    assert_eq!(trying.block_on(test()), Err("Diagnostics are off".into()));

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
            sentry.trace = "0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-0",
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
    assert_eq!(trying.block_on(test()), Ok(()));
    assert!(hears().contains("A test report from meh"));

    setting.full = true;
    follow(&setting);
    go_wrong("in full");
    let report = hears();
    let why = "fatal: secret-plan isn't in /home/dana/secret/plan.md";
    assert!(report.contains(why), "{report}");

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
