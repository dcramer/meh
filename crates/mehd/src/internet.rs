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

impl Names {
    fn lets(&self, address: SocketAddr) -> bool {
        let (ip, port) = (address.ip(), address.port());
        Some(address) == self.pretend || port == ENCRYPTED && is_public(ip) && !(self.is_nearby)(ip)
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
                real.all(|v4| is_public(v4.into()))
            }
        });
    }
}

impl Resolve for Names {
    fn resolve(&self, name: Name) -> Resolving {
        let (names, found) = (self.clone(), (self.look_up)(name.as_str().to_owned()));
        Box::pin(async move {
            let port = names.pretend.map_or(ENCRYPTED, |at| at.port());
            let mut found = found.await?;
            names.leave_translated(&mut found).await;
            let all = found.into_iter();
            let all = all.map(|address| SocketAddr::new(address, port));
            let safe: Vec<_> = all.filter(|address| names.lets(*address)).collect();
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

impl Internet {
    pub fn usual() -> Self {
        match pretend::internet() {
            Some(at) => Self::pretend(at, tls::internet_checked_here()),
            None if is_behind_a_proxy(|name| std::env::var_os(name)) => {
                Self::with(tls::internet(), None)
            }
            None => {
                let look_up: LookUp = Arc::new(|name| Box::pin(addresses_of(name)));
                let names = Names {
                    look_up,
                    is_nearby,
                    pretend: None,
                };
                Self::with(tls::internet_checked_here(), Some(names))
            }
        }
    }

    pub fn nowhere() -> Self {
        Self {
            client: None,
            names: None,
        }
    }

    pub fn pretend(at: SocketAddr, builder: ClientBuilder) -> Self {
        let look_up: LookUp = Arc::new(move |_| Box::pin(async move { Ok(vec![at.ip()]) }));
        let names = Names {
            look_up,
            is_nearby,
            pretend: Some(at),
        };
        Self::with(builder, Some(names))
    }

    fn with(builder: ClientBuilder, names: Option<Names>) -> Self {
        let builder = builder
            .https_only(true)
            .user_agent("meh")
            .redirect(Policy::none())
            .referer(false)
            .connect_timeout(CONNECTS_WITHIN)
            .pool_idle_timeout(STAYS_CONNECTED);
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

    pub fn looks_names_up_itself(&self) -> bool {
        self.client.is_some() && self.names.is_some()
    }

    pub fn lets(&self, address: SocketAddr) -> bool {
        self.names.as_ref().is_some_and(|names| names.lets(address))
    }
}
