//! Making another computer the gateway.
//!
//! The one there is now decides, alone, and says so in its `meh.json`. Until it has, it's
//! still the gateway, and a failure on the way leaves things as they were:
//!
//! 1. The new one finds a port, and both check that it can be reached.
//! 2. Nothing may change any more, and no turn can start on either. The old one hands
//!    over what it keeps.
//! 3. The new one starts as a gateway, for the old one only. It asks that one which of
//!    the two it is, and waits for the answer for as long as it takes.
//! 4. The old one signs in to it as any computer would. If that works it steps down and
//!    tells everyone. If it doesn't, it carries on, and the new one hears that and goes
//!    back to being a worker.
//!
//! Neither takes silence for an answer, so whichever of them stops halfway, there's never
//! two gateways or none. Devices that were away find the old one, which goes on pointing
//! to the new one.

use crate::{
    config::{self, Before, Config, Role},
    desk::{Desk, Home, log_error},
    gateway::{Gateway, GatewayError},
    secrets::write_private,
};
use meh_link::{
    api::{DEFAULT_PORT, Index, Lent, Moved, WorkerCommand},
    client::{Client, ClientError, Paired, can_reach},
    keys::DeviceKey,
    pairing::Bytes,
    shared::Op,
    tls::GatewayCertificate,
};
use meh_proto::id::DeviceId;
use std::{
    io,
    net::{SocketAddr, TcpListener},
    path::Path,
    sync::Mutex,
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{Instant, timeout},
};

/// How long anyone has to see if they can reach the new gateway.
const TRY_IT: Duration = Duration::from_secs(20);
// Together less than the 40 seconds after which an app takes silence for a lost link.
const ASK: Duration = Duration::from_secs(5);
const HAND: Duration = Duration::from_secs(10);
const START: Duration = Duration::from_secs(15);
/// How long the old one points to the new one.
const POINT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Another gateway may be on this computer already, for somebody else.
const PORTS: std::ops::Range<u16> = DEFAULT_PORT..DEFAULT_PORT + 10;

static AGAIN: Notify = Notify::const_new();

/// The port a gateway here would use, kept while others see if they can reach it.
static HELD: Mutex<Option<Held>> = Mutex::new(None);

struct Held {
    port: u16,
    until: Instant,
    _sockets: Vec<TcpListener>,
}

/// What this computer is to meh has changed, so mehd has to start over.
pub async fn start_again() {
    AGAIN.notified().await;
}

fn again_in(wait: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        AGAIN.notify_one();
    });
}

// The computer that takes over.

/// Where this computer's gateway would be. Keeps the port for a while.
pub fn could_host(home: &Home, own: DeviceId) -> Result<Moved, String> {
    let config = Config::load(home).map_err(say)?;
    let key = DeviceKey::load_or_create(&home.0.join("device.key")).map_err(say)?;
    let certificate = GatewayCertificate::load_or_create(&home.0).map_err(say)?;
    let there = |addresses: &[SocketAddr], name| Moved {
        gateway: own,
        key: key.public(),
        name,
        addresses: reachable(addresses),
        certificate: Bytes(certificate.fingerprint().to_vec()),
    };
    // It was the gateway before, and still listens there for devices that were away.
    // Those won't notice that it was ever another one.
    if let Role::Worker {
        hosted: Some(hosted),
        ..
    } = &config.role
    {
        let addresses = config::addresses(&hosted.listen, hosted.port);
        return Ok(there(&addresses, config.name));
    }
    // The app asks, and then the gateway: they should hear the same.
    let mut held = HELD.lock().unwrap();
    let ports = held.take().map_or(PORTS, |held| held.port..held.port + 1);
    let mut last = None;
    for port in ports.chain(PORTS) {
        let addresses = config::addresses(&[], port);
        let bound = addresses.iter().map(TcpListener::bind);
        match bound.collect::<io::Result<Vec<_>>>() {
            Ok(sockets) => {
                let until = Instant::now() + TRY_IT;
                *held = Some(Held {
                    port,
                    until,
                    _sockets: sockets,
                });
                tokio::spawn(async move {
                    tokio::time::sleep_until(until).await;
                    HELD.lock().unwrap().take_if(|held| held.until <= until);
                });
                return Ok(there(&addresses, config.name));
            }
            Err(error) => last = Some(error),
        }
    }
    let why = last.map_or_else(String::new, |error| error.to_string());
    Err(format!("couldn't listen on a port there: {why}"))
}

