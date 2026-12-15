//! Where reports go.

use sentry::{
    ClientOptions, Transport, TransportFactory, TransportOptions,
    transports::ReqwestHttpTransportOptions, types::Dsn,
};
use std::{
    ffi::{OsStr, OsString},
    sync::Arc,
};
use tracing::level_filters::LevelFilter;

/// Where `sentry local` listens unless it's told otherwise.
const LOCAL: &str = "http://localhost:8969/stream";

/// What the environment says about telemetry. Read once, before anything else runs.
#[derive(Debug)]
pub struct Environment {
    dsn: Option<String>,
    local: Option<Dsn>,
    pub(crate) level: LevelFilter,
    pub(crate) sample_rate: f32,
    pub(crate) content: Option<bool>,
    taken: Vec<(String, OsString)>,
}

impl Environment {
    /// Read the settings, and take away the ones that were only meant for meh. Agents
    /// and what they run inherit the rest, and a project that uses Sentry itself would
    /// otherwise report to meh's.
    ///
    /// # Safety
    ///
    /// Nothing else may be running yet.
    pub unsafe fn take() -> Self {
        let mut environment = Self::read(|name| std::env::var(name).ok());
        if environment.local.is_some() {
            let given =
                |(name, value): (OsString, OsString)| Some((name.into_string().ok()?, value));
            for (name, value) in std::env::vars_os().filter_map(given) {
                let own = ["SENTRY_DSN", "SENTRY_RELEASE", "SENTRY_TRACES_SAMPLE_RATE"];
                if name.ends_with("SENTRY_SPOTLIGHT") || own.contains(&name.as_str()) {
                    // SAFETY: as the caller promised.
                    unsafe { std::env::remove_var(&name) };
                    environment.taken.push((name, value));
                }
            }
        }
        environment
    }

    /// What [`Self::take`] took away, for meh itself when it starts again.
    pub fn taken(&self) -> impl Iterator<Item = (&str, &OsStr)> {
        let taken = self.taken.iter();
        taken.map(|(name, value)| (name.as_str(), value.as_os_str()))
    }

    fn read(get: impl Fn(&str) -> Option<String>) -> Self {
        let local = get("SENTRY_SPOTLIGHT").and_then(|spotlight| {
            // With `--session`, it's this address that leads to the session.
            let session = get("SENTRY_DSN").and_then(|dsn| dsn.parse().ok());
            session.filter(is_here).or_else(|| local(&spotlight))
        });
        let rate = get("SENTRY_TRACES_SAMPLE_RATE").and_then(|rate| rate.parse().ok());
        let level = get("MEH_LOG").and_then(|level| level.parse().ok());
        let content = get("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT");
        Self {
            // Not SENTRY_DSN, which belongs to whatever project the shell is in.
            dsn: get("MEH_SENTRY_DSN"),
            local,
            level: level.unwrap_or(LevelFilter::INFO),
            sample_rate: rate.unwrap_or(1.0),
            content: content.map(|content| content.eq_ignore_ascii_case("true")),
            taken: vec![],
        }
    }

    /// `sentry local` first, because running under it says so most clearly. An empty
    /// `MEH_SENTRY_DSN` turns off whatever was saved or built in.
    pub fn receiver(&self, saved: Option<&str>) -> Option<Receiver> {
        if let Some(local) = &self.local {
            return Some(Receiver(local.clone()));
        }
        let built_in = option_env!("MEH_SENTRY_DSN");
        let dsn = self.dsn.as_deref().or(saved).or(built_in)?;
        dsn.parse().ok().map(Receiver)
    }
}

/// `SENTRY_SPOTLIGHT` is where SDKs that know Spotlight send things. This one doesn't,
/// so it's given the same server's ordinary address.
fn local(spotlight: &str) -> Option<Dsn> {
    let url = match spotlight.to_lowercase().as_str() {
        "" | "0" | "false" | "no" | "off" => return None,
        "1" | "true" | "yes" | "on" => LOCAL,
        _ => spotlight,
    };
    let (scheme, rest) = url.split_once("://")?;
    // A session has a longer address, and takes everything below that.
    let place = rest.trim_end_matches('/');
    let place = place.strip_suffix("/stream").unwrap_or(place);
    format!("{scheme}://local@{place}/0").parse().ok()
}

fn is_here(dsn: &Dsn) -> bool {
    let host = dsn.host().trim_matches(['[', ']']);
    host == "localhost"
        || host
            .parse()
            .is_ok_and(|ip: std::net::IpAddr| ip.is_loopback())
}

