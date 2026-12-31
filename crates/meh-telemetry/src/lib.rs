mod dev_sink;
mod envelope_enrich;
mod error_kind;
mod events;
mod exception;
mod install_metric;
mod outbox;
#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod process_metrics;
mod receiver;
mod scrub;
mod stacktrace_gate;
#[cfg(any(test, feature = "test"))]
pub mod testing;
mod trace;

pub use envelope_enrich::{LEFT, UNSEEN, is_untraced, set_gateway_transport};
pub use error_kind::with_error_kind;
pub use events::{TelemetryEvent, event};
pub use install_metric::report_install;
pub use outbox::{content, follow, follow_ours, follow_with_ours, is_on};
pub use receiver::{Ours, Receiver, Setting, is_built_in};
pub use scrub::{normalize_redacted_names, redact_keys, set_redacted_names};
pub use trace::{
    Past, answered, apart, asks_a_device, beside, blocking, conversation, exited, failed, here,
    process, resume, step, timed,
};
pub use tracing_subscriber::fmt::MakeWriter;
pub use uuid::Uuid;

use meh_version::{Channel, VERSION, Version};
use outbox::Outbox;
use sentry::protocol::{AppContext, Context, Event, Log};
use sentry::{
    ClientOptions, SessionMode,
    integrations::tracing::{BreadcrumbLayer, ErrorLayer, LogLayer, SpanLayer},
};
use stacktrace_gate::StacktraceGate;
use std::{io::IsTerminal, sync::Arc, time::Duration};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    Layer,
    filter::{Targets, filter_fn},
    prelude::*,
};

const OWN: [&str; 2] = ["mehd", "meh_"];

pub const OTHERS: &str = "others";

#[must_use]
pub fn release() -> String {
    format!("meh@{VERSION}")
}

#[must_use]
pub struct Telemetry(
    #[expect(dead_code, reason = "dropping it sends what's left")] sentry::ClientInitGuard,
);

pub fn start(service: &'static str) -> Telemetry {
    start_logging_to(service, std::io::stderr)
}

pub fn start_without_traces(service: &'static str) -> Telemetry {
    begin(service, std::io::stderr, false)
}

pub fn start_logging_to(
    service: &'static str,
    log: impl for<'a> MakeWriter<'a> + Send + Sync + 'static,
) -> Telemetry {
    begin(service, log, true)
}

fn begin(
    service: &'static str,
    log: impl for<'a> MakeWriter<'a> + Send + Sync + 'static,
    traces: bool,
) -> Telemetry {
    let level = std::env::var("MEH_LOG").ok();
    let level = level.and_then(|level| level.parse().ok());
    let level = level.unwrap_or(LevelFilter::INFO);
    outbox::began();
    set_redacted_names([]);
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let home = std::env::var("MEH_HOME").ok();
    let home = home.filter(|_| cfg!(debug_assertions));
    let options = options(Outbox::open()).before_send_log({
        let home = home.clone();
        move |log| Some(said_by(log, service, home.as_deref()))
    });
    let starting = StacktraceGate::new(is_on);
    let guard = sentry::init(starting.without_a_stack(options));
    starting.is_over();
    sentry::configure_scope(|scope| {
        scope.set_tag("service.name", service);
        scope.set_tag("service.version", VERSION);
        if let Some(home) = home {
            scope.set_tag("meh.home", home);
        }
    });
    let meh = |level| {
        Targets::new()
            .with_default(LevelFilter::WARN)
            .with_targets(OWN.map(|target| (target, level)))
    };
    let log = tracing_subscriber::fmt::layer()
        .with_writer(log)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(false)
        .with_filter(filter_fn(|data| data.is_event()))
        .with_filter(meh(level).with_target(OTHERS, level));
    let tracing = traces.then(|| SpanLayer::new().with_filter(meh(LevelFilter::INFO)));
    let reporting = BreadcrumbLayer::new()
        .with_filter(meh(LevelFilter::INFO))
        .and_then(ErrorLayer::new().with_filter(LevelFilter::ERROR));
    let traced_log = cfg!(debug_assertions)
        .then(|| LogLayer::new().with_filter(meh(level).with_target(OTHERS, level)));
    let _ = tracing_subscriber::registry()
        .with(tracing)
        .with(reporting)
        .with(traced_log)
        .with(log)
        .try_init();
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    if traces {
        process_metrics::start_sampling(service);
    }
    Telemetry(guard)
}

