#[cfg(test)]
mod tests;

use axum::http::Uri;
use hyper_util::client::proxy::matcher::Matcher;
use meh_link::{
    dev_overrides,
    dns_guard::{self, CONNECTS_WITHIN, PublicDnsResolver},
    scoped_http::{RedirectPolicy, ScopedHttpClient},
    tls,
};
use reqwest::{Client, ClientBuilder, Proxy, Response};
use std::{
    ffi::{OsStr, OsString},
    fmt,
    net::SocketAddr,
    time::Duration,
};
use tokio::net::TcpStream;
use url::Url;

const STAYS_CONNECTED: Duration = Duration::from_secs(30);
const PROXIES: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"];
const HTTP_PROXIES: [&str; 4] = ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unreached {
    #[error(
        "this device reaches the internet through a proxy, so meh can't check where that leads"
    )]
    BehindAProxy,
    #[error(transparent)]
    Names(#[from] dns_guard::ConnectError),
}

pub async fn at_most(most: usize, mut reply: Response) -> Option<Vec<u8>> {
    let mut bytes = vec![];
    while let Some(chunk) = reply.chunk().await.ok()? {
        if bytes.len() + chunk.len() > most {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

#[derive(Clone)]
pub struct Internet {
    sender: Option<ScopedHttpClient>,
    names: Option<PublicDnsResolver>,
    connector_proxies: ConnectorProxies,
}

#[derive(Clone, Copy, Default)]
struct ConnectorProxies {
    http: bool,
    https: bool,
}

impl ConnectorProxies {
    fn here() -> Self {
        let is_set = |name: &str| std::env::var_os(name).is_some_and(|proxy| !proxy.is_empty());
        Self {
            http: HTTP_PROXIES.into_iter().any(is_set),
            https: PROXIES.into_iter().any(is_set),
        }
    }
}

impl fmt::Debug for Internet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the internet")
    }
}

impl PartialEq for Internet {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Default for Internet {
    fn default() -> Self {
        Self::nowhere()
    }
}

#[derive(Clone)]
enum Leads {
    By(PublicDnsResolver),
    Through(OsString),
}

fn the_proxy(env: impl Fn(&str) -> Option<OsString>) -> Option<OsString> {
    let mut all = PROXIES.into_iter().filter_map(env);
    all.find(|proxy| !proxy.is_empty())
}

#[derive(Debug, thiserror::Error)]
enum NotReady {
    #[error("the proxy this computer names isn't one meh can use")]
    AnotherKindOfProxy,
    #[error("{0}")]
    Failed(reqwest::Error),
}

impl From<reqwest::Error> for NotReady {
    fn from(error: reqwest::Error) -> Self {
        Self::Failed(error.without_url())
    }
}

fn through(proxy: &OsStr) -> Result<Proxy, NotReady> {
    let another_kind = || NotReady::AnotherKindOfProxy;
    let proxy = proxy.to_str().ok_or_else(another_kind)?;
    let at = match proxy.contains("://") {
        true => Url::parse(proxy),
        false => Url::parse(&format!("http://{proxy}")),
    };
    let at = at.map_err(|_| another_kind())?;
    let matches = Matcher::builder().all(at.to_string()).build();
    let is_used = matches.intercept(&Uri::from_static("https://meh.tools"));
    is_used.ok_or_else(another_kind)?;
    Ok(Proxy::all(at)?)
}

impl Leads {
    fn here() -> Self {
        let proxy = the_proxy(|name| std::env::var_os(name));
        let proxy = proxy.filter(|_| dev_overrides::internet().is_none());
        proxy.map_or_else(|| Self::By(PublicDnsResolver::here()), Self::Through)
    }
}

pub async fn only_leads_out(name: &str) -> bool {
    match Leads::here() {
        Leads::By(names) => names.only_leads_out(name).await,
        Leads::Through(_) => false,
    }
}

fn as_meh_asks(builder: ClientBuilder) -> ClientBuilder {
    builder
        .user_agent("meh")
        .referer(false)
        .connect_timeout(CONNECTS_WITHIN)
        .pool_idle_timeout(STAYS_CONNECTED)
}

impl Internet {
    pub fn usual() -> Self {
        let [internet] = Self::made([|builder| builder]);
        internet
    }

    pub fn usual_and_one_that_can_switch_protocols() -> [Self; 2] {
        Self::made([|builder| builder, ClientBuilder::http1_only])
    }

    fn made<const N: usize>(how: [fn(ClientBuilder) -> ClientBuilder; N]) -> [Self; N] {
        let leads = Leads::here();
        let trusted = matches!(leads, Leads::By(_)).then(tls::trusted_here);
        how.map(|how| {
            let builder = match &trusted {
                Some(trusted) => tls::trusting_only(trusted),
                None => tls::internet(),
            };
            Self {
                connector_proxies: ConnectorProxies::here(),
                ..Self::with(how(builder), leads.clone())
            }
        })
    }

    pub fn through_sandbox_proxy() -> Self {
        let sender = ScopedHttpClient::made(as_meh_asks(tls::internet()), RedirectPolicy::Never);
        Self {
            sender: sender.ok(),
            names: None,
            connector_proxies: ConnectorProxies::default(),
        }
    }

    pub fn nowhere() -> Self {
        Self {
            sender: None,
            names: None,
            connector_proxies: ConnectorProxies::default(),
        }
    }

    pub fn pretend(at: SocketAddr, builder: ClientBuilder) -> Self {
        Self::with(builder, Leads::By(PublicDnsResolver::pretend(at)))
    }

    fn with(builder: ClientBuilder, leads: Leads) -> Self {
        let builder = as_meh_asks(builder).https_only(true).no_proxy();
        let (builder, names) = match leads {
            Leads::By(names) => (Ok(builder.dns_resolver(names.clone())), Some(names)),
            Leads::Through(proxy) => {
                let proxy = through(&proxy);
                (proxy.map(|proxy| builder.proxy(proxy)), None)
            }
        };
        let sender =
            builder.and_then(|builder| Ok(ScopedHttpClient::made(builder, RedirectPolicy::Never)?));
        if let Err(error) = &sender {
            meh_telemetry::report!(error, "couldn't get ready to ask the internet");
        }
        Self {
            sender: sender.ok(),
            names,
            connector_proxies: ConnectorProxies::default(),
        }
    }

    pub fn client(&self) -> Option<&Client> {
        self.sender().map(ScopedHttpClient::client)
    }

    pub fn sender(&self) -> Option<&ScopedHttpClient> {
        self.sender.as_ref()
    }

    pub async fn reaches(&self, name: &str, port: u16) -> Result<TcpStream, Unreached> {
        let names = self.names.as_ref().ok_or(Unreached::BehindAProxy)?;
        Ok(names.reaches(name, port).await?)
    }

    pub fn names_for_a_connector(&self, at: &Url) -> Option<PublicDnsResolver> {
        let is_behind_a_proxy = match at.scheme() {
            "http" => self.connector_proxies.http,
            _ => self.connector_proxies.https,
        };
        let names = self.names.clone().filter(|_| !is_behind_a_proxy);
        names.map(PublicDnsResolver::at_any_port)
    }

    pub async fn is_public(&self, name: &str) -> Result<bool, Unreached> {
        let names = self.names.as_ref().ok_or(Unreached::BehindAProxy)?;
        let failed = |why: std::io::Error| dns_guard::ConnectError::Failed(why.to_string());
        Ok(names.is_public(name).await.map_err(failed)?)
    }

    pub fn looks_names_up_itself(&self) -> bool {
        self.sender.is_some() && self.names.is_some()
    }

    pub fn lets(&self, address: SocketAddr) -> bool {
        self.names.as_ref().is_some_and(|names| names.lets(address))
    }

    #[cfg(any(test, feature = "test"))]
    pub fn led_by(
        builder: ClientBuilder,
        look_up: impl Fn(&str) -> Vec<&'static str> + Send + Sync + 'static,
        pretend: Option<SocketAddr>,
    ) -> Self {
        let look_up: meh_link::dns_guard::LookUp = std::sync::Arc::new(move |name| {
            let found = look_up(&name).into_iter().map(|at| at.parse().unwrap());
            let found: Vec<_> = found.collect();
            Box::pin(async move {
                match found.is_empty() {
                    true => Err(std::io::ErrorKind::NotFound.into()),
                    false => Ok(found),
                }
            })
        });
        Self::with(
            builder,
            Leads::By(PublicDnsResolver::of(look_up, |_| false, pretend)),
        )
    }

    #[cfg(any(test, feature = "test"))]
    pub async fn serves_over_tls(router: axum::Router) -> SocketAddr {
        let certificate = meh_link::tls::GatewayCertificate::generate().unwrap();
        let config = std::sync::Arc::new(certificate.server_config().unwrap());
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let listener = meh_link::listen::encrypt(listener, config.into(), None).unwrap();
        let at = listener.address;
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        at
    }
}
