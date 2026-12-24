#[cfg(test)]
mod tests;

use meh_link::{
    names::{self, CONNECTS_WITHIN, Names},
    pretend, tls,
};
use reqwest::{Client, ClientBuilder, Response, redirect::Policy};
use std::{ffi::OsString, fmt, net::SocketAddr, time::Duration};
use tokio::net::TcpStream;
use url::{Host, Url};

const STAYS_CONNECTED: Duration = Duration::from_secs(30);
const PROXIES: [&str; 4] = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unreached {
    #[error(
        "this device reaches the internet through a proxy, so meh can't check where that leads"
    )]
    BehindAProxy,
    #[error(transparent)]
    Names(#[from] names::Unreached),
}

pub fn is_usual(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host(), Some(Host::Domain(_)))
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

fn names_here() -> Option<Names> {
    let is_behind = || is_behind_a_proxy(|name| std::env::var_os(name));
    (pretend::internet().is_some() || !is_behind()).then(Names::here)
}

pub async fn only_leads_out(name: &str) -> bool {
    match names_here() {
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
        let names = names_here();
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
        Ok(names.reaches(name, port).await?)
    }

    pub fn looks_names_up_itself(&self) -> bool {
        self.client.is_some() && self.names.is_some()
    }

    pub fn lets(&self, address: SocketAddr) -> bool {
        self.names.as_ref().is_some_and(|names| names.lets(address))
    }
}