/// Somewhere that takes what SDKs send to Sentry.
#[derive(Clone, Debug, PartialEq)]
pub struct Receiver(Dsn);

impl Receiver {
    pub fn is_here(&self) -> bool {
        is_here(&self.0)
    }

    pub(crate) fn address(&self, options: ClientOptions) -> ClientOptions {
        let options = options.dsn(&self.0.to_string());
        if self.is_here() {
            options.transport(Direct)
        } else {
            options
        }
    }
}

/// Past any proxy, which couldn't reach this computer's own addresses anyway.
struct Direct;

impl TransportFactory for Direct {
    fn create_transport_with_options(&self, options: TransportOptions) -> Arc<dyn Transport> {
        let options = ReqwestHttpTransportOptions::from(options);
        // `sentry local` hangs up after five quiet seconds. Whatever is sent on a kept
        // connection just then is lost, so each report gets its own.
        let direct = reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build();
        Arc::new(match direct {
            Ok(client) => options.with_client(client).build(),
            Err(_) => options.build(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver(set: &[(&str, &str)], saved: Option<&str>) -> Option<String> {
        let get = |name: &str| {
            let found = set.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        };
        let receiver = Environment::read(get).receiver(saved)?;
        // It writes an empty password.
        Some(receiver.0.to_string().replace(":@", "@"))
    }

    #[test]
    fn sentry_local_is_found_the_way_it_announces_itself() {
        let local = |url: &str| receiver(&[("SENTRY_SPOTLIGHT", url)], None);
        let usual = Some("http://local@localhost:8969/0".to_owned());
        assert_eq!(local("http://localhost:8969/stream"), usual);
        assert_eq!(local("1"), usual);
        assert_eq!(
            local("http://127.0.0.1:9000/stream").unwrap(),
            "http://local@127.0.0.1:9000/0"
        );
        assert_eq!(
            local("http://localhost:8969/stream/01a2").unwrap(),
            "http://local@localhost:8969/stream/01a2/0"
        );
        assert_eq!(local("0"), None);
        assert_eq!(local(""), None);
        let session = "http://abc@localhost:8969/42";
        let set = [("SENTRY_SPOTLIGHT", "1"), ("SENTRY_DSN", session)];
        assert_eq!(receiver(&set, None).unwrap(), session);
    }

    #[test]
    fn a_projects_own_sentry_never_hears_from_meh() {
        let project = "https://abc@o1.ingest.sentry.io/1";
        assert_eq!(receiver(&[("SENTRY_DSN", project)], None), None);
        let both = [("SENTRY_SPOTLIGHT", "1"), ("SENTRY_DSN", project)];
        assert_eq!(
            receiver(&both, None).unwrap(),
            "http://local@localhost:8969/0"
        );
    }

    #[test]
    fn the_environment_beats_what_was_saved_and_can_turn_it_off() {
        let (saved, set) = ("https://a@sentry.io/1", "https://b@sentry.io/2");
        assert_eq!(receiver(&[], Some(saved)).unwrap(), saved);
        assert_eq!(
            receiver(&[("MEH_SENTRY_DSN", set)], Some(saved)).unwrap(),
            set
        );
        assert_eq!(receiver(&[("MEH_SENTRY_DSN", "")], Some(saved)), None);
    }

    #[test]
    fn nothing_is_sent_on_a_connection_that_may_have_been_dropped() {
        use std::{
            io::{Read, Write},
            time::Duration,
        };
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let (heard, hear) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Kept, but never read from again, like one the server has given up on.
            let mut kept = vec![];
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
                kept.push(stream);
                let _ = heard.send(());
            }
        });
        let receiver = Receiver(format!("http://a@127.0.0.1:{port}/0").parse().unwrap());
        let client = sentry::Client::from(receiver.address(ClientOptions::new()));
        let arrived = [(); 2].map(|()| {
            client.capture_event(sentry::protocol::Event::default(), None);
            hear.recv_timeout(Duration::from_secs(5)).is_ok()
        });
        // Dropping it would wait for the one that's stuck.
        std::mem::forget(client);
        assert_eq!(arrived, [true, true], "a report was lost");
    }

    #[test]
    fn only_this_computer_counts_as_here() {
        let here = |dsn: &str| Receiver(dsn.parse().unwrap()).is_here();
        assert!(here("http://a@localhost:8969/0"));
        assert!(here("http://a@127.0.0.1:8969/0"));
        assert!(!here("https://a@o1.ingest.sentry.io/1"));
        assert!(!here("https://a@localhost.example.com/1"));
    }
}
