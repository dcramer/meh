use sentry::{
    ClientOptions, Transport, TransportFactory, TransportOptions,
    transports::{DefaultTransportFactory, ReqwestHttpTransportOptions},
    types::Dsn,
};
use std::sync::Arc;

const BUILT_IN: Option<&str> = option_env!("MEH_SENTRY_DSN");

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub share: bool,
    pub dsn: Option<String>,
    pub full: bool,
}

impl Setting {
    pub(crate) fn receiver(&self) -> Option<Receiver> {
        if !self.share {
            return None;
        }
        match &self.dsn {
            Some(dsn) => Some(Receiver::new(dsn.trim().parse().ok()?, self.full)),
            None => Some(Receiver::new(built_in()?, false)),
        }
    }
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

    #[test]
    fn reports_go_only_to_the_address_somebody_said_yes_to() {
        let yes = Setting {
            share: true,
            dsn: Some(" https://a@example.com/2 ".into()),
            full: true,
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
        };
        assert_eq!(garbled.receiver(), None);
    }

    #[test]
    fn sentry_local_is_an_address_like_any_other() {
        let local = "http://meh@localhost:8969/1";
        assert!(is_dsn(local));
        let setting = Setting {
            share: true,
            dsn: Some(local.into()),
            full: false,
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
