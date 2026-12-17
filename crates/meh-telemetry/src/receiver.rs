use sentry::{
    ClientOptions, Transport, TransportFactory, TransportOptions,
    transports::{DefaultTransportFactory, ReqwestHttpTransportOptions},
    types::Dsn,
};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

static OURS: RwLock<Ours> = RwLock::new(Ours::BuiltIn);

const BUILT_IN: Option<&str> = option_env!("MEH_SENTRY_DSN");

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Ours {
    #[default]
    BuiltIn,
    Nowhere,
    At(String),
}

impl Ours {
    pub(crate) fn follow(self) {
        if let Ok(mut ours) = OURS.write() {
            *ours = self;
        }
    }

    fn instead_of(&self, built_in: Dsn) -> Option<Dsn> {
        match self {
            Self::BuiltIn => Some(built_in),
            Self::Nowhere => None,
            Self::At(dsn) => dsn.parse().ok(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub share: bool,
    pub dsn: Option<String>,
    pub full: bool,
    pub install: Option<Uuid>,
}

impl Setting {
    pub(crate) fn receiver(&self) -> Option<Receiver> {
        if !self.share {
            return None;
        }
        let receiver = match &self.dsn {
            Some(dsn) => Receiver::new(dsn.trim().parse().ok()?, self.full),
            None => Receiver::new(ours()?, false),
        };
        Some(Receiver {
            install: self.install,
            ..receiver
        })
    }
}

pub fn is_built_in() -> bool {
    ours().is_some()
}

fn ours() -> Option<Dsn> {
    OURS.read().ok()?.instead_of(built_in()?)
}

fn built_in() -> Option<Dsn> {
    BUILT_IN?.parse().ok()
}

pub fn is_dsn(text: &str) -> bool {
    text.trim().parse::<Dsn>().is_ok()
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
    install: Option<Uuid>,
}

impl Receiver {
    fn new(dsn: Dsn, full: bool) -> Self {
        let place = |dsn: &Dsn| (dsn.host().to_owned(), dsn.project_id().to_string());
        let mut all_ours = built_in().into_iter().chain(ours());
        let is_ours = all_ours.any(|ours| place(&ours) == place(&dsn));
        Self {
            full: full && !is_ours,
            dsn,
            install: None,
        }
    }

    pub(crate) fn own(address: &str) -> Option<Self> {
        Some(Self {
            dsn: address.parse().ok()?,
            full: true,
            install: None,
        })
    }

    pub(crate) fn install(&self) -> Option<Uuid> {
        self.install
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

    #[test]
    fn reports_go_only_to_the_address_somebody_said_yes_to() {
        let yes = Setting {
            share: true,
            dsn: Some(" https://a@example.com/2 ".into()),
            full: true,
            install: None,
        };
        let found = yes.receiver().unwrap();
        assert_eq!(
            (found.place().as_str(), found.is_full()),
            ("example.com", true)
        );
        let no = Setting {
            share: false,
            ..yes.clone()
        };
        assert_eq!(no.receiver(), None);
        let cleaned = Setting { full: false, ..yes };
        assert!(!cleaned.receiver().unwrap().is_full());
        let garbled = Setting {
            share: true,
            dsn: Some("example.com".into()),
            full: false,
            install: None,
        };
        assert_eq!(garbled.receiver(), None);
    }

    #[test]
    fn our_own_address_can_change_or_go_away() {
        let built_in = || "https://a@one.example.com/1".parse::<Dsn>().unwrap();
        let goes_to = |ours: Ours| Some(ours.instead_of(built_in())?.host().to_owned());
        assert_eq!(goes_to(Ours::BuiltIn).as_deref(), Some("one.example.com"));
        let another = Ours::At("https://b@two.example.com/2".into());
        assert_eq!(goes_to(another).as_deref(), Some("two.example.com"));
        assert_eq!(goes_to(Ours::Nowhere), None);
        assert_eq!(goes_to(Ours::At("two.example.com".into())), None);
    }

    #[test]
    fn a_copy_without_an_address_is_never_given_one() {
        assert_eq!(built_in(), None, "tests are built without one");
        Ours::At("https://b@two.example.com/2".into()).follow();
        assert!(!is_built_in());
        let yes = Setting {
            share: true,
            ..Setting::default()
        };
        assert_eq!(yes.receiver(), None);
        Ours::BuiltIn.follow();
    }

    #[test]
    fn sentry_local_is_an_address_like_any_other() {
        let local = "http://meh@localhost:8969/1";
        assert!(is_dsn(local));
        let setting = Setting {
            share: true,
            dsn: Some(local.into()),
            full: false,
            install: None,
        };
        assert_eq!(setting.receiver().unwrap().place(), "sentry local");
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
    fn only_this_device_counts_as_here() {
        let here = |dsn: &str| is_here(&dsn.parse().unwrap());
        assert!(here("http://a@localhost:8969/0"));
        assert!(here("http://a@127.0.0.1:8969/0"));
        assert!(!here("https://a@o1.ingest.sentry.io/1"));
        assert!(!here("https://a@localhost.example.com/1"));
    }
}
