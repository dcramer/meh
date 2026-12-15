//! What meh says about itself: errors, traces, logs and metrics.
//!
//! Everything is written with `tracing`, and named the way OpenTelemetry's semantic
//! conventions name it, so any tool that knows them can read it. It goes to Sentry, or
//! to `sentry local` on this computer. Without either, only the log on stderr is left.
//!
//! meh sees private things. What people and agents write is recorded only when it stays
//! on this computer, or when somebody asks for it with OpenTelemetry's own setting.

mod exception;
mod receiver;
#[cfg(any(test, feature = "test"))]
pub mod testing;
mod trace;

pub use receiver::{Environment, Receiver};
pub use trace::{exited, failed, here, process, resume, timed};

use sentry::{
    ClientOptions, SessionMode,
    integrations::tracing::{BreadcrumbLayer, ErrorLayer, LogLayer, SpanLayer},
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::IsTerminal,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    Layer,
    filter::{Targets, filter_fn},
    prelude::*,
};

/// The parts of meh. Other libraries only get to warn.
const OWN: [&str; 5] = ["mehd", "meh_app", "meh_link", "meh_client", "meh_telemetry"];

/// The target for what agents and MCP servers say on stderr. It's in the log, and never
/// reported: they're somebody else's words, about somebody's code.
pub const OTHERS: &str = "others";

static CONTENT: AtomicBool = AtomicBool::new(false);

/// Whether what people and agents write may be recorded.
pub fn content() -> bool {
    CONTENT.load(Ordering::Relaxed)
}

/// Sends what's left when it's dropped, so keep it until the very end.
#[must_use]
pub struct Telemetry(Option<sentry::ClientInitGuard>);

impl Telemetry {
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }
}

/// Start logging, and reporting if there's somewhere to report to. `service` is
/// OpenTelemetry's `service.name`.
pub fn start(service: &'static str, environment: &Environment, saved: Option<&str>) -> Telemetry {
    let receiver = environment.receiver(saved);
    let guard = receiver.as_ref().map(|receiver| {
        let kept = environment.content.unwrap_or(receiver.is_here());
        CONTENT.store(kept, Ordering::Relaxed);
        // The client looks for a process-wide one. A second install is refused.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let guard = sentry::init(options(receiver, environment));
        sentry::configure_scope(|scope| {
            scope.set_tag("service.name", service);
            scope.set_tag("service.version", env!("CARGO_PKG_VERSION"));
        });
        guard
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
        // Without this, every line repeats the fields of the spans around it.
        .with_filter(filter_fn(|data| data.is_event()))
        .with_filter(meh(environment.level).with_target(OTHERS, environment.level));
    let reporting = guard.is_some().then(|| {
        SpanLayer::new()
            .with_filter(meh(LevelFilter::INFO))
            .and_then(LogLayer::new().with_filter(meh(LevelFilter::INFO)))
            .and_then(BreadcrumbLayer::new().with_filter(meh(LevelFilter::INFO)))
            .and_then(ErrorLayer::new().with_filter(LevelFilter::ERROR))
    });
    // Refused if there's a subscriber already, as in tests.
    let _ = tracing_subscriber::registry()
        .with(reporting)
        .with(log)
        .try_init();
    Telemetry(guard)
}

fn options(receiver: &Receiver, environment: &Environment) -> ClientOptions {
    let rate = environment.sample_rate;
    let options = ClientOptions::new()
        .release(concat!("meh@", env!("CARGO_PKG_VERSION")))
        .environment(if cfg!(debug_assertions) {
            "development"
        } else {
            "production"
        })
        // The computer's own name is nobody's business.
        .server_name("")
        .attach_stacktrace(true)
        .auto_session_tracking(true)
        .session_mode(SessionMode::Application)
        .shutdown_timeout(Duration::from_secs(2))
        .traces_sampler(move |context| {
            if ROUTINE.contains(&context.name()) {
                0.0
            } else {
                context.sampled().map_or(rate, |sampled| sampled.into())
            }
        })
        .before_send(|event| scrubbed(exception::found(event)))
        .before_breadcrumb(scrubbed)
        .before_send_log(scrubbed);
    receiver.address(options)
}

/// Happens every few seconds on every computer, for as long as it's on.
const ROUTINE: [&str; 1] = ["POST /link/reports"];

/// Home folders have people's names in them. Leaves it out altogether if that fails.
fn scrubbed<T: Serialize + DeserializeOwned>(item: T) -> Option<T> {
    let home = std::env::home_dir().filter(|home| home.components().count() > 1);
    let Some(home) = home.as_ref().and_then(|home| home.to_str()) else {
        return Some(item);
    };
    let text = serde_json::to_string(&item).ok()?;
    if !text.contains(home) {
        return Some(item);
    }
    serde_json::from_str(&text.replace(home, "~")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentry::protocol::Event;

    #[test]
    fn home_folders_are_left_out() {
        let home = std::env::home_dir().unwrap().display().to_string();
        let event = Event {
            message: Some(format!("couldn't read {home}/src/secret-plan/notes.md")),
            ..Event::default()
        };
        let message = scrubbed(event).unwrap().message.unwrap();
        assert_eq!(message, "couldn't read ~/src/secret-plan/notes.md");
    }
}