/// Without this computer's address for itself, unless there's no other.
pub fn reachable(addresses: &[SocketAddr]) -> Vec<String> {
    let outside = addresses.iter().filter(|a| !a.ip().is_loopback());
    let outside: Vec<_> = outside.map(ToString::to_string).collect();
    if outside.is_empty() {
        return addresses.iter().map(ToString::to_string).collect();
    }
    outside
}

/// Keep what the gateway hands over, and start again as the gateway.
pub fn take_over(desk: &Desk, to: &Moved, database: &Bytes, secrets: &Lent) -> Result<(), String> {
    let home = desk.home();
    let mut config = Config::load(home).map_err(say)?;
    let Role::Worker { paired, hosted } = config.role else {
        return Err("this computer doesn't belong to that gateway".into());
    };
    let port = to.addresses.first().and_then(|address| {
        let (_, port) = address.rsplit_once(':')?;
        port.parse().ok()
    });
    let port = port.ok_or("it didn't say which port to use")?;
    if !desk.worker().hold_turns() {
        return Err("a thread is running there. Wait for it, or stop it".into());
    }
    let was_gateway = hosted.is_some();
    config.name.clone_from(&to.name);
    config.role = Role::Gateway {
        listen: hosted.as_ref().map_or_else(Vec::new, |h| h.listen.clone()),
        port,
        from: Some(Before { paired, hosted }),
        to: None,
    };
    let keep = || {
        // Another database's journal would ruin this one.
        remove(&home.0.join("gateway.db-wal"));
        remove(&home.0.join("gateway.db-shm"));
        write_private(&home.0.join("gateway.db"), &database.0)?;
        let secrets = serde_json::to_vec(&secrets.0)?;
        write_private(&home.0.join("secrets.json"), &secrets)?;
        config.save(home)
    };
    keep().map_err(|error| {
        forget(home, was_gateway);
        desk.worker().let_turns();
        format!("couldn't keep the gateway's data: {error}")
    })?;
    again_in(Duration::from_millis(500));
    Ok(())
}

/// Ask the gateway before this one which of the two it is. It may be busy deciding, or
/// off, so this can take a while.
async fn is_it_me(before: &Paired, own: DeviceId, key: &DeviceKey) -> bool {
    let mut wait = Duration::from_millis(200);
    loop {
        let client = Client::new(before.clone(), key.clone());
        let answer = match &client {
            Ok(client) => client.get::<Index>("/v1/index").await.map(drop),
            Err(error) => {
                tracing::error!("exception.message" = %error, "couldn't ask the gateway");
                return false;
            }
        };
        match answer {
            Ok(()) | Err(ClientError::Refused { status: 403, .. }) => return false,
            Err(ClientError::Moved(to)) => return to.gateway == own,
            // It's deciding.
            Err(ClientError::Refused { .. }) => wait = Duration::from_millis(200),
            Err(_) => wait = (wait * 2).min(Duration::from_secs(10)),
        }
        tokio::time::sleep(wait).await;
    }
}

/// For a gateway that's taking over: find out whether it is one. Answers with that.
pub async fn settle_in(gateway: &Gateway, home: &Home, before: &Before) -> bool {
    if !is_it_me(&before.paired, gateway.id(), gateway.key()).await {
        tracing::warn!("the gateway before this one carries on instead");
        go_back(home, before);
        again_in(Duration::ZERO);
        return false;
    }
    gateway.carry_on();
    tracing::info!("this computer is the gateway now");
    let saved = Config::load(home).and_then(|mut config| {
        if let Role::Gateway { from, .. } = &mut config.role {
            *from = None;
        }
        config.save(home)
    });
    log_error("couldn't save that this is the gateway", saved);
    let gone = Op::Gateway {
        id: before.paired.gateway,
        addresses: vec![],
        certificate: Bytes(vec![]),
    };
    log_error("couldn't note who the gateway is", gateway.set(gone));
    true
}

/// It couldn't even start as a gateway. Answers with whether it's a worker again, and can
/// start as that.
pub async fn give_up(home: &Home) -> bool {
    let config = Config::load(home).ok();
    let Some((
        Role::Gateway {
            from: Some(before), ..
        },
        own,
    )) = config.map(|config| (config.role, config.device))
    else {
        return false;
    };
    let Ok(key) = DeviceKey::load_or_create(&home.0.join("device.key")) else {
        return false;
    };
    !is_it_me(&before.paired, own, &key).await && go_back(home, &before)
}

