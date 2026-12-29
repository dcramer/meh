mod nat64;
#[cfg(test)]
mod tests;

use crate::{
    dev_overrides,
    listen::{is_nearby, is_public},
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    error::Error,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{net::TcpStream, time::timeout};

pub const CONNECTS_WITHIN: Duration = Duration::from_secs(5);
const ENCRYPTED: u16 = 443;
const CLOUD_METADATA_V4: [Ipv4Addr; 4] = [
    Ipv4Addr::new(169, 254, 169, 254),
    Ipv4Addr::new(169, 254, 170, 2),
    Ipv4Addr::new(168, 63, 129, 16),
    Ipv4Addr::new(100, 100, 100, 200),
];
const CLOUD_METADATA_V6: [Ipv6Addr; 2] = [
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254),
];

pub type Looking = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;
pub type LookUp = Arc<dyn Fn(String) -> Looking + Send + Sync>;

#[derive(Clone)]
pub struct PublicDnsResolver {
    look_up: LookUp,
    is_nearby: fn(IpAddr) -> bool,
    pretend: Option<SocketAddr>,
    port: u16,
}

#[derive(Debug, thiserror::Error)]
#[error("that name leads to no public address")]
struct NotPublic;

#[derive(Debug, thiserror::Error)]
#[error("couldn't tell where that address leads")]
struct Undetermined;

#[derive(Debug, thiserror::Error)]
#[error("that name leads to a cloud's metadata")]
struct CloudMetadata;

pub type BoxError = Box<dyn Error + Send + Sync>;

fn has<T: Error + 'static>(error: &(dyn Error + 'static)) -> bool {
    let mut next = Some(error);
    while let Some(error) = next {
        if error.is::<T>() {
            return true;
        }
        next = error.source();
    }
    false
}

