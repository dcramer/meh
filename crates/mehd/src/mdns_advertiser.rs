use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use meh_link::{
    api::ANNOUNCED_AS,
    listen::{self, Entrance, Through},
};
use meh_proto::id::DeviceId;
use std::net::{IpAddr, SocketAddr};

const IP_CHECK_INTERVAL_SECS: u32 = 60;

pub struct MdnsAdvertiser {
    gateway: DeviceId,
    addresses: Vec<SocketAddr>,
    daemon: Option<ServiceDaemon>,
}

impl MdnsAdvertiser {
    pub fn new(gateway: DeviceId) -> Self {
        Self {
            gateway,
            addresses: vec![],
            daemon: None,
        }
    }

    pub fn update(&mut self, entrances: &[Entrance]) {
        let addresses = local_network_addresses(entrances);
        if self.addresses == addresses {
            return;
        }
        self.stop();
        match register_service(self.gateway, &addresses) {
            Ok(daemon) => self.daemon = daemon,
            Err(error) => tracing::warn!("exception.message" = %error, "couldn't be announced"),
        }
        self.addresses = addresses;
    }

    fn stop(&mut self) {
        if let Some(daemon) = self.daemon.take() {
            let _ = daemon.shutdown();
        }
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        self.stop();
    }
}

fn local_network_addresses(entrances: &[Entrance]) -> Vec<SocketAddr> {
    let is_local = |entrance: &&Entrance| {
        let ip = entrance.at.ip();
        entrance.through == Through::Network && !ip.is_unspecified() && !listen::is_public(ip)
    };
    entrances
        .iter()
        .filter(is_local)
        .map(|entrance| entrance.at)
        .collect()
}

fn register_service(
    gateway: DeviceId,
    addresses: &[SocketAddr],
) -> Result<Option<ServiceDaemon>, mdns_sd::Error> {
    let Some(first) = addresses.first() else {
        return Ok(None);
    };
    let ips: Vec<IpAddr> = addresses.iter().map(SocketAddr::ip).collect();
    let daemon = ServiceDaemon::new()?;
    daemon.set_ip_check_interval(IP_CHECK_INTERVAL_SECS)?;
    daemon.disable_interface(IfKind::All)?;
    daemon.enable_interface(ips.iter().map(|ip| IfKind::Addr(*ip)).collect::<Vec<_>>())?;
    let (name, host) = (gateway.to_string(), format!("{gateway}.local."));
    let service = ServiceInfo::new(ANNOUNCED_AS, &name, &host, &ips[..], first.port(), None)?;
    daemon.register(service)?;
    Ok(Some(daemon))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_announced_only_on_the_network_its_in() {
        let entrance = |through, at: &str| Entrance {
            through,
            at: at.parse().unwrap(),
        };
        let home = entrance(Through::Network, "192.168.1.24:7433");
        let others = [
            entrance(Through::Itself, "127.0.0.1:7433"),
            entrance(Through::Vpn, "100.101.102.103:7433"),
            entrance(Through::Vpn, "10.8.0.2:7433"),
            entrance(Through::Network, "0.0.0.0:7433"),
            entrance(Through::Network, "8.8.8.8:7433"),
        ];
        assert_eq!(local_network_addresses(&others), []);
        let all = [&others[..], &[home]].concat();
        assert_eq!(local_network_addresses(&all), [home.at]);
    }
}