fn go_back(home: &Home, before: &Before) -> bool {
    let saved = Config::load(home).and_then(|mut config| {
        config.role = Role::Worker {
            paired: before.paired.clone(),
            hosted: before.hosted.clone(),
        };
        config.save(home)
    });
    let saved = log_error("couldn't save who the gateway is", saved).is_some();
    if saved {
        forget(home, before.hosted.is_some());
    }
    saved
}

// The computer that hands over.

/// Make `to` the gateway. By the time this answers, it is.
pub async fn hand_over(
    gateway: Gateway,
    device: DeviceId,
    to: DeviceId,
) -> Result<Moved, GatewayError> {
    let refuse = |why: String| GatewayError::Worker(why);
    let (own, name) = gateway.may_move(device, to)?;
    let command = WorkerCommand::CouldHost;
    let found = timeout(ASK, gateway.ask_worker(device, to, command)).await;
    let found = found.unwrap_or_else(|_| Err(GatewayError::Offline(name.clone())))?;
    let mut new: Moved = serde_json::from_value(found).map_err(|e| refuse(e.to_string()))?;
    // It may not know what you call it.
    new.name.clone_from(&name);
    if new.gateway != to {
        return Err(refuse(format!("{name} didn't say who it is")));
    }
    if !can_reach(&new.addresses).await {
        let at = new.addresses.join(" or ");
        return Err(refuse(format!(
            "{own} can't reach {name} at {at}. Your devices have to be able to, too"
        )));
    }
    gateway.hold(&name)?;
    // It starts again at the end, which would cut off a turn that starts meanwhile.
    let worker = gateway.worker();
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.carry_on();
        return Err(refuse(format!(
            "{own} is running a thread. Wait for it to finish, or stop it"
        )));
    }
    let result = async {
        // Nothing may renew a sign-in from here on: that would end the copy.
        let _renewing = gateway.renewing().await;
        gateway.note_move(device, &name);
        let (database, secrets) = gateway.all_it_keeps()?;
        let home = Home(gateway.folder().to_owned());
        let mut config = Config::load(&home)?;
        let paired = new.paired(gateway.id());
        // Written down first. If this computer stops now, it looks for the new one when
        // it's back.
        let Role::Gateway { to: heading, .. } = &mut config.role else {
            return Err(refuse(format!("{own} isn't set up as a gateway")));
        };
        *heading = Some(Box::new(paired.clone()));
        config.save(&home)?;
        let hand = gateway.hand(to, new.clone(), database, secrets);
        let handed = timeout(HAND, hand).await;
        let handed = handed.unwrap_or_else(|_| Err(GatewayError::Offline(name.clone())));
        let started = match &handed {
            Ok(()) => answers(&paired, gateway.key()).await,
            Err(_) => false,
        };
        if !started {
            step_back(&home)?;
            handed?;
            return Err(refuse(format!(
                "{name} didn't start as the gateway, so {own} still is"
            )));
        }
        step_down(&home, paired)?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        gateway.carry_on();
        if let Some(worker) = worker {
            worker.let_turns();
        }
        return Err(error);
    }
    // Told only once the new one is there for everybody, or they'd have to try twice.
    gateway.step_down(new.clone());
    let paired = new.paired(gateway.id());
    let _ = timeout(ASK, there_for_everybody(&paired, gateway.key())).await;
    gateway.point_to(new.clone());
    // Long enough for everyone who's connected to hear it.
    again_in(Duration::from_secs(2));
    Ok(new)
}

/// This computer stopped while it was handing over. Finish that if the new gateway is
/// there. Otherwise this one still is.
pub async fn finish(home: &Home, key: &DeviceKey) -> io::Result<Config> {
    let config = Config::load(home)?;
    let Role::Gateway { to: Some(to), .. } = &config.role else {
        return Ok(config);
    };
    if answers(to, key).await {
        step_down(home, (**to).clone())?;
    } else {
        step_back(home)?;
    }
    Config::load(home)
}

fn step_back(home: &Home) -> io::Result<()> {
    let mut config = Config::load(home)?;
    if let Role::Gateway { to, .. } = &mut config.role {
        *to = None;
    }
    config.save(home)
}

