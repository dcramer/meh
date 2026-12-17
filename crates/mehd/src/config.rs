use crate::{desk::Home, machine, moving, pc, secrets::write_private};
use meh_link::{
    api::{DEFAULT_PORT, Index},
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::{CODE_LIFETIME_MS, Code, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

const ANSWERS: Duration = Duration::from_secs(15);
pub const PORTS: std::ops::Range<u16> = DEFAULT_PORT..DEFAULT_PORT + 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub device: DeviceId,
    pub name: String,
    #[serde(default)]
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<Taken>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls_off: Vec<Paired>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_gateway: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taken {
    pub from: DeviceId,
    pub name_before: String,
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub undo: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Role {
    #[default]
    Undecided,
    Gateway {
        #[serde(default)]
        listen: Vec<IpAddr>,
        port: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Before>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Box<Paired>>,
    },
    Worker {
        paired: Box<Paired>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hosted: Option<Hosted>,
    },
    Joining {
        address: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Before {
    pub paired: Box<Paired>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosted: Option<Hosted>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hosted {
    pub listen: Vec<IpAddr>,
    pub port: u16,
    pub until_ms: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum JoinError {
    #[error("this device already belongs to {0}. To join another gateway, run: meh setup reset")]
    Taken(String),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error(transparent)]
    File(#[from] io::Error),
}

pub fn home() -> Home {
    home_from(std::env::var_os("MEH_HOME"))
}

fn home_from(named: Option<OsString>) -> Home {
    let named = named.filter(|folder| !folder.is_empty());
    let folder = named.map(PathBuf::from);
    Home(folder.unwrap_or_else(|| crate::desk::home_folder().join(".meh")))
}

impl Config {
    pub fn own_addresses(&self) -> Vec<String> {
        let Role::Gateway { listen, port, .. } = &self.role else {
            return vec![];
        };
        let own = addresses(listen, *port);
        own.iter().map(ToString::to_string).collect()
    }

    pub fn load(home: &Home) -> io::Result<Self> {
        let path = home.0.join("meh.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {error}", path.display()),
                )
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let device = DeviceId::made_at(crate::now_ms());
                let config = Self {
                    device,
                    name: pc::own_name(),
                    role: Role::default(),
                    taken: None,
                    calls_off: vec![],
                    was_gateway: false,
                };
                config.save(home)?;
                Ok(config)
            }
            Err(error) => Err(error),
        }
    }

    pub fn save(&self, home: &Home) -> io::Result<()> {
        std::fs::create_dir_all(&home.0)?;
        std::fs::set_permissions(&home.0, std::fs::Permissions::from_mode(0o700))?;
        write_private(&home.0.join("meh.json"), &serde_json::to_vec_pretty(self)?)
    }

    pub fn belongs_to(&self) -> Option<&str> {
        match &self.role {
            Role::Gateway { .. } => Some("itself, as a gateway"),
            Role::Worker { paired, .. } => Some(&paired.gateway_name),
            Role::Undecided | Role::Joining { .. } => None,
        }
    }

    pub async fn has_lost_its_gateway(&self, home: &Home) -> io::Result<bool> {
        let Role::Worker { paired, .. } = &self.role else {
            return Ok(false);
        };
        let key = DeviceKey::load_or_create(&home.0.join("device.key"))?;
        let Ok(client) = Client::new((**paired).clone(), key) else {
            return Ok(true);
        };
        let asked = tokio::time::timeout(ANSWERS, client.get::<Index>("/v1/index")).await;
        Ok(match asked {
            Err(_) => true,
            Ok(Err(error)) => matches!(
                error,
                ClientError::Unreachable { .. }
                    | ClientError::WrongGateway { .. }
                    | ClientError::Lost
                    | ClientError::Refused {
                        status: 401 | 403,
                        ..
                    }
            ),
            Ok(Ok(_)) => false,
        })
    }

    pub fn leave(&mut self, home: &Home) -> io::Result<()> {
        self.role = Role::Undecided;
        self.taken = None;
        self.calls_off.clear();
        self.save(home)?;
        moving::forget(home, false);
        Ok(())
    }

    pub fn become_gateway(&mut self, home: &Home, listen: Vec<IpAddr>) -> Result<(), JoinError> {
        match &mut self.role {
            Role::Worker { paired, .. } => {
                return Err(JoinError::Taken(paired.gateway_name.clone()));
            }
            Role::Gateway { listen: held, .. } if listen.is_empty() || *held == listen => {
                return Ok(());
            }
            role => {
                let held = match role {
                    Role::Gateway { port, .. } => Some(*port),
                    _ => None,
                };
                *role = Role::Gateway {
                    port: held.unwrap_or_else(|| free_port(&listen)),
                    listen,
                    from: None,
                    to: None,
                }
            }
        }
        Ok(self.save(home)?)
    }

    pub async fn join(
        &mut self,
        home: &Home,
        address: &str,
        code: Option<&Code>,
        show: impl Fn(&str),
    ) -> Result<(), JoinError> {
        if let Some(name) = self.belongs_to() {
            return Err(JoinError::Taken(name.to_owned()));
        }
        let address = client::read_address(address);
        self.role = Role::Joining {
            address: address.clone(),
        };
        self.device = DeviceId::made_at(crate::now_ms());
        self.save(home)?;
        let key = DeviceKey::renew(&home.0.join("device.key"))?;
        let introduction = Introduction {
            id: self.device,
            key: key.public(),
            name: self.name.clone(),
            kind: DeviceKind::Computer,
        };
        let (paired, another_name) = match code {
            Some(code) => {
                let machine = machine::id(home);
                client::pair_machine(&address, code, false, introduction, machine).await?
            }
            None => {
                let code = Code::generate();
                show(code.reveal());
                let until = Instant::now() + Duration::from_millis(CODE_LIFETIME_MS);
                loop {
                    let (introduction, machine) = (introduction.clone(), machine::id(home));
                    let pairing =
                        client::pair_machine(&address, &code, true, introduction, machine);
                    match pairing.await {
                        Ok(paired) => break paired,
                        Err(ClientError::Refused {
                            status: 403 | 410, ..
                        }) if Instant::now() < until => {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
            }
        };
        self.role = Role::Worker {
            paired: Box::new(paired),
            hosted: None,
        };
        if let Some(name) = another_name {
            self.name = name;
        }
        Ok(self.save(home)?)
    }
}

fn free_port(listen: &[IpAddr]) -> u16 {
    let is_free = |port: &u16| {
        let addresses = addresses(listen, *port);
        addresses.iter().all(|at| TcpListener::bind(at).is_ok())
    };
    PORTS.into_iter().find(is_free).unwrap_or(DEFAULT_PORT)
}

pub fn addresses(listen: &[IpAddr], port: u16) -> Vec<SocketAddr> {
    let mut found: Vec<IpAddr> = if listen.is_empty() {
        let towards = |target: &str| {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
            socket.connect(target).ok()?;
            Some(socket.local_addr().ok()?.ip())
        };
        ["1.1.1.1:80", "100.100.100.100:80"]
            .into_iter()
            .filter_map(towards)
            .collect()
    } else {
        listen.to_vec()
    };
    found.push(Ipv4Addr::LOCALHOST.into());
    found.retain(|address| !listen.is_empty() || is_private(*address));
    let mut unique = vec![];
    for address in found {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
        .into_iter()
        .map(|address| SocketAddr::new(address, port))
        .collect()
}

fn is_private(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (a == 100 && b & 0xC0 == 64)
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_that_is_named_but_empty_is_the_usual_one() {
        let usual = crate::desk::home_folder().join(".meh");
        assert_eq!(home_from(None).0, usual);
        assert_eq!(home_from(Some("".into())).0, usual);
        assert_eq!(home_from(Some("/a".into())).0, PathBuf::from("/a"));
    }

    #[test]
    fn never_listens_on_a_public_address_by_itself() {
        for (address, private) in [
            ("192.168.1.24", true),
            ("100.101.2.3", true),
            ("100.128.0.1", false),
            ("8.8.8.8", false),
            ("2606:4700::1", false),
        ] {
            assert_eq!(is_private(address.parse().unwrap()), private, "{address}");
        }
        let found = addresses(&[], 7433);
        assert!(
            found.iter().all(|address| is_private(address.ip())),
            "{found:?}"
        );
        assert!(found.contains(&"127.0.0.1:7433".parse().unwrap()));
    }

    #[test]
    fn a_second_gateway_on_one_network_gets_another_port() {
        let own = [Ipv4Addr::LOCALHOST.into()];
        let first = free_port(&own);
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, first));
        assert_ne!(free_port(&own), first);
        drop(taken);
    }

    #[test]
    fn one_gateway_at_a_time() {
        let dir = std::env::temp_dir().join(format!("meh-config-{:x}", rand::random::<u64>()));
        let home = Home(dir.clone());
        let mut config = Config::load(&home).unwrap();
        config.become_gateway(&home, vec![]).unwrap();
        assert!(matches!(&config.role, Role::Gateway { port, .. } if PORTS.contains(port)));
        assert_eq!(Config::load(&home).unwrap(), config);
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let joined = runtime.block_on(config.join(&home, "atlas", None, |_| ()));
        assert!(matches!(joined, Err(JoinError::Taken(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
