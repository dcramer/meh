use crate::{
    gateway_transfer::{pause, reachability::reachable, refusal, request_restart, resume},
    now_ms,
    worker::Worker,
};
use meh_daemon_common::{
    config::{Config, Role},
    home::Home,
    machine_id,
    private::remove_or_report,
};
use meh_gateway::{Gateway, GatewayError};
use meh_link::{
    api::gateway_migration::JoinGateway,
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

pub async fn join_gateway(
    gateway: Gateway,
    worker: Option<Worker>,
    app: DeviceId,
    ask: JoinGateway,
) -> Result<DeviceId, GatewayError> {
    let own = gateway.check_transfer(app)?;
    if ask.gateway == gateway.id() {
        return Err(refusal(format!("{own} is the gateway already")));
    }
    let home = Home(gateway.folder().to_owned());
    let own_addresses = Config::load(&home)?.own_addresses();
    let mut addresses = ask.addresses;
    addresses.retain(|address| !own_addresses.contains(address));
    let answers = reachable(&addresses).await;
    if answers.is_empty() {
        let at = addresses.join(" or ");
        return Err(refusal(format!("{own} can't reach that gateway at {at}")));
    }
    let _still = gateway.pause_work().await?;
    let _lock = pause(&gateway, worker.as_ref(), &own, "another gateway")?;
    let mut joined = Err(refusal(format!("{own} can't reach that gateway")));
    for address in &answers {
        joined = pair(&home, address, &ask.code.0, ask.gateway).await;
        if joined.is_ok() {
            break;
        }
    }
    if joined.is_err() {
        remove_or_report(&next_key(&home));
        resume(&gateway, worker.as_ref());
    } else {
        request_restart(Duration::from_millis(500));
    }
    joined
}

async fn pair(
    home: &Home,
    address: &str,
    code: &str,
    of: DeviceId,
) -> Result<DeviceId, GatewayError> {
    let code: Code = code
        .parse()
        .map_err(|_| refusal("that isn't a code".into()))?;
    let key = DeviceKey::generate().replace(&next_key(home))?;
    let name = Config::load(home)?.name;
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name,
        kind: DeviceKind::Computer,
    };
    let id = introduction.id;
    let pairing = client::pair_machine(address, &code, false, introduction, machine_id::read(home));
    let (paired, another_name) = pairing.await.map_err(|error| refusal(error.to_string()))?;
    if paired.gateway != of {
        return Err(refusal(format!(
            "{address} is {}, not the gateway you chose",
            paired.gateway_name
        )));
    }
    Config::change(home, |config| {
        config.device = id;
        config.role = Role::Worker {
            paired: Box::new(paired),
            hosted: None,
        };
        if let Some(name) = another_name {
            config.name = name;
        }
        (config.taken, config.was_gateway) = (None, true);
    })?;
    Ok(id)
}

pub fn finish(home: &Home) -> io::Result<()> {
    if !Config::load(home)?.was_gateway {
        return Ok(());
    }
    replace_key(&next_key(home), &home.0.join("device.key"))?;
    super::delete_gateway_data(home, false);
    Config::change(home, |config| config.was_gateway = false)
}

fn replace_key(next: &Path, key: &Path) -> io::Result<()> {
    match std::fs::rename(next, key) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && key.exists() => Ok(()),
        done => done,
    }
}
