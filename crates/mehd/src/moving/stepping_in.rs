use crate::{
    config::{Config, Role},
    gateway::{Gateway, GatewayError},
    home::Home,
    machine,
    moving::{
        self,
        moving_out::{refuse, those_that_answer},
    },
    now_ms,
};
use meh_link::{
    api::BecomeWorker,
    client,
    keys::DeviceKey,
    pairing::{Code, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

fn next_key(home: &Home) -> PathBuf {
    home.0.join("device.next")
}

pub async fn become_worker(
    gateway: Gateway,
    app: DeviceId,
    ask: BecomeWorker,
) -> Result<DeviceId, GatewayError> {
    let own = gateway.may_move_out(app)?;
    if ask.of == gateway.id() {
        return Err(refuse(format!("{own} is the gateway already")));
    }
    let home = Home(gateway.folder().to_owned());
    let own_addresses = Config::load(&home)?.own_addresses();
    let mut addresses = ask.addresses;
    addresses.retain(|address| !own_addresses.contains(address));
    let answers = those_that_answer(&addresses).await;
    if answers.is_empty() {
        let at = addresses.join(" or ");
        return Err(refuse(format!("{own} can't reach that gateway at {at}")));
    }
    gateway.hold("another gateway")?;
    let worker = gateway.worker();
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.carry_on();
        return Err(refuse(format!(
            "{own} is running a thread. Wait for it to finish, or stop it"
        )));
    }
    let mut joined = Err(refuse(format!("{own} can't reach that gateway")));
    for address in &answers {
        joined = join(&home, address, &ask.code, ask.of).await;
        if joined.is_ok() {
            break;
        }
    }
    if joined.is_err() {
        moving::remove(&next_key(&home));
        gateway.carry_on();
        if let Some(worker) = worker {
            worker.let_turns();
        }
    } else {
        moving::again_in(Duration::from_millis(500));
    }
    joined
}

async fn join(
    home: &Home,
    address: &str,
    code: &str,
    of: DeviceId,
) -> Result<DeviceId, GatewayError> {
    let code: Code = code
        .parse()
        .map_err(|_| refuse("that isn't a code".into()))?;
    let key = DeviceKey::generate();
    key.replace(&next_key(home))?;
    let mut config = Config::load(home)?;
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name: config.name.clone(),
        kind: DeviceKind::Computer,
    };
    let id = introduction.id;
    let pairing = client::pair_machine(address, &code, false, introduction, machine::id(home));
    let (paired, another_name) = pairing.await.map_err(|error| refuse(error.to_string()))?;
    if paired.gateway != of {
        return Err(refuse(format!(
            "{address} is {}, not the gateway you chose",
            paired.gateway_name
        )));
    }
    config.device = id;
    config.name = another_name.unwrap_or(config.name);
    config.role = Role::Worker {
        paired: Box::new(paired),
        hosted: None,
    };
    (config.taken, config.was_gateway) = (None, true);
    config.save(home)?;
    Ok(id)
}

pub fn finish(home: &Home) -> io::Result<()> {
    let mut config = Config::load(home)?;
    if !config.was_gateway {
        return Ok(());
    }
    take_key(&next_key(home), &home.0.join("device.key"))?;
    moving::forget(home, false);
    config.was_gateway = false;
    config.save(home)
}

fn take_key(next: &Path, key: &Path) -> io::Result<()> {
    match std::fs::rename(next, key) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && key.exists() => Ok(()),
        done => done,
    }
}