pub fn was_kept_from_nearby(error: &(dyn Error + 'static)) -> bool {
    has::<NotPublic>(error)
}

pub fn was_kept_from_cloud_metadata(error: &(dyn Error + 'static)) -> bool {
    has::<CloudMetadata>(error)
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error("{NotPublic}")]
    NotPublic,
    #[error("{0}")]
    Failed(String),
}

impl PublicDnsResolver {
    pub fn of(look_up: LookUp, is_nearby: fn(IpAddr) -> bool, pretend: Option<SocketAddr>) -> Self {
        Self {
            look_up,
            is_nearby,
            pretend,
            port: ENCRYPTED,
        }
    }

    #[must_use]
    pub fn at_any_port(self) -> Self {
        Self { port: 0, ..self }
    }

    pub fn here() -> Self {
        let pretends = dev_overrides::internet().map(Self::pretend);
        pretends.unwrap_or_else(|| {
            let look_up: LookUp = Arc::new(|name| Box::pin(addresses_of(name)));
            Self::of(look_up, is_nearby, None)
        })
    }

    pub fn pretend(at: SocketAddr) -> Self {
        let look_up: LookUp = Arc::new(move |_| Box::pin(async move { Ok(vec![at.ip()]) }));
        Self::of(look_up, is_nearby, Some(at))
    }

    fn is_safe(&self, address: SocketAddr) -> bool {
        let ip = address.ip();
        Some(address) == self.pretend || is_public(ip) && !(self.is_nearby)(ip)
    }

    pub fn lets(&self, address: SocketAddr) -> bool {
        let is_usual = address.port() == ENCRYPTED || Some(address) == self.pretend;
        is_usual && self.is_safe(address)
    }

    async fn safe_ones(&self, name: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let found = (self.look_up)(name.to_owned()).await?;
        Ok(self.safe_among(found, port).await)
    }

    async fn safe_among(&self, mut found: Vec<IpAddr>, port: u16) -> Vec<SocketAddr> {
        self.leave_translated(&mut found).await;
        self.public_among(found, port)
    }

    fn public_among(&self, found: Vec<IpAddr>, port: u16) -> Vec<SocketAddr> {
        let port = self.pretend.map_or(port, |at| at.port());
        let all = found.into_iter().map(|ip| SocketAddr::new(ip, port));
        all.filter(|address| self.is_safe(*address)).collect()
    }

    async fn public_ones(&self, mut found: Vec<IpAddr>) -> Result<Vec<SocketAddr>, BoxError> {
        if found.is_empty() {
            return Err(io::Error::from(io::ErrorKind::NotFound).into());
        }
        found.retain(|ip| self.looks_public(*ip));
        if found.is_empty() {
            return Err(NotPublic.into());
        }
        let is_told = self.leave_translated(&mut found).await;
        match found.is_empty() {
            true if !is_told => Err(Undetermined.into()),
            true => Err(NotPublic.into()),
            false => Ok(self.public_among(found, self.port)),
        }
    }

    fn looks_public(&self, ip: IpAddr) -> bool {
        !self.public_among(vec![ip], self.port).is_empty()
    }

    pub async fn check_address(&self, address: IpAddr) -> Result<(), BoxError> {
        self.public_ones(vec![address]).await.map(drop)
    }

    pub async fn has_a_nearby_address(&self, name: &str) -> bool {
        let Ok(mut found) = (self.look_up)(name.to_owned()).await else {
            return false;
        };
        if found.iter().any(|ip| !self.looks_public(*ip)) {
            return true;
        }
        let all = found.len();
        self.leave_translated(&mut found).await && found.len() < all
    }

    pub async fn only_leads_out(&self, name: &str) -> bool {
        self.is_public(name).await.unwrap_or(false)
    }

    pub async fn is_public(&self, name: &str) -> io::Result<bool> {
        let found = (self.look_up)(name.to_owned()).await?;
        let all = found.len();
        if all == 0 {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(self.safe_among(found, ENCRYPTED).await.len() == all)
    }

    async fn leave_translated(&self, found: &mut Vec<IpAddr>) -> bool {
        if !found.iter().any(IpAddr::is_ipv6) {
            return true;
        }
        let Ok(answers) = (self.look_up)(nat64::ASKED.to_owned()).await else {
            found.retain(IpAddr::is_ipv4);
            return false;
        };
        let prefixes = nat64::prefixes(&answers);
        found.retain(|address| match address {
            IpAddr::V4(_) => true,
            IpAddr::V6(v6) => {
                let mut real = prefixes.iter().filter_map(|prefix| prefix.translates(*v6));
                real.all(|v4| is_public(v4.into()) && !(self.is_nearby)(v4.into()))
            }
        });
        true
    }

    pub async fn reaches(&self, name: &str, port: u16) -> Result<TcpStream, ConnectError> {
        let failed = |why: io::Error| ConnectError::Failed(why.to_string());
        let mut ended = ConnectError::NotPublic;
        for address in self.safe_ones(name, port).await.map_err(failed)? {
            match timeout(CONNECTS_WITHIN, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(why)) => ended = failed(why),
                Err(_) => ended = ConnectError::Failed("it took too long".to_owned()),
            }
        }
        Err(ended)
    }
}

impl Resolve for PublicDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let names = self.clone();
        Box::pin(async move {
            let found = (names.look_up)(name.as_str().to_owned()).await?;
            let public = names.public_ones(found).await?;
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

#[derive(Clone)]
pub struct AllButCloudMetadata {
    look_up: LookUp,
}

impl AllButCloudMetadata {
    pub fn here() -> Self {
        Self {
            look_up: Arc::new(|name| Box::pin(addresses_of(name))),
        }
    }

    pub fn as_looked_up_by(names: &PublicDnsResolver) -> Self {
        Self {
            look_up: names.look_up.clone(),
        }
    }
}

fn is_cloud_metadata(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => CLOUD_METADATA_V4.contains(&v4),
        IpAddr::V6(v6) => CLOUD_METADATA_V6.contains(&v6),
    }
}

impl AllButCloudMetadata {
    async fn others_among(&self, mut found: Vec<IpAddr>) -> Result<Vec<IpAddr>, BoxError> {
        if found.is_empty() {
            return Err(io::Error::from(io::ErrorKind::NotFound).into());
        }
        let may_be_translated_metadata = |ip: &IpAddr| match ip {
            IpAddr::V6(v6) => {
                nat64::translated_by_any_prefix(*v6).any(|v4| is_cloud_metadata(v4.into()))
            }
            IpAddr::V4(_) => false,
        };
        let answers = match found.iter().any(may_be_translated_metadata) {
            true => (self.look_up)(nat64::ASKED.to_owned()).await,
            false => Ok(vec![]),
        };
        let mut prefixes = nat64::prefixes(&answers.unwrap_or_default());
        prefixes.push(nat64::usual());
        found.retain(|ip| {
            let mut translated = prefixes.iter().filter_map(|prefix| match ip {
                IpAddr::V6(v6) => prefix.translates(*v6),
                IpAddr::V4(_) => None,
            });
            !is_cloud_metadata(*ip) && !translated.any(|v4| is_cloud_metadata(v4.into()))
        });
        match found.is_empty() {
            true => Err(CloudMetadata.into()),
            false => Ok(found),
        }
    }

    pub async fn check_address(&self, address: IpAddr) -> Result<(), BoxError> {
        self.others_among(vec![address]).await.map(drop)
    }
}

impl Resolve for AllButCloudMetadata {
    fn resolve(&self, name: Name) -> Resolving {
        let its = self.clone();
        Box::pin(async move {
            let found = (its.look_up)(name.as_str().to_owned()).await?;
            let others = its.others_among(found).await?.into_iter();
            Ok(Box::new(others.map(|ip| SocketAddr::new(ip, 0))) as Addrs)
        })
    }
}

async fn addresses_of(name: String) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name, ENCRYPTED)).await?;
    Ok(found.map(|address| address.ip()).collect())
}
