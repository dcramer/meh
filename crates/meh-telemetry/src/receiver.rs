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

const LOCAL: &str = "http://localhost:8969/stream";

const BUILT_IN: Option<&str> = option_env!("MEH_SENTRY_DSN");

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub share: bool,
    pub dsn: Option<String>,
    pub full: bool,
}

pub fn is_built_in() -> bool {
    built_in().is_some()
}

fn built_in() -> Option<Dsn> {
    BUILT_IN?.parse().ok()
}

pub fn is_dsn(text: &str) -> bool {
    text.trim().parse::<Dsn>().is_ok()
}

#[derive(Clone, Debug)]
pub struct Environment {
    dsn: Option<String>,
    local: Option<Dsn>,
    pub(crate) level: LevelFilter,
    content: Option<bool>,
    taken: Vec<(String, OsString)>,
}

impl Environment {
    #[allow(clippy::missing_safety_doc)]
    pub unsafe fn take() -> Self {
        let mut environment = Self::read(|name| std::env::var(name).ok());
        let given = |(name, value): (OsString, OsString)| Some((name.into_string().ok()?, value));
        let session = ["SENTRY_DSN", "SENTRY_RELEASE", "SENTRY_TRACES_SAMPLE_RATE"];
        for (name, value) in std::env::vars_os().filter_map(given) {
            let own = name == "MEH_SENTRY_DSN"
                || environment.local.is_some()
                    && (name.ends_with("SENTRY_SPOTLIGHT") || session.contains(&name.as_str()));
            if own {
                unsafe { std::env::remove_var(&name) };
                environment.taken.push((name, value));
            }
        }
        environment
    }

    pub fn taken(&self) -> impl Iterator<Item = (&str, &OsStr)> {
        let taken = self.taken.iter();
        taken.map(|(name, value)| (name.as_str(), value.as_os_str()))
    }

    fn read(get: impl Fn(&str) -> Option<String>) -> Self {
        let local = get("SENTRY_SPOTLIGHT").and_then(|spotlight| {
            let session = get("SENTRY_DSN").and_then(|dsn| dsn.parse().ok());
            session.filter(is_here).or_else(|| local(&spotlight))
        });
        let level = get("MEH_LOG").and_then(|level| level.parse().ok());
        let content = get("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT");
        Self {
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

fn local(spotlight: &str) -> Option<Dsn> {
    let url = match spotlight.to_lowercase().as_str() {
        "" | "0" | "false" | "no" | "off" => return None,
        "1" | "true" | "yes" | "on" => LOCAL,
        _ => spotlight,
    };
    let (scheme, rest) = url.split_once("://")?;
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

#[derive(Clone, Debug, PartialEq)]
pub struct Receiver {
    dsn: Dsn,
    full: bool,
}

impl Receiver {
    fn new(dsn: Dsn, full: bool) -> Self {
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

struct Direct;

impl TransportFactory for Direct {
    fn create_transport_with_options(&self, options: TransportOptions) -> Arc<dyn Transport> {
        let options = ReqwestHttpTransportOptions::from(options);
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
