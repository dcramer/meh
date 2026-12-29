use meh_daemon_common::internet::Internet;
use meh_link::{
    dns_guard::{AllButCloudMetadata, BoxError, PublicDnsResolver, was_kept_from_nearby},
    listen::leads_near,
    scoped_http::{RedirectPolicy, ScopedHttpClient},
    shared::is_this_device,
};
use reqwest::ClientBuilder;
use serde::{Deserialize, Serialize};
use std::{fmt, net::IpAddr, sync::Arc};
use url::{Host, Url};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    Internet,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Decided {
    pub(super) origin: String,
    pub(super) network: Network,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Open,
    Guarded,
    Undecided,
}

type Build = Arc<dyn Fn() -> ClientBuilder + Send + Sync>;

#[derive(Clone)]
pub struct ConnectorClients {
    build: Build,
    internet: Internet,
}

impl fmt::Debug for ConnectorClients {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConnectorClients")
    }
}

#[derive(Clone)]
pub struct ConnectorClient {
    pub http: ScopedHttpClient,
    names: Option<PublicDnsResolver>,
    all_but_metadata: AllButCloudMetadata,
}

pub(super) fn origin_of(url: &str) -> String {
    let url = Url::parse(url).ok();
    url.map_or_else(String::new, |url| url.origin().ascii_serialization())
}

fn ip_of(at: &Url) -> Option<IpAddr> {
    match at.host()? {
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(ip.into()),
        Host::Domain(_) => None,
    }
}

fn is_written_as_local(at: &Url) -> bool {
    is_this_device(at) || leads_near(at.as_str())
}

impl ConnectorClients {
    pub fn new(
        build: impl Fn() -> ClientBuilder + Send + Sync + 'static,
        internet: Internet,
    ) -> Self {
        Self {
            build: Arc::new(build),
            internet,
        }
    }

    pub fn access(&self, server: &Url, network: Option<Network>) -> Access {
        if is_written_as_local(server) || self.internet.names_for_a_connector(server).is_none() {
            return Access::Open;
        }
        match network {
            Some(Network::Internet) => Access::Guarded,
            Some(Network::Local) => Access::Open,
            None => Access::Undecided,
        }
    }

    pub fn learned(&self, server: &Url, client: &ConnectorClient) -> Option<Network> {
        let can_be_decided = self.access(server, None) == Access::Undecided;
        can_be_decided.then_some(match client.is_guarded() {
            true => Network::Internet,
            false => Network::Local,
        })
    }

    pub fn open(&self, server: &Url) -> reqwest::Result<ConnectorClient> {
        let names = self.internet.names_for_a_connector(server);
        let names = names.as_ref().map_or_else(
            AllButCloudMetadata::here,
            AllButCloudMetadata::as_looked_up_by,
        );
        let builder = (self.build)().dns_resolver(names.clone());
        Ok(ConnectorClient {
            http: ScopedHttpClient::made(builder, RedirectPolicy::SameOrigin)?,
            names: None,
            all_but_metadata: names,
        })
    }

    pub fn guarded(&self, server: &Url) -> reqwest::Result<ConnectorClient> {
        let Some(names) = self.internet.names_for_a_connector(server) else {
            return self.open(server);
        };
        let builder = (self.build)().no_proxy().dns_resolver(names.clone());
        Ok(ConnectorClient {
            http: ScopedHttpClient::made(builder, RedirectPolicy::SameOrigin)?,
            all_but_metadata: AllButCloudMetadata::as_looked_up_by(&names),
            names: Some(names),
        })
    }
}

impl ConnectorClient {
    pub fn strict(http: ScopedHttpClient) -> Self {
        Self {
            http,
            names: None,
            all_but_metadata: AllButCloudMetadata::here(),
        }
    }

    pub fn is_guarded(&self) -> bool {
        self.names.is_some()
    }

    pub async fn check(&self, at: &Url) -> Result<(), BoxError> {
        let ip = ip_of(at);
        match (&self.names, ip) {
            (Some(names), Some(ip)) => names.check_address(ip).await,
            (None, Some(ip)) => self.all_but_metadata.check_address(ip).await,
            (_, None) => Ok(()),
        }
    }

    pub async fn may_open_in_a_browser(&self, at: &Url) -> bool {
        let Some(names) = &self.names else {
            return true;
        };
        let leads_nearby = match (ip_of(at), at.host_str()) {
            (Some(ip), _) => {
                let checked = names.check_address(ip).await;
                checked.is_err_and(|why| was_kept_from_nearby(&*why))
            }
            (None, Some(name)) => is_written_as_local(at) || names.has_a_nearby_address(name).await,
            (None, None) => false,
        };
        !leads_nearby
    }
}