pub fn leaving() {
    let hub = sentry::Hub::main();
    hub.end_session();
    if let Some(client) = hub.client() {
        client.flush(None);
    }
}

fn options(outbox: Arc<Outbox>) -> ClientOptions {
    ClientOptions::new()
        .dsn(outbox::NOWHERE)
        .transport(outbox)
        .release(release())
        .environment(environment())
        .server_name("")
        .attach_stacktrace(true)
        .auto_session_tracking(true)
        .session_mode(SessionMode::Application)
        .shutdown_timeout(Duration::from_secs(2))
        .traces_sampler(|context| {
            f32::from(u8::from(is_on() && envelope_enrich::should_sample(context)))
        })
        .before_send(|event| is_on().then(|| since_when(exception::found(event))))
        .before_breadcrumb(|crumb| content().then_some(crumb))
}

#[must_use]
pub fn environment() -> &'static str {
    environment_of(cfg!(debug_assertions), Channel::built_for(), Version::own())
}

fn environment_of(is_debug: bool, built_for: Channel, version: Version) -> &'static str {
    match built_for {
        _ if is_debug => "development",
        Channel::Stable if version.is_release() => "stable",
        Channel::Nightly => "nightly",
        Channel::Stable | Channel::Dev => "development",
    }
}

fn said_by(mut log: Log, service: &str, home: Option<&str>) -> Log {
    let about = [("service.name", Some(service)), ("meh.home", home)];
    for (name, value) in about {
        if let Some(value) = value {
            log.attributes.insert(name.into(), value.into());
        }
    }
    log
}

fn since_when(mut event: Event<'static>) -> Event<'static> {
    let app = AppContext {
        app_start_time: Some(outbox::began()),
        ..AppContext::default()
    };
    event
        .contexts
        .insert("app".into(), Context::App(Box::new(app)));
    event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_say_whether_a_release_a_nightly_or_an_own_build_sent_them() {
        let of = |is_debug, built_for, version: &str| {
            environment_of(is_debug, built_for, version.parse().unwrap())
        };
        let between = "0.1.1-dev.131+698edcc";
        assert_eq!(of(false, Channel::Stable, "0.1.0"), "stable");
        assert_eq!(of(false, Channel::Stable, between), "development");
        assert_eq!(of(false, Channel::Nightly, between), "nightly");
        assert_eq!(of(false, Channel::Dev, "0.1.0"), "development");
        assert_eq!(of(true, Channel::Stable, "0.1.0"), "development");
        assert_eq!(of(true, Channel::Nightly, between), "development");
    }

    #[test]
    fn own_targets_match_all_meh_crates_and_leave_dependencies_at_warn() {
        let targets = Targets::new()
            .with_default(LevelFilter::WARN)
            .with_targets(OWN.map(|target| (target, LevelFilter::INFO)));
        for own in [
            "mehd::worker",
            "meh_gateway::http",
            "meh_harness::rpc",
            "meh_codex::session",
            "meh_artifacts::server",
        ] {
            assert!(
                targets.would_enable(own, &tracing::Level::INFO),
                "{own} should be enabled at INFO"
            );
        }
        for dep in ["tokio::runtime", "hyper::client", "reqwest::connect"] {
            assert!(
                !targets.would_enable(dep, &tracing::Level::INFO),
                "{dep} should not be enabled at INFO"
            );
            assert!(
                targets.would_enable(dep, &tracing::Level::WARN),
                "{dep} should remain enabled at WARN"
            );
        }
    }
}