fn step_down(home: &Home, paired: Paired) -> io::Result<()> {
    let mut config = Config::load(home)?;
    if let Role::Gateway { listen, port, .. } = &config.role {
        config.role = Role::Worker {
            paired: Box::new(paired),
            hosted: Some(config::Hosted {
                listen: listen.clone(),
                port: *port,
                until_ms: crate::now_ms() + POINT.as_millis() as u64,
            }),
        };
    }
    config.save(home)?;
    // The new one keeps these now, and no longer gives them to this one for its disk.
    remove(&home.0.join("secrets.json"));
    Ok(())
}

async fn answers(to: &Paired, key: &DeviceKey) -> bool {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return false;
    };
    let asks = async {
        while client.get::<Index>("/v1/index").await.is_err() {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    timeout(START, asks).await.is_ok()
}

/// Until the new gateway has heard that this one isn't it any more.
async fn there_for_everybody(to: &Paired, key: &DeviceKey) {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return;
    };
    let settled = |index: Index| {
        let this = index.state.devices.get(&to.device);
        this.is_some_and(|this| this.gateway.is_none())
    };
    while !client.get("/v1/index").await.is_ok_and(settled) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// Everyone else.

/// Belong to the new gateway from now on. Threads here don't notice.
pub fn follow(home: &Home, now: &Paired, to: &Moved) -> Paired {
    let new = now.with(to);
    let saved = Config::load(home).and_then(|mut config| {
        if let Role::Worker { paired, .. } = &mut config.role {
            **paired = new.clone();
        }
        config.save(home)
    });
    log_error("couldn't save who the gateway is", saved);
    tracing::info!("{} is the gateway now", to.name);
    new
}

/// Remove what only a gateway keeps. One that points to the new gateway still has to know
/// its devices.
pub fn forget(home: &Home, points: bool) {
    remove(&home.0.join("secrets.json"));
    if !points {
        for name in ["gateway.db-wal", "gateway.db-shm", "gateway.db"] {
            remove(&home.0.join(name));
        }
    }
}

fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            tracing::error!("exception.message" = %error, "couldn't remove {}", path.display());
        }
        _ => {}
    }
}

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;

    fn paired(device: DeviceId, name: &str) -> Paired {
        Paired {
            device,
            gateway: DeviceId::new(1),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: name.into(),
            // Nobody listens there.
            addresses: vec!["127.0.0.1:1".into()],
            certificate: Bytes(vec![0; 32]),
        }
    }

    fn home() -> Home {
        let folder = std::env::temp_dir().join(format!("meh-moving-{}", ThreadId::new(1)));
        Home(folder)
    }

    fn save(home: &Home, role: impl FnOnce(DeviceId) -> Role) -> Config {
        let mut config = Config::load(home).unwrap();
        config.role = role(config.device);
        config.save(home).unwrap();
        config
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_gateway_waits_for_the_one_before_it() {
        let home = home();
        let mut before = None;
        let config = save(&home, |device| {
            before = Some(Before {
                paired: Box::new(paired(device, "atlas")),
                hosted: None,
            });
            Role::Gateway {
                listen: vec![],
                port: DEFAULT_PORT,
                from: before.clone(),
                to: None,
            }
        });
        let key = DeviceKey::generate();
        let gateway = Gateway::open(&home.0, config.device, key, "gpu").unwrap();
        std::fs::write(home.0.join("secrets.json"), "{}").unwrap();
        let settling = settle_in(&gateway, &home, before.as_ref().unwrap());
        // Silence isn't an answer, however long it lasts.
        assert!(
            timeout(Duration::from_secs(60 * 60), settling)
                .await
                .is_err()
        );
        assert_eq!(Config::load(&home).unwrap(), config);
        assert!(home.0.join("secrets.json").exists());
        std::fs::remove_dir_all(&home.0).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_gateway_that_stopped_halfway_is_still_the_gateway() {
        let home = home();
        save(&home, |device| Role::Gateway {
            listen: vec![],
            port: DEFAULT_PORT,
            from: None,
            to: Some(Box::new(paired(device, "gpu"))),
        });
        let config = finish(&home, &DeviceKey::generate()).await.unwrap();
        assert!(matches!(config.role, Role::Gateway { to: None, .. }));
        std::fs::remove_dir_all(&home.0).unwrap();
    }
}
