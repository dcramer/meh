//! Where reports go.

use sentry::{
    ClientOptions, Transport, TransportFactory, TransportOptions,
    transports::{DefaultTransportFactory, ReqwestHttpTransportOptions},
    types::Dsn,
};
use std::{
    ffi::{OsStr, OsString},
    sync::Arc,
};
use tracing::level_filters::LevelFilter;

/// Where `sentry local` listens unless it's told otherwise.
const LOCAL: &str = "http://localhost:8969/stream";

/// meh's own Sentry, in the copies of meh that have one.
const BUILT_IN: Option<&str> = option_env!("MEH_SENTRY_DSN");

/// The setting every computer follows (DG1). Nothing is sent before somebody says yes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub share: bool,
    /// Your own Sentry instead of meh's.
    pub dsn: Option<String>,
    /// Everything, and not only what's anonymous (DG5).
    pub full: bool,
}

/// Whether this copy of meh has somewhere of its own to report to. One that hasn't
/// never asks (DG6).
pub fn is_built_in() -> bool {
    built_in().is_some()
}

fn built_in() -> Option<Dsn> {
    BUILT_IN?.parse().ok()
}

/// Whether this is an address Sentry gives out.
pub fn is_dsn(text: &str) -> bool {
    text.trim().parse::<Dsn>().is_ok()
}

/// What the environment says about telemetry. Read once, before anything else runs.
#[derive(Clone, Debug)]
pub struct Environment {
    dsn: Option<String>,
    local: Option<Dsn>,
    pub(crate) level: LevelFilter,
    content: Option<bool>,
    taken: Vec<(String, OsString)>,
}

