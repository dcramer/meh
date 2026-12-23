mod nat64;
#[cfg(test)]
mod tests;

use meh_link::{
    listen::{is_nearby, is_public},
    pretend, tls,
};
use reqwest::{
    Client, ClientBuilder,
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
};
use std::{
    ffi::OsString,
    fmt, io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{net::TcpStream, time::timeout};
use url::{Host, Url};

const CONNECTS_WITHIN: Duration = Duration::from_secs(5);
const STAYS_CONNECTED: Duration = Duration::from_secs(30);
const ENCRYPTED: u16 = 443;
const PROXIES: [&str; 4] = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"];

type Looking = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;
type LookUp = Arc<dyn Fn(String) -> Looking + Send + Sync>;

#[derive(Clone)]
struct Names {
    look_up: LookUp,
    is_nearby: fn(IpAddr) -> bool,
    pretend: Option<SocketAddr>,
}

#[derive(Debug, thiserror::Error)]
#[error("that name leads to no public address")]
struct NotPublic;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unreached {
    #[error("{NotPublic}")]
    NotPublic,
    #[error(
        "this device reaches the internet through a proxy, so meh can't check where that leads"
    )]
    BehindAProxy,
    #[error("{0}")]
    Failed(String),
}

impl Names {
    fn here() -> Option<Self> {
        match pretend::internet() {
            Some(at) => Some(Self::pretend(at)),
            None if is_behind_a_proxy(|name| std::env::var_os(name)) => None,
            None => Some(Self {
                look_up: Arc::new(|name| Box::pin(addresses_of(name))),
                is_nearby,
                pretend: None,
            }),
        }
    }

    fn pretend(at: SocketAddr) -> Self {
        Self {
            look_up: Arc::new(move |_| Box::pin(async move { Ok(vec![at.ip()]) })),
            is_nearby,
            pretend: Some(at),
        }
    }

    fn is_safe(&self, address: SocketAddr) -> bool {
        let ip = address.ip();
        Some(address) == self.pretend || is_public(ip) && !(self.is_nearby)(ip)
    }

    fn lets(&self, address: SocketAddr) -> bool {
        let is_usual = address.port() == ENCRYPTED || Some(address) == self.pretend;
        is_usual && self.is_safe(address)
    }

    async fn safe_ones(&self, name: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let found = (self.look_up)(name.to_owned()).await?;
        Ok(self.safe_among(found, port).await)
    }

    async fn safe_among(&self, mut found: Vec<IpAddr>, port: u16) -> Vec<SocketAddr> {
        let port = self.pretend.map_or(port, |at| at.port());
        self.leave_translated(&mut found).await;
        let all = found.into_iter().map(|ip| SocketAddr::new(ip, port));
        all.filter(|address| self.is_safe(*address)).collect()
    }

    async fn only_leads_out(&self, name: &str) -> bool {
        let Ok(found) = (self.look_up)(name.to_owned()).await else {
            return false;
        };
        let all = found.len();
        all > 0 && self.safe_among(found, ENCRYPTED).await.len() == all
    }

    async fn leave_translated(&self, found: &mut Vec<IpAddr>) {
        if !found.iter().any(IpAddr::is_ipv6) {
            return;
        }
        let Ok(answers) = (self.look_up)(nat64::ASKED.to_owned()).await else {
            return found.retain(IpAddr::is_ipv4);
        };
        let prefixes = nat64::prefixes(&answers);
        found.retain(|address| match address {
            IpAddr::V4(_) => true,
            IpAddr::V6(v6) => {
                let mut real = prefixes.iter().filter_map(|prefix| prefix.translates(*v6));
                real.all(|v4| is_public(v4.into()) && !(self.is_nearby)(v4.into()))
            }
        });
    }
}

impl Resolve for Names {
    fn resolve(&self, name: Name) -> Resolving {
        let names = self.clone();
        Box::pin(async move {
            let safe = names.safe_ones(name.as_str(), ENCRYPTED).await?;
            if safe.is_empty() {
                return Err(NotPublic.into());
            }
            Ok(Box::new(safe.into_iter()) as Addrs)
        })
    }
}

pub fn is_usual(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host(), Some(Host::Domain(_)))
}

#[derive(Clone)]
pub struct Internet {
    client: Option<Client>,
    names: Option<Names>,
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

fn is_behind_a_proxy(env: impl Fn(&str) -> Option<OsString>) -> bool {
    let is_set = |name| env(name).is_some_and(|proxy| !proxy.is_empty());
    PROXIES.into_iter().any(is_set)
}

async fn addresses_of(name: String) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name, ENCRYPTED)).await?;
    Ok(found.map(|address| address.ip()).collect())
}

pub async fn only_leads_out(name: &str) -> bool {
    match Names::here() {
        Some(names) => names.only_leads_out(name).await,
        None => false,
    }
}

fn as_meh_asks(builder: ClientBuilder) -> ClientBuilder {
    builder
        .user_agent("meh")
        .redirect(Policy::none())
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
        let names = Names::here();
        let trusted = names.as_ref().map(|_| tls::trusted_here());
        how.map(|how| {
            let builder = match &trusted {
                Some(trusted) => tls::trusting_only(trusted),
                None => tls::internet(),
            };
            Self::with(how(builder), names.clone())
        })
    }

    pub fn through_a_sandboxes_door() -> Self {
        let client = as_meh_asks(tls::internet()).build();
        Self {
            client: client.ok(),
            names: None,
        }
    }

    pub fn nowhere() -> Self {
        Self {
            client: None,
            names: None,
        }
    }

    pub fn pretend(at: SocketAddr, builder: ClientBuilder) -> Self {
        Self::with(builder, Some(Names::pretend(at)))
    }

    fn with(builder: ClientBuilder, names: Option<Names>) -> Self {
        let builder = as_meh_asks(builder).https_only(true);
        let builder = match &names {
            Some(names) => builder.dns_resolver(names.clone()).no_proxy(),
            None => builder,
        };
        let client = builder.build();
        if let Err(error) = &client {
            meh_telemetry::report!(error, "couldn't get ready to ask the internet");
        }
        Self {
            client: client.ok(),
            names,
        }
    }

    pub fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    pub async fn reaches(&self, name: &str, port: u16) -> Result<TcpStream, Unreached> {
        let names = self.names.as_ref().ok_or(Unreached::BehindAProxy)?;
        let failed = |why: io::Error| Unreached::Failed(why.to_string());
        let mut ended = Unreached::NotPublic;
        for address in names.safe_ones(name, port).await.map_err(failed)? {
            match timeout(CONNECTS_WITHIN, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(why)) => ended = failed(why),
                Err(_) => ended = Unreached::Failed("it took too long".to_owned()),
            }
        }
        Err(ended)
    }

    pub fn looks_names_up_itself(&self) -> bool {
        self.client.is_some() && self.names.is_some()
    }

    pub fn lets(&self, address: SocketAddr) -> bool {
        self.names.as_ref().is_some_and(|names| names.lets(address))
    }
}
