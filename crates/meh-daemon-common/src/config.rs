use crate::{
    home::Home,
    host_environment, machine_id,
    ports::{self, PORTS},
};
use meh_link::{
    api::{DEFAULT_PORT, ErrorCode, devices::GetIndex},
    client::{self, Client, ClientError, Paired},
    keys::{DeviceKey, replace_private},
    listen::addresses,
    pairing::{Code, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString, io, net::IpAddr, os::unix::fs::PermissionsExt, path::PathBuf, sync::Mutex,
    time::Duration,
};
use tokio::sync::watch;

const ANSWERS: Duration = Duration::from_secs(15);

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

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
    Home(folder.unwrap_or_else(|| crate::home::home_folder().join(".meh")))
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
                    name: host_environment::default_device_name(),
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
        replace_private(&home.0.join("meh.json"), &serde_json::to_vec_pretty(self)?)
    }

    pub fn change<T>(home: &Home, change: impl FnOnce(&mut Self) -> T) -> io::Result<T> {
        let _alone = ONE_AT_A_TIME.lock().unwrap();
        let mut config = Self::load(home)?;
        let done = change(&mut config);
        config.save(home)?;
        Ok(done)
    }

    pub fn belongs_to(&self) -> Option<&str> {
        match &self.role {
            Role::Gateway { .. } => Some("itself, as a gateway"),
            Role::Worker { paired, .. } => Some(&paired.gateway_name),
            Role::Undecided | Role::Joining { .. } => None,
        }
    }

    pub async fn still_belongs_at(&self, home: &Home, address: &str) -> io::Result<bool> {
        let Role::Worker { paired, .. } = &self.role else {
            return Ok(false);
        };
        let there = Paired {
            addresses: vec![address.to_owned()],
            ..(**paired).clone()
        };
        let key = DeviceKey::load_or_create(&home.0.join("device.key"))?;
        let Ok(client) = Client::new(there, key) else {
            return Ok(false);
        };
        let asked = tokio::time::timeout(ANSWERS, client.ask(GetIndex::OURS)).await;
        Ok(matches!(asked, Ok(Ok(_))))
    }

    pub async fn has_lost_its_gateway(&self, home: &Home) -> io::Result<bool> {
        let Role::Worker { paired, .. } = &self.role else {
            return Ok(false);
        };
        let key = DeviceKey::load_or_create(&home.0.join("device.key"))?;
        let Ok(client) = Client::new((**paired).clone(), key) else {
            return Ok(true);
        };
        let asked = tokio::time::timeout(ANSWERS, client.ask(GetIndex::OURS)).await;
        Ok(match asked {
            Err(_) => true,
            Ok(Err(error)) => matches!(
                error,
                ClientError::Unreachable { .. }
                    | ClientError::WrongGateway { .. }
                    | ClientError::Lost
                    | ClientError::Refused {
                        code: ErrorCode::SignedOut | ErrorCode::NotPaired,
                        ..
                    }
            ),
            Ok(Ok(_)) => false,
        })
    }

    pub fn clear_transfer_target(home: &Home) -> io::Result<()> {
        Self::change(home, |config| {
            if let Role::Gateway { to, .. } = &mut config.role {
                *to = None;
            }
        })
    }

    pub fn become_gateway(
        &mut self,
        home: &Home,
        named: Option<Vec<IpAddr>>,
    ) -> Result<(), JoinError> {
        match &mut self.role {
            Role::Worker { paired, .. } => {
                return Err(JoinError::Taken(paired.gateway_name.clone()));
            }
            Role::Gateway { listen: held, .. } => match named {
                Some(listen) if listen != *held => *held = listen,
                _ => return Ok(()),
            },
            role => {
                let listen = named.unwrap_or_default();
                *role = Role::Gateway {
                    port: free_port(&listen),
                    listen,
                    from: None,
                    to: None,
                }
            }
        }
        Ok(self.save(home)?)
    }

    pub fn hold_its_port(&self) -> io::Result<()> {
        match &self.role {
            Role::Gateway { listen, port, .. } => ports::hold_what_is_free(listen, *port),
            _ => Ok(()),
        }
    }

    pub fn hold_a_port(&mut self, home: &Home) -> io::Result<()> {
        let Role::Gateway { listen, port, .. } = &mut self.role else {
            return Ok(());
        };
        let is_taken = |error: &io::Error| error.kind() == io::ErrorKind::AddrInUse;
        match ports::bind(listen, *port) {
            Err(error) if is_taken(&error) => {}
            sockets => return sockets.map_or(Ok(()), ports::hold),
        }
        let (free, sockets) = ports::bind_first(listen, PORTS)?;
        ports::hold(sockets)?;
        tracing::warn!(from = *port, to = free, "took another port");
        *port = free;
        self.save(home)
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
        self.save(home)?;
        let (device, key) = (DeviceId::made_at(crate::now_ms()), DeviceKey::generate());
        let introduction = Introduction {
            id: device,
            key: key.public(),
            name: self.name.clone(),
            kind: DeviceKind::Computer,
        };
        let machine_id = machine_id::read(home);
        let (paired, another_name) = match code {
            Some(code) => {
                client::pair_machine(&address, code, false, introduction, machine_id).await?
            }
            None => {
                let code = Code::generate();
                show(code.reveal());
                let (heard, _) = watch::channel(None);
                client::pair_once_let_in(&address, &code, introduction, machine_id, heard).await?
            }
        };
        let _kept = key.replace(&home.0.join("device.key"))?;
        self.device = device;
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
    ports::bind_first(listen, PORTS).map_or(DEFAULT_PORT, |(port, _)| port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_that_is_named_but_empty_is_the_usual_one() {
        let usual = crate::home::home_folder().join(".meh");
        assert_eq!(home_from(None).0, usual);
        assert_eq!(home_from(Some("".into())).0, usual);
        assert_eq!(home_from(Some("/a".into())).0, PathBuf::from("/a"));
    }

    #[test]
    fn changes_at_the_same_time_all_stay() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.clone());
        let config = Config::load(&home).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| Config::change(&home, |config| config.name.push('!')).unwrap());
            }
        });
        let name = Config::load(&home).unwrap().name;
        assert_eq!(name, config.name + "!!!!!!!!");
    }

    #[test]
    fn a_new_address_to_listen_at_changes_nothing_about_a_move() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.clone());
        let mut config = Config::load(&home).unwrap();
        let paired = Box::new(Paired {
            device: config.device,
            gateway: DeviceId::made_at(1),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "atlas".into(),
            addresses: vec![],
            certificate: meh_link::pairing::Bytes(vec![]),
        });
        let before = Some(Before {
            paired: paired.clone(),
            hosted: None,
        });
        config.role = Role::Gateway {
            listen: vec![],
            port: PORTS.start,
            from: before.clone(),
            to: Some(paired.clone()),
        };
        let listen: Vec<IpAddr> = vec!["127.0.0.1".parse().unwrap()];
        config.become_gateway(&home, Some(listen.clone())).unwrap();
        let stays = Role::Gateway {
            listen,
            port: PORTS.start,
            from: before,
            to: Some(paired),
        };
        assert_eq!(Config::load(&home).unwrap().role, stays);
        config.become_gateway(&home, None).unwrap();
        assert_eq!(config.role, stays, "nobody named another");
        config.become_gateway(&home, Some(vec![])).unwrap();
        let finds_them =
            |role: &Role| matches!(role, Role::Gateway { listen, .. } if listen.is_empty());
        assert!(finds_them(&Config::load(&home).unwrap().role));
    }

    #[test]
    fn a_gateway_has_its_port_before_anything_else_starts() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.clone());
        let mut config = Config::load(&home).unwrap();
        config.hold_its_port().unwrap();
        let here = std::net::Ipv4Addr::LOCALHOST;
        let other = std::net::TcpListener::bind((here, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        config.role = Role::Gateway {
            listen: vec![here.into()],
            port,
            from: None,
            to: None,
        };
        assert!(config.hold_its_port().is_err());
        drop(other);
        config.hold_its_port().unwrap();
        assert!(std::net::TcpListener::bind((here, port)).is_err());
        let before = config.clone();
        config.hold_a_port(&home).unwrap();
        assert_eq!(config, before, "it keeps what it holds");
    }

    #[test]
    fn one_gateway_at_a_time() {
        let dir = meh_testing::TestDir::new();
        let home = Home(dir.clone());
        let mut config = Config::load(&home).unwrap();
        config.become_gateway(&home, None).unwrap();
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
    }
}