impl Environment {
    /// Read the settings, and take them away again. Agents and what they run inherit the
    /// rest, and nothing of theirs should end up in meh's reports (DG7).
    ///
    /// # Safety
    ///
    /// Nothing else may be running yet.
    pub unsafe fn take() -> Self {
        let mut environment = Self::read(|name| std::env::var(name).ok());
        let given = |(name, value): (OsString, OsString)| Some((name.into_string().ok()?, value));
        // Under `sentry local` these are its own. Otherwise they're the project's that
        // meh was started from.
        let session = ["SENTRY_DSN", "SENTRY_RELEASE", "SENTRY_TRACES_SAMPLE_RATE"];
        for (name, value) in std::env::vars_os().filter_map(given) {
            let own = name == "MEH_SENTRY_DSN"
                || environment.local.is_some()
                    && (name.ends_with("SENTRY_SPOTLIGHT") || session.contains(&name.as_str()));
            if own {
                // SAFETY: as the caller promised.
                unsafe { std::env::remove_var(&name) };
                environment.taken.push((name, value));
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
        let level = get("MEH_LOG").and_then(|level| level.parse().ok());
        let content = get("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT");
        Self {
            // Not SENTRY_DSN, which belongs to whatever project the shell is in.
            dsn: get("MEH_SENTRY_DSN"),
            local,
            level: level.unwrap_or(LevelFilter::INFO),
            content: content.map(|content| content.eq_ignore_ascii_case("true")),
            taken: vec![],
        }
    }

    #[cfg(test)]
    pub(crate) fn nothing() -> Self {
        Self::read(|_| None)
    }

    /// The first of these that says something: `sentry local`, because running under it
    /// says so most clearly, this computer's own setting, and then everybody's (DG6).
    pub fn receiver(&self, saved: Option<&str>, setting: &Setting) -> Option<Receiver> {
        self.own(saved).unwrap_or_else(|| {
            if !setting.share {
                return None;
            }
            match &setting.dsn {
                Some(dsn) => Some(Receiver::new(
                    dsn.trim().parse().ok()?,
                    setting.full && self.content != Some(false),
                )),
                None => Some(Receiver::new(built_in()?, false)),
            }
        })
    }

    /// What this computer says for itself, if anything. An empty address turns
    /// everything off.
    pub fn own(&self, saved: Option<&str>) -> Option<Option<Receiver>> {
        if let Some(local) = &self.local {
            let everything = self.content.unwrap_or(true);
            return Some(Some(Receiver::new(local.clone(), everything)));
        }
        let dsn = self.dsn.as_deref().or(saved)?;
        let dsn: Option<Dsn> = dsn.trim().parse().ok();
        Some(dsn.map(|dsn| {
            let everything = self.content.unwrap_or(is_here(&dsn));
            Receiver::new(dsn, everything)
        }))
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
pub struct Receiver {
    dsn: Dsn,
    /// Whether it gets everything, or only what's anonymous.
    full: bool,
}

impl Receiver {
    fn new(dsn: Dsn, full: bool) -> Self {
        // However it was asked for: meh's own never gets more than it promised (DG5).
        let ours = built_in()
            .is_some_and(|ours| (ours.host(), ours.project_id()) == (dsn.host(), dsn.project_id()));
        Self {
            full: full && !ours,
            dsn,
        }
    }

    pub fn is_here(&self) -> bool {
        is_here(&self.dsn)
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    pub(crate) fn dsn(&self) -> &Dsn {
        &self.dsn
    }

    /// Where it is, for people. The address itself has a key in it.
    pub fn place(&self) -> String {
        if self.is_here() {
            "sentry local".to_owned()
        } else {
            self.dsn.host().to_owned()
        }
    }

    pub(crate) fn transport(&self) -> Option<Arc<dyn Transport>> {
        let options = ClientOptions::new().dsn(&self.dsn.to_string());
        let options = TransportOptions::try_from_client_options(&options)?;
        Some(if self.is_here() {
            Direct.create_transport_with_options(options)
        } else {
            DefaultTransportFactory.create_transport_with_options(options)
        })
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

    fn environment(set: &[(&str, &str)]) -> Environment {
        Environment::read(|name| {
            let found = set.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| (*value).to_owned())
        })
    }

    /// It writes an empty password.
    fn address(receiver: &Receiver) -> String {
        receiver.dsn.to_string().replace(":@", "@")
    }

    fn receiver(set: &[(&str, &str)], saved: Option<&str>) -> Option<String> {
        let receiver = environment(set).receiver(saved, &Setting::default())?;
        Some(address(&receiver))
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
    fn everybodys_setting_comes_after_a_computers_own() {
        let (own, ours) = ("https://a@sentry.io/1", "https://b@example.com/2");
        let yes = Setting {
            share: true,
            dsn: Some(ours.into()),
            full: true,
        };
        let no = Setting {
            share: false,
            ..yes.clone()
        };
        let nothing = environment(&[]);
        let found = nothing.receiver(None, &yes).unwrap();
        assert_eq!((address(&found), found.is_full()), (ours.into(), true));
        assert_eq!(nothing.receiver(None, &no), None, "nobody said yes");
        assert_eq!(nothing.own(None), None);

        let set = environment(&[("MEH_SENTRY_DSN", own)]);
        let found = set.receiver(None, &yes).unwrap();
        assert_eq!((address(&found), found.is_full()), (own.into(), false));
        assert_eq!(set.own(None).unwrap().unwrap().place(), "sentry.io");
        let off = environment(&[("MEH_SENTRY_DSN", "")]);
        assert_eq!(off.receiver(None, &yes), None);
        assert_eq!(off.own(None), Some(None));
    }

    #[test]
    fn everything_goes_only_where_somebody_asked_for_it() {
        let (dsn, content) = (
            ("MEH_SENTRY_DSN", "https://a@sentry.io/1"),
            "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT",
        );
        let full = |set: &[(&str, &str)]| {
            let found = environment(set).receiver(None, &Setting::default());
            found.unwrap().is_full()
        };
        assert!(!full(&[dsn]));
        assert!(full(&[dsn, (content, "true")]));
        assert!(full(&[("SENTRY_SPOTLIGHT", "1")]));
        assert!(!full(&[("SENTRY_SPOTLIGHT", "1"), (content, "false")]));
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
        let dsn = format!("http://a@127.0.0.1:{port}/0").parse().unwrap();
        let transport = Receiver::new(dsn, true).transport().unwrap();
        let arrived = [(); 2].map(|()| {
            transport.send_envelope(sentry::protocol::Event::default().into());
            hear.recv_timeout(Duration::from_secs(5)).is_ok()
        });
        // Dropping it would wait for the one that's stuck.
        std::mem::forget(transport);
        assert_eq!(arrived, [true, true], "a report was lost");
    }

    #[test]
    fn only_this_computer_counts_as_here() {
        let here = |dsn: &str| is_here(&dsn.parse().unwrap());
        assert!(here("http://a@localhost:8969/0"));
        assert!(here("http://a@127.0.0.1:8969/0"));
        assert!(!here("https://a@o1.ingest.sentry.io/1"));
        assert!(!here("https://a@localhost.example.com/1"));
    }
}
