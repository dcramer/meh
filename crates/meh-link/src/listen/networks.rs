use super::{is_private, is_shared, own_towards};
use if_addrs::Interface;
use std::{net::IpAddr, path::Path, sync::Once};

const THE_INTERNET: [u8; 4] = [1, 1, 1, 1];
const CARDS_OF_LINUX: &str = "/sys/class/net";
const ZEROTIER: [&str; 2] = ["zt", "feth"];
const FOR_GUESTS_ON_WINDOWS: [&str; 3] = ["vEthernet", "VMware", "VirtualBox"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Through {
    Network,
    Vpn,
    OnlyOut,
    Itself,
}

struct Own {
    name: String,
    ip: IpAddr,
    is_p2p: bool,
    is_all_there_is: bool,
}

pub(super) struct Networks {
    all: Vec<Own>,
    towards_the_internet: Option<IpAddr>,
    is_a_card: fn(&str) -> bool,
}

impl Networks {
    pub fn here() -> Self {
        let all = if_addrs::get_if_addrs().unwrap_or_else(|error| {
            static SAID: Once = Once::new();
            SAID.call_once(|| {
                tracing::warn!("exception.message" = %error, "couldn't list this computer's networks");
            });
            vec![]
        });
        let all = all.into_iter().filter(Interface::is_oper_up);
        let all = all.map(|it| Own {
            ip: it.ip(),
            is_p2p: it.is_p2p(),
            is_all_there_is: matches!(&it.addr, if_addrs::IfAddr::V4(v4) if v4.prefixlen == 32),
            name: it.name,
        });
        Self {
            all: all.collect(),
            towards_the_internet: own_towards(THE_INTERNET.into()).ok(),
            is_a_card,
        }
    }

    pub fn private(&self) -> Vec<(IpAddr, Through)> {
        let main = self.towards_the_internet.into_iter();
        let main = main.map(|ip| (ip, self.through(ip)));
        let others = self.all.iter().filter(|own| own.ip.is_ipv4());
        let others = others.filter(|own| Some(own.ip) != self.towards_the_internet);
        let others = others.filter(|own| !is_given_by_nobody(own.ip));
        let others = others.filter_map(|own| Some((own.ip, self.kind(own)?)));
        let mut others: Vec<_> = others.collect();
        others.sort_by_key(|(_, through)| *through != Through::Vpn);
        main.chain(others)
            .filter(|(ip, _)| is_private(*ip) && !ip.is_loopback())
            .collect()
    }

    pub fn through(&self, ip: IpAddr) -> Through {
        let own = self.all.iter().find(|own| own.ip == ip);
        match own.and_then(|own| self.kind(own)) {
            _ if ip.is_loopback() => Through::Itself,
            Some(through) => through,
            None if is_shared(ip) => Through::Vpn,
            None => Through::Network,
        }
    }

    fn kind(&self, own: &Own) -> Option<Through> {
        let is_for_others = is_shared(own.ip) || !own.is_all_there_is;
        let takes_everything = self.towards_the_internet == Some(own.ip);
        if own.is_p2p && takes_everything && !is_for_others {
            return Some(Through::OnlyOut);
        }
        let is_zerotier = ZEROTIER.iter().any(|its| own.name.starts_with(its));
        if own.is_p2p || is_zerotier || is_shared(own.ip) {
            return Some(Through::Vpn);
        }
        (self.is_a_card)(&own.name).then_some(Through::Network)
    }
}

fn is_given_by_nobody(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if v4.is_link_local())
}

