mod nat64;
#[cfg(test)]
mod tests;

use crate::{
    listen::{is_nearby, is_public},
    pretend,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use tokio::{net::TcpStream, time::timeout};

pub const CONNECTS_WITHIN: Duration = Duration::from_secs(5);
const ENCRYPTED: u16 = 443;

pub type Looking = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;
pub type LookUp = Arc<dyn Fn(String) -> Looking + Send + Sync>;

#[derive(Clone)]
pub struct Names {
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
    #[error("{0}")]
    Failed(String),
}

impl Names {
    pub fn of(look_up: LookUp, is_nearby: fn(IpAddr) -> bool, pretend: Option<SocketAddr>) -> Self {
        Self {
            look_up,
            is_nearby,
            pretend,
        }
    }

    pub fn here() -> Self {
        let pretends = pretend::internet().map(Self::pretend);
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
        let port = self.pretend.map_or(port, |at| at.port());
        self.leave_translated(&mut found).await;
        let all = found.into_iter().map(|ip| SocketAddr::new(ip, port));
        all.filter(|address| self.is_safe(*address)).collect()
    }

    pub async fn only_leads_out(&self, name: &str) -> bool {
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

    pub async fn reaches(&self, name: &str, port: u16) -> Result<TcpStream, Unreached> {
        let failed = |why: io::Error| Unreached::Failed(why.to_string());
        let mut ended = Unreached::NotPublic;
        for address in self.safe_ones(name, port).await.map_err(failed)? {
            match timeout(CONNECTS_WITHIN, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(why)) => ended = failed(why),
                Err(_) => ended = Unreached::Failed("it took too long".to_owned()),
            }
        }
        Err(ended)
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

async fn addresses_of(name: String) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name, ENCRYPTED)).await?;
    Ok(found.map(|address| address.ip()).collect())
}
