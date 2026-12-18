use meh_link::{api::Index, client::is_on_a_tailnet, pretend};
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
        Self::through(addresses(index, gateway))
    }

    pub fn through(addresses: &[String]) -> Self {
        if addresses.iter().any(|address| is_on_a_tailnet(address)) {
            Self::Anywhere
        } else if !addresses.is_empty() && addresses.iter().all(|address| is_itself(address)) {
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

pub fn addresses(index: &Index, gateway: DeviceId) -> &[String] {
    let device = index.state.devices.get(&gateway);
    let its = device.and_then(|device| device.gateway.as_ref());
    its.map_or(&[], |its| &its.addresses)
}

fn is_itself(address: &str) -> bool {
    let address = address.parse::<std::net::SocketAddr>();
    address.is_ok_and(|address| address.ip().is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(addresses: &[&str]) -> Reach {
        let addresses: Vec<_> = addresses.iter().map(|&it| it.to_owned()).collect();
        Reach::through(&addresses)
    }

    #[test]
    fn its_addresses_say_who_can_connect() {
        assert_eq!(through(&["127.0.0.1:7433"]), Reach::OnlyItself);
        assert_eq!(
            through(&["[::1]:7433", "127.0.0.1:7433"]),
            Reach::OnlyItself
        );
        let home = through(&["192.168.1.24:7433", "127.0.0.1:7433"]);
        assert_eq!(home, Reach::ItsNetwork);
        let both = through(&["192.168.1.24:7433", "100.101.2.3:7433", "127.0.0.1:7433"]);
        assert_eq!(both, Reach::Anywhere);
    }

    #[test]
    fn a_gateway_that_hasnt_said_isnt_called_cut_off() {
        assert_eq!(through(&[]), Reach::ItsNetwork);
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