fn is_a_card(name: &str) -> bool {
    match std::env::consts::OS {
        "macos" | "ios" => name.starts_with("en"),
        "windows" => !FOR_GUESTS_ON_WINDOWS
            .iter()
            .any(|its| name.starts_with(its)),
        _ => Path::new(CARDS_OF_LINUX).join(name).join("device").exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Has = (&'static str, &'static str, bool);

    fn found(all: &[Has], towards_the_internet: &str) -> Vec<(String, Through)> {
        let own = all.iter().map(|(name, ip, is_p2p)| {
            let (ip, is_all_there_is) = match ip.strip_suffix("/32") {
                Some(ip) => (ip, true),
                None => (*ip, false),
            };
            Own {
                name: (*name).to_owned(),
                ip: ip.parse().unwrap(),
                is_p2p: *is_p2p,
                is_all_there_is,
            }
        });
        let networks = Networks {
            all: own.collect(),
            towards_the_internet: towards_the_internet.parse().ok(),
            is_a_card: |name| name.starts_with("en"),
        };
        let private = networks.private().into_iter();
        private.map(|(ip, it)| (ip.to_string(), it)).collect()
    }

    const LAN: Has = ("en0", "192.168.1.24", false);

    #[test]
    fn a_vpn_that_only_leads_out_isnt_a_way_in() {
        let through = |ip: &'static str, main: &str| {
            let all = found(&[LAN, ("utun4", ip, true)], main);
            let its = ip.trim_end_matches("/32");
            all.into_iter().find(|(it, _)| it == its).unwrap().1
        };
        assert_eq!(through("10.64.12.7/32", "10.64.12.7"), Through::OnlyOut);
        assert_eq!(through("10.8.0.2/32", LAN.1), Through::Vpn);
        assert_eq!(through("10.8.0.2", "10.8.0.2"), Through::Vpn);
        assert_eq!(through("100.101.2.3/32", "100.101.2.3"), Through::Vpn);
    }

    #[test]
    fn a_vpn_of_the_pc_is_one_in_wsl_too() {
        for name in ["en3", "loopback0"] {
            let all = found(&[LAN, (name, "100.101.2.3/32", false)], LAN.1);
            assert!(
                all.contains(&("100.101.2.3".into(), Through::Vpn)),
                "{name}"
            );
        }
    }

    #[test]
    fn what_leads_out_and_vpns_come_before_other_networks() {
        let cards = ["10.0.0.1", "10.0.0.2", "10.0.0.3"].map(|ip| ("en1", ip, false));
        let all = [&cards[..], &[LAN, ("utun4", "100.101.2.3/32", true)]].concat();
        let ips: Vec<_> = found(&all, LAN.1).into_iter().map(|it| it.0).collect();
        assert_eq!(ips[..2], [LAN.1, "100.101.2.3"]);
    }

    #[test]
    fn any_vpn_is_found_whatever_its_addresses_are() {
        for (name, ip, is_p2p) in [
            ("utun4", "100.101.2.3", true),
            ("utun100", "100.72.3.4", true),
            ("wt0", "100.121.195.4", true),
            ("wg0", "10.8.0.2", true),
            ("tun0", "172.27.224.10", true),
            ("nebula1", "192.168.100.5", true),
            ("ztabcdefgh", "10.147.17.9", false),
            ("feth1234", "10.147.17.9", false),
        ] {
            let all = found(&[LAN, (name, ip, is_p2p)], LAN.1);
            assert!(all.contains(&(ip.into(), Through::Vpn)), "{name}: {all:?}");
            assert!(all.contains(&(LAN.1.into(), Through::Network)), "{name}");
        }
    }

    #[test]
    fn a_vpn_that_takes_all_traffic_leaves_the_local_network() {
        let all = found(&[LAN, ("wg0", "10.8.0.2", true)], "10.8.0.2");
        assert!(all.contains(&("10.8.0.2".into(), Through::Vpn)));
        assert!(all.contains(&(LAN.1.into(), Through::Network)), "{all:?}");
    }

    #[test]
    fn what_a_computer_has_for_its_own_guests_is_left_out() {
        for (name, ip) in [
            ("docker0", "172.17.0.1"),
            ("br-0c51f99f4742", "172.20.0.1"),
            ("virbr0", "192.168.122.1"),
            ("bridge100", "192.168.64.1"),
            ("tap0", "10.0.2.1"),
        ] {
            let all = found(&[LAN, (name, ip, false)], LAN.1);
            assert!(all.iter().all(|(it, _)| it != ip), "{name}: {all:?}");
        }
        let bridged = found(&[("br0", "192.168.1.24", false)], "192.168.1.24");
        assert_eq!(bridged, [("192.168.1.24".into(), Through::Network)]);
    }

    #[test]
    fn nothing_public_or_made_up_is_found() {
        for (name, ip) in [
            ("en0", "203.0.113.9"),
            ("en0", "8.8.8.8"),
            ("wg0", "8.8.8.8"),
            ("en5", "169.254.7.7"),
            ("lo", "127.0.0.1"),
        ] {
            let all = found(&[(name, ip, name == "wg0")], "8.8.8.8");
            assert!(all.is_empty(), "{name} {ip}: {all:?}");
        }
    }
}
