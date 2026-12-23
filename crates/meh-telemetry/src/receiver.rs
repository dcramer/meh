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
    pub install: Option<Uuid>,
}

impl Setting {
    pub(crate) fn receiver(&self) -> Option<Receiver> {
        let ours = Receiver::ours().filter(|_| self.share)?;
        Some(Receiver {
            install: self.install,
            ..ours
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
    #[cfg(any(test, feature = "test"))]
    if let Some(address) = crate::testing::built_in() {
        return address.parse().ok();
    }
    BUILT_IN?.parse().ok()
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
    install: Option<Uuid>,
}

impl Receiver {
    pub(crate) fn ours() -> Option<Self> {
        let install = None;
        ours().map(|dsn| Self { dsn, install })
    }

    pub(crate) fn at(address: &str) -> Option<Self> {
        let dsn = address.parse().ok()?;
        Some(Self { dsn, install: None })
    }

    #[cfg(any(test, feature = "test"))]
    pub(crate) fn is_for(&mut self, install: Uuid) {
        self.install = Some(install);
    }

    pub(crate) fn install(&self) -> Option<Uuid> {
        self.install
    }

    pub fn is_here(&self) -> bool {
        is_here(&self.dsn)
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
    fn reports_go_only_to_the_address_thats_built_in_and_only_after_a_yes() {
        let goes_to = |share| {
            let install = Some(Uuid::from_u128(7));
            let receiver = Setting { share, install }.receiver()?;
            Some((receiver.place(), receiver.install()))
        };
        assert_eq!(goes_to(true), None, "tests are built without one");
        crate::testing::build_in("https://a@example.com/2");
        let ours = Some(("example.com".to_owned(), Some(Uuid::from_u128(7))));
        assert_eq!(goes_to(true), ours);
        assert_eq!(goes_to(false), None);
        assert_eq!(Setting::default().receiver(), None);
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
    fn nothing_is_sent_on_a_connection_that_may_have_been_dropped() {
        use std::io::{Read, Write};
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
        let address = format!("http://a@127.0.0.1:{port}/0");
        let transport = Receiver::at(&address).unwrap().transport().unwrap();
        for _ in 0..2 {
            transport.send_envelope(sentry::protocol::Event::default().into());
            meh_testing::next_from(&hear);
        }
        std::mem::forget(transport);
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
