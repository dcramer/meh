use meh_link::{
    api::Index, copy::CHECK_ITS_THERE, dev_overrides, listen::is_itself, shared::Gateway,
};
use meh_proto::id::DeviceId;

pub const ISNT_ON_A_NETWORK: &str =
    "It isn't connected to a network. Connect it to yours, or use Tailscale.";
pub const TAILSCALE: &str = "https://tailscale.com/download";

pub fn nobody_answers_at(tried: &[String]) -> String {
    let tried = tried.join(" or ");
    format!(
        "Can't reach {tried}. {CHECK_ITS_THERE}. Away from home, you need a VPN such as Tailscale."
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reachability {
    OnlyItself,
    OnlyItsPc,
    ItsNetwork,
    Anywhere,
}

impl Reachability {
    pub fn of(index: &Index, gateway: DeviceId, is_in_wsl_here: bool) -> Self {
        if let Some(pretended) = dev_overrides::reach() {
            return Self::pretended(&pretended);
        }
        let wsl = index.workers.get(&gateway).and_then(|it| it.wsl.as_ref());
        let through = its(index, gateway).map_or(Self::ItsNetwork, Self::through);
        match wsl {
            Some(wsl) if wsl.is_shut_in => Self::OnlyItsPc,
            None if is_in_wsl_here && through != Self::Anywhere => Self::OnlyItsPc,
            Some(_) | None => through,
        }
    }

    fn through(its: &Gateway) -> Self {
        let all = &its.addresses;
        if !its.on_a_vpn.is_empty() {
            Self::Anywhere
        } else if !all.is_empty() && all.iter().all(|address| is_itself(address)) {
            Self::OnlyItself
        } else {
            Self::ItsNetwork
        }
    }

    fn pretended(reach: &str) -> Self {
        match reach {
            "itself" => Self::OnlyItself,
            "pc" => Self::OnlyItsPc,
            "network" => Self::ItsNetwork,
            "anywhere" => Self::Anywhere,
            _ => panic!("MEH_PRETEND_REACH is itself, pc, network or anywhere"),
        }
    }

    pub fn why_tailscale(self, gateway: &str) -> Option<String> {
        match self {
            Self::Anywhere => None,
            Self::ItsNetwork => Some(format!(
                "With Tailscale, you can reach {gateway} from anywhere."
            )),
            Self::OnlyItsPc => Some(format!(
                "With Tailscale in WSL, your other devices can reach {gateway}."
            )),
            Self::OnlyItself => Some(format!(
                "With Tailscale, your other devices can reach {gateway}."
            )),
        }
    }
}

fn its(index: &Index, gateway: DeviceId) -> Option<&Gateway> {
    index.state.devices.get(&gateway)?.gateway.as_ref()
}

pub fn addresses(index: &Index, gateway: DeviceId) -> &[String] {
    its(index, gateway).map_or(&[], |its| &its.addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{InWsl, WorkerInfo},
        keys::DeviceKey,
        pairing::{Bytes, DeviceKind},
        shared::Device,
    };

    fn through(addresses: &[&str], on_a_vpn: &[&str]) -> Reachability {
        let all = |of: &[&str]| of.iter().map(|&it| it.to_owned()).collect();
        Reachability::through(&Gateway {
            addresses: all(addresses),
            on_a_vpn: all(on_a_vpn),
            only_lead_out: vec![],
            certificate: Bytes(vec![]),
        })
    }

    #[test]
    fn its_addresses_say_who_can_connect() {
        assert_eq!(through(&["127.0.0.1:7433"], &[]), Reachability::OnlyItself);
        assert_eq!(
            through(&["[::1]:7433", "127.0.0.1:7433"], &[]),
            Reachability::OnlyItself
        );
        let home = "192.168.1.24:7433";
        assert_eq!(through(&[home], &[]), Reachability::ItsNetwork);
        for vpn in ["100.72.3.4:7433", "10.8.0.2:7433"] {
            assert_eq!(through(&[vpn, home], &[vpn]), Reachability::Anywhere);
            assert_eq!(through(&[vpn, home], &[]), Reachability::ItsNetwork);
        }
    }

    #[test]
    fn a_gateway_in_wsl_here_is_shut_in_until_it_says_otherwise() {
        let gateway = DeviceId::made_at(1);
        let says = |is_shut_in| {
            let mut index = Index::default();
            let wsl = Some(InWsl {
                is_shut_in,
                ..InWsl::default()
            });
            let info = WorkerInfo {
                wsl,
                ..WorkerInfo::default()
            };
            index.workers.insert(gateway, info);
            index
        };
        let of = |index: &Index, is_in_wsl_here| Reachability::of(index, gateway, is_in_wsl_here);
        assert_eq!(of(&Index::default(), true), Reachability::OnlyItsPc);
        assert_eq!(of(&Index::default(), false), Reachability::ItsNetwork);
        let vpn = vec!["10.8.0.2:7433".to_owned()];
        let mut index = Index::default();
        let key = DeviceKey::generate().public();
        let mut device = Device::new("atlas".into(), DeviceKind::Computer, key);
        device.gateway = Some(Gateway {
            addresses: vpn.clone(),
            on_a_vpn: vpn,
            only_lead_out: vec![],
            certificate: Bytes(vec![]),
        });
        index.state.devices.insert(gateway, device);
        assert_eq!(of(&index, true), Reachability::Anywhere, "it's on a VPN");
        for is_in_wsl_here in [true, false] {
            assert_eq!(of(&says(true), is_in_wsl_here), Reachability::OnlyItsPc);
            assert_eq!(of(&says(false), is_in_wsl_here), Reachability::ItsNetwork);
        }
    }

    #[test]
    fn a_gateway_that_hasnt_said_isnt_called_cut_off() {
        assert_eq!(through(&[], &[]), Reachability::ItsNetwork);
    }

    #[test]
    fn tailscale_comes_up_only_where_its_missing() {
        assert_eq!(Reachability::Anywhere.why_tailscale("atlas"), None);
        for reach in [
            Reachability::OnlyItself,
            Reachability::OnlyItsPc,
            Reachability::ItsNetwork,
        ] {
            let why = reach.why_tailscale("atlas").unwrap();
            assert!(why.contains("atlas") && why.contains("Tailscale"), "{why}");
        }
    }
}
