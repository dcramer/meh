use meh_link::{api::Index, listen::is_itself, pretend, shared::Gateway};
use meh_proto::id::DeviceId;

pub const TAILSCALE: &str = "https://tailscale.com/download";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    OnlyItself,
    OnlyItsPc,
    ItsNetwork,
    Anywhere,
}

impl Reach {
    pub fn of(index: &Index, gateway: DeviceId) -> Self {
        if let Some(pretended) = pretend::reach() {
            return Self::pretended(&pretended);
        }
        let wsl = index.workers.get(&gateway).and_then(|it| it.wsl.as_ref());
        if wsl.is_some_and(|wsl| wsl.is_shut_in) {
            return Self::OnlyItsPc;
        }
        its(index, gateway).map_or(Self::ItsNetwork, Self::through)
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
    use meh_link::pairing::Bytes;

    fn through(addresses: &[&str], on_a_vpn: &[&str]) -> Reach {
        let all = |of: &[&str]| of.iter().map(|&it| it.to_owned()).collect();
        Reach::through(&Gateway {
            addresses: all(addresses),
            on_a_vpn: all(on_a_vpn),
            certificate: Bytes(vec![]),
        })
    }

    #[test]
    fn its_addresses_say_who_can_connect() {
        assert_eq!(through(&["127.0.0.1:7433"], &[]), Reach::OnlyItself);
        assert_eq!(
            through(&["[::1]:7433", "127.0.0.1:7433"], &[]),
            Reach::OnlyItself
        );
        let home = "192.168.1.24:7433";
        assert_eq!(through(&[home], &[]), Reach::ItsNetwork);
        for vpn in ["100.72.3.4:7433", "10.8.0.2:7433"] {
            assert_eq!(through(&[vpn, home], &[vpn]), Reach::Anywhere);
            assert_eq!(through(&[vpn, home], &[]), Reach::ItsNetwork);
        }
    }

    #[test]
    fn a_gateway_that_hasnt_said_isnt_called_cut_off() {
        assert_eq!(through(&[], &[]), Reach::ItsNetwork);
    }

    #[test]
    fn tailscale_comes_up_only_where_its_missing() {
        assert_eq!(Reach::Anywhere.why_tailscale("atlas"), None);
        for reach in [Reach::OnlyItself, Reach::OnlyItsPc, Reach::ItsNetwork] {
            let why = reach.why_tailscale("atlas").unwrap();
            assert!(why.contains("atlas") && why.contains("Tailscale"), "{why}");
        }
    }
}
