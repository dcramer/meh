use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use meh_link::{
    api::ANNOUNCED_AS,
    listen::{self, Entrance, Through},
};
use meh_proto::id::DeviceId;
use std::net::{IpAddr, SocketAddr};

const LOOKS_AT_NETWORKS_S: u32 = 60;

pub struct Announcing {
    gateway: DeviceId,
    at: Vec<SocketAddr>,
    by: Option<ServiceDaemon>,
}

impl Announcing {
    pub fn new(gateway: DeviceId) -> Self {
        Self {
            gateway,
            at: vec![],
            by: None,
        }
    }

    pub fn keep_at(&mut self, ways: &[Entrance]) {
        let addresses = on_the_local_network(ways);
        if self.at == addresses {
            return;
        }
        self.stop();
        match announce(self.gateway, &addresses) {
            Ok(by) => self.by = by,
            Err(error) => tracing::warn!("exception.message" = %error, "couldn't be announced"),
        }
        self.at = addresses;
    }

    fn stop(&mut self) {
        if let Some(by) = self.by.take() {
            let _ = by.shutdown();
        }
    }
}

impl Drop for Announcing {
    fn drop(&mut self) {
        self.stop();
    }
}

fn on_the_local_network(ways: &[Entrance]) -> Vec<SocketAddr> {
    let is_local = |way: &&Entrance| {
        let ip = way.at.ip();
        way.through == Through::Network && !ip.is_unspecified() && !listen::is_public(ip)
    };
    ways.iter().filter(is_local).map(|way| way.at).collect()
}

fn announce(
    gateway: DeviceId,
    addresses: &[SocketAddr],
) -> Result<Option<ServiceDaemon>, mdns_sd::Error> {
    let Some(first) = addresses.first() else {
        return Ok(None);
    };
    let ips: Vec<IpAddr> = addresses.iter().map(SocketAddr::ip).collect();
    let by = ServiceDaemon::new()?;
    by.set_ip_check_interval(LOOKS_AT_NETWORKS_S)?;
    by.disable_interface(IfKind::All)?;
    by.enable_interface(ips.iter().map(|ip| IfKind::Addr(*ip)).collect::<Vec<_>>())?;
    let (name, host) = (gateway.to_string(), format!("{gateway}.local."));
    let service = ServiceInfo::new(ANNOUNCED_AS, &name, &host, &ips[..], first.port(), None)?;
    by.register(service)?;
    Ok(Some(by))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_announced_only_on_the_network_its_in() {
        let way = |through, at: &str| Entrance {
            through,
            at: at.parse().unwrap(),
        };
        let home = way(Through::Network, "192.168.1.24:7433");
        let others = [
            way(Through::Itself, "127.0.0.1:7433"),
            way(Through::Vpn, "100.101.102.103:7433"),
            way(Through::Vpn, "10.8.0.2:7433"),
            way(Through::Network, "0.0.0.0:7433"),
            way(Through::Network, "8.8.8.8:7433"),
        ];
        assert_eq!(on_the_local_network(&others), []);
        let all = [&others[..], &[home]].concat();
        assert_eq!(on_the_local_network(&all), [home.at]);
    }
}
