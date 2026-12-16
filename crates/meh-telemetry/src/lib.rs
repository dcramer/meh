mod clean;
mod exception;
mod outbox;
mod receiver;
#[cfg(any(test, feature = "test"))]
pub mod testing;
mod trace;

pub use clean::{set_names, without_keys};
pub use outbox::{content, follow, is_on, own_place, test};
pub use receiver::{Environment, Receiver, Setting, is_built_in, is_dsn};
pub use trace::{exited, failed, here, process, resume, timed};

use outbox::Outbox;
use sentry::protocol::{AppContext, Context, Event};
use sentry::{
    ClientOptions, SessionMode,
    integrations::tracing::{BreadcrumbLayer, ErrorLayer, LogLayer, SpanLayer},
};
use std::{io::IsTerminal, sync::Arc, time::Duration};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    Layer,
    filter::{Targets, filter_fn},
    prelude::*,
};

const OWN: [&str; 5] = ["mehd", "meh_app", "meh_link", "meh_client", "meh_telemetry"];

pub const OTHERS: &str = "others";

pub(crate) const RELEASE: &str = concat!("meh@", env!("CARGO_PKG_VERSION"));

#[must_use]
pub struct Telemetry(#[expect(dead_code)] sentry::ClientInitGuard);

pub fn start(service: &'static str, environment: &Environment, saved: Option<&str>) -> Telemetry {
    let level = environment.level;
    outbox::began();
    set_names([]);
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let guard = sentry::init(options(Outbox::open(environment.clone(), saved)));
    sentry::configure_scope(|scope| {
        scope.set_tag("service.name", service);
        scope.set_tag("service.version", env!("CARGO_PKG_VERSION"));
    });
    let meh = |level| {
        Targets::new()
            .with_default(LevelFilter::WARN)
            .with_targets(OWN.map(|target| (target, level)))
    };
    let log = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_target(false)
        .with_filter(filter_fn(|data| data.is_event()))
        .with_filter(meh(level).with_target(OTHERS, level));
    let reporting = SpanLayer::new()
        .with_filter(meh(LevelFilter::INFO))
        .and_then(LogLayer::new().with_filter(meh(LevelFilter::INFO)))
        .and_then(BreadcrumbLayer::new().with_filter(meh(LevelFilter::INFO)))
        .and_then(ErrorLayer::new().with_filter(LevelFilter::ERROR));
    let _ = tracing_subscriber::registry()
        .with(reporting)
        .with(log)
        .try_init();
    Telemetry(guard)
}

fn options(outbox: Arc<Outbox>) -> ClientOptions {
    ClientOptions::new()
        .dsn(outbox::NOWHERE)
        .transport(outbox)
        .release(RELEASE)
        .environment(if cfg!(debug_assertions) {
            "development"
        } else {
            "production"
        })
        .server_name("")
        .attach_stacktrace(true)
        .auto_session_tracking(true)
        .session_mode(SessionMode::Application)
        .shutdown_timeout(Duration::from_secs(2))
        .traces_sampler(|context| {
            let wanted = is_on() && !ROUTINE.contains(&context.name());
            f32::from(u8::from(wanted))
        })
        .before_send(|event| is_on().then(|| since_when(exception::found(event))))
        .before_breadcrumb(|crumb| content().then_some(crumb))
        .before_send_log(|log| content().then_some(log))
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

const ROUTINE: [&str; 1] = ["POST /link/reports"];
