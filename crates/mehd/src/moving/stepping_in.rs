use crate::{
    config::{Config, Role},
    gateway::{Gateway, GatewayError},
    home::Home,
    machine,
    moving::{self, hold_still, let_go, reach::those_that_answer, refuse},
    now_ms,
    private::remove_or_report,
};
use meh_link::{
    api::moving::JoinGateway,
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
    ask: JoinGateway,
) -> Result<DeviceId, GatewayError> {
    let own = gateway.may_move_out(app)?;
    if ask.gateway == gateway.id() {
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
    let _still = gateway.stands_still().await?;
    let _turn = hold_still(&gateway, &own, "another gateway")?;
    let mut joined = Err(refuse(format!("{own} can't reach that gateway")));
    for address in &answers {
        joined = join(&home, address, &ask.code.0, ask.gateway).await;
        if joined.is_ok() {
            break;
        }
    }
    if joined.is_err() {
        remove_or_report(&next_key(&home));
        let_go(&gateway);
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
    let key = DeviceKey::generate().replace(&next_key(home))?;
    let name = Config::load(home)?.name;
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name,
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
    take_key(&next_key(home), &home.0.join("device.key"))?;
    moving::forget(home, false);
    Config::change(home, |config| config.was_gateway = false)
}

fn take_key(next: &Path, key: &Path) -> io::Result<()> {
    match std::fs::rename(next, key) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && key.exists() => Ok(()),
        done => done,
    }
}
