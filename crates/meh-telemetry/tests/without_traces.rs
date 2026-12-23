use meh_telemetry::{
    Setting, follow, happened, here, leaving, start_without_traces, testing::build_in,
};
use receiver::receiver;

#[path = "shared/receiver.rs"]
mod receiver;

#[test]
fn it_sends_what_went_wrong_and_what_happened_but_no_trace() {
    let _telemetry = start_without_traces("meh-phone");
    let (port, told) = receiver();
    build_in(&format!("http://key@127.0.0.1:{port}/7"));
    follow(&Setting {
        share: true,
        ..Setting::default()
    });
    {
        let asking = tracing::info_span!(target: "meh_link", "POST", sentry.op = "http.client");
        let _in = asking.enter();
        assert_eq!(here(), None, "the gateway would join a trace nobody sends");
        meh_telemetry::failed(&asking, "timeout");
        meh_telemetry::report!(std::io::Error::other("no room"), "couldn't save");
    }
    happened("lose the gateway").tell();
    leaving();
    meh_telemetry::report!(std::io::Error::other("no room"), "comes last");
    let mut sent = String::new();
    while !sent.contains("comes last") {
        sent.push_str(&meh_testing::next_from(&told));
    }
    assert!(sent.contains("couldn't save"), "{sent}");
    assert!(sent.contains("lose the gateway"), "{sent}");
    assert!(sent.contains(r#""type":"session""#), "{sent}");
    assert!(!sent.contains(r#""type":"transaction""#), "{sent}");
    assert!(!sent.contains("http.client"), "{sent}");
}
