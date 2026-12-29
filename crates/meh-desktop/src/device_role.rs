use meh_link::client::Paired;
use meh_proto::id::DeviceId;
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceRole {
    Gateway,
    Worker(GatewayTarget),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayTarget {
    pub id: DeviceId,
    pub name: String,
    pub addresses: Vec<String>,
}

impl DeviceRole {
    pub fn its_gateway(&self) -> Option<&GatewayTarget> {
        match self {
            Self::Gateway => None,
            Self::Worker(its) => Some(its),
        }
    }
}

#[derive(Deserialize)]
struct Config {
    device: DeviceId,
    role: Role,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
enum Role {
    Gateway,
    Worker {
        paired: Box<Paired>,
    },
    #[serde(other)]
    Neither,
}

pub fn read(config: &[u8]) -> Option<(DeviceId, DeviceRole)> {
    let Config { device, role } = serde_json::from_slice(config).ok()?;
    let standing = match role {
        Role::Gateway => DeviceRole::Gateway,
        Role::Worker { paired } => DeviceRole::Worker(GatewayTarget {
            id: paired.gateway,
            name: paired.gateway_name,
            addresses: paired.addresses,
        }),
        Role::Neither => return None,
    };
    Some((device, standing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{keys::DeviceKey, pairing::Bytes};
    use serde_json::json;

    #[test]
    fn a_device_knows_if_its_a_gateway_or_whose_it_is() {
        let (device, gateway) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let said = |role| {
            let config = json!({"device": device, "name": "laptop", "role": role});
            read(&serde_json::to_vec_pretty(&config).unwrap())
        };
        let hosting = json!({"role": "gateway", "listen": [], "port": 7433});
        assert_eq!(said(hosting), Some((device, DeviceRole::Gateway)));

        let paired = Paired {
            device,
            gateway,
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "atlas".into(),
            addresses: vec!["10.0.0.2:7433".into()],
            certificate: Bytes(vec![1]),
        };
        let its = GatewayTarget {
            id: gateway,
            name: "atlas".into(),
            addresses: vec!["10.0.0.2:7433".into()],
        };
        let worker = said(json!({"role": "worker", "paired": paired}));
        assert_eq!(worker, Some((device, DeviceRole::Worker(its))));

        assert_eq!(said(json!({"role": "undecided"})), None);
        let unfinished = json!({"role": "joining", "address": "atlas:7433"});
        assert_eq!(said(unfinished), None);
        assert_eq!(read(b"not json"), None);
    }
}
