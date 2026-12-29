use crate::device_role::GatewayTarget;
use mdns_sd::{ServiceDaemon, ServiceEvent};
use meh_link::{
    api::{ANNOUNCED_AS, DEFAULT_PORT},
    client, dev_overrides,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    process::Command,
    time::Duration,
};
use tokio::{
    sync::mpsc::{self, UnboundedSender},
    time::timeout,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(4);

pub struct DiscoveredGateway {
    pub its: GatewayTarget,
    pub is_beside: bool,
}

struct Maybe {
    address: String,
    is_beside: bool,
}

pub async fn look(found: UnboundedSender<DiscoveredGateway>) {
    let (say, mut addresses) = mpsc::unbounded_channel();
    let looks = async {
        match dev_overrides::nearby() {
            Some(all) => all.into_iter().for_each(|address| {
                let is_beside = true;
                let _ = say.send(Maybe { address, is_beside });
            }),
            None => {
                tokio::join!(on_the_network(&say), on_the_tailnet(&say));
            }
        }
        std::future::pending::<()>().await
    };
    let asks = async {
        let mut asked = HashSet::new();
        while let Some(maybe) = addresses.recv().await {
            if asked.insert(maybe.address.clone()) {
                tokio::spawn(ask(maybe, found.clone()));
            }
        }
    };
    tokio::select! {
        () = looks => {}
        () = asks => {}
        () = found.closed() => {}
    }
}

async fn ask(maybe: Maybe, found: UnboundedSender<DiscoveredGateway>) {
    let Maybe { address, is_beside } = maybe;
    let seen = async {
        if !client::can_reach(std::slice::from_ref(&address)).await {
            return None;
        }
        client::see_gateway(&address).await.ok()
    };
    if let Ok(Some(seen)) = timeout(ANSWERS_WITHIN, seen).await {
        let its = GatewayTarget {
            id: seen.gateway,
            name: seen.name,
            addresses: vec![address],
        };
        let _ = found.send(DiscoveredGateway { its, is_beside });
    }
}

struct Looking(ServiceDaemon);

impl Drop for Looking {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}

async fn on_the_network(say: &UnboundedSender<Maybe>) {
    let Ok(looking) = ServiceDaemon::new().map(Looking) else {
        return;
    };
    let Ok(events) = looking.0.browse(ANNOUNCED_AS) else {
        return;
    };
    while let Ok(event) = events.recv_async().await {
        if let ServiceEvent::ServiceResolved(its) = event {
            for ip in its.get_addresses_v4() {
                let address = format!("{ip}:{}", its.get_port());
                let is_beside = true;
                let _ = say.send(Maybe { address, is_beside });
            }
        }
    }
}

async fn on_the_tailnet(say: &UnboundedSender<Maybe>) {
    let said = meh_telemetry::blocking(tailscale_says).await;
    for ip in said.ok().flatten().iter().flat_map(|said| own_peers(said)) {
        let address = format!("{ip}:{DEFAULT_PORT}");
        let is_beside = false;
        let _ = say.send(Maybe { address, is_beside });
    }
}

fn tailscale_says() -> Option<Vec<u8>> {
    let programs = [
        "tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        r"C:\Program Files\Tailscale\tailscale.exe",
    ];
    programs.iter().find_map(|program| {
        let mut asks = Command::new(program);
        asks.args(["status", "--json"]);
        crate::without_window(&mut asks);
        let said = asks.output().ok()?;
        said.status.success().then_some(said.stdout)
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Tailnet {
    #[serde(rename = "Self")]
    own: Peer,
    #[serde(default)]
    peer: Option<BTreeMap<String, Peer>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Peer {
    #[serde(rename = "UserID")]
    user: u64,
    #[serde(default)]
    #[serde(rename = "Online")]
    is_online: bool,
    #[serde(rename = "TailscaleIPs", default)]
    ips: Option<Vec<std::net::IpAddr>>,
}

fn own_peers(said: &[u8]) -> Vec<std::net::IpAddr> {
    let Ok(Tailnet { own, peer }) = serde_json::from_slice(said) else {
        return vec![];
    };
    let peers = peer.unwrap_or_default().into_values();
    let mine = peers.filter(|peer| peer.is_online && peer.user == own.user);
    mine.filter_map(|peer| peer.ips?.into_iter().find(std::net::IpAddr::is_ipv4))
        .collect()
}

#[derive(Default)]
pub struct GatewayDiscovery(Vec<GatewayTarget>);

impl GatewayDiscovery {
    pub fn all(&self) -> &[GatewayTarget] {
        &self.0
    }

    pub fn has(&mut self, found: DiscoveredGateway) {
        let its = found.its;
        let Some(known) = self.0.iter_mut().find(|it| it.id == its.id) else {
            return self.0.push(its);
        };
        let new = its.addresses.into_iter();
        match found.is_beside {
            true => known.addresses.splice(..0, new).for_each(drop),
            false => known.addresses.extend(new),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::DeviceId;
    use serde_json::json;

    #[test]
    fn only_ones_own_devices_that_are_on_are_asked() {
        let peer = |user: u64, online: bool, ip: &str| json!({"UserID": user, "Online": online, "TailscaleIPs": ["fd7a::1", ip]});
        let said = json!({
            "Self": peer(1, true, "100.64.0.1"),
            "Peer": {
                "a": peer(1, true, "100.64.0.2"),
                "b": peer(1, false, "100.64.0.3"),
                "c": peer(2, true, "100.64.0.4"),
                "d": {"UserID": 1, "Online": true, "TailscaleIPs": null},
            },
        });
        let peers = own_peers(&serde_json::to_vec(&said).unwrap());
        assert_eq!(peers, ["100.64.0.2".parse::<std::net::IpAddr>().unwrap()]);
        let alone = json!({"Self": peer(1, true, "100.64.0.1"), "Peer": null});
        assert!(own_peers(&serde_json::to_vec(&alone).unwrap()).is_empty());
        assert!(own_peers(b"not json").is_empty());
    }

    #[test]
    fn a_gateway_found_twice_is_one_and_its_own_network_comes_first() {
        let id = DeviceId::made_at(1);
        let at = |id, address: &str, is_beside| DiscoveredGateway {
            its: GatewayTarget {
                id,
                name: "atlas".into(),
                addresses: vec![address.into()],
            },
            is_beside,
        };
        let mut nearby = GatewayDiscovery::default();
        nearby.has(at(id, "100.64.0.2:7433", false));
        nearby.has(at(id, "192.168.1.24:7433", true));
        nearby.has(at(DeviceId::made_at(2), "192.168.1.30:7433", true));
        let [first, _] = nearby.all() else {
            panic!("there are two");
        };
        assert_eq!(first.addresses, ["192.168.1.24:7433", "100.64.0.2:7433"]);
    }
}
