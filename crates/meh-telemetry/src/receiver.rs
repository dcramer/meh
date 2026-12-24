use sentry::{
    ClientOptions, Transport, TransportOptions, transports::ReqwestHttpTransportOptions, types::Dsn,
};
use std::{
    sync::{Arc, RwLock},
    time::Duration,
};
use uuid::Uuid;

static OURS: RwLock<Ours> = RwLock::new(Ours::BuiltIn);

const ANSWERS_WITHIN: Duration = Duration::from_secs(20);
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

    pub(crate) fn client(&self) -> reqwest::Result<reqwest::Client> {
        let client = reqwest::Client::builder().timeout(ANSWERS_WITHIN);
        if self.is_here() {
            client.no_proxy().pool_max_idle_per_host(0).build()
        } else {
            client.build()
        }
    }

    pub(crate) fn transport(&self) -> Option<Arc<dyn Transport>> {
        let options = ClientOptions::new().dsn(&self.dsn.to_string());
        let options = TransportOptions::try_from_client_options(&options)?;
        let options = ReqwestHttpTransportOptions::from(options);
        Some(Arc::new(match self.client() {
            Ok(client) => options.with_client(client).build(),
            Err(_) => options.build(),
        }))
    }
}
