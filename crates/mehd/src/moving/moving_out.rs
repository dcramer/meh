use crate::{
    config::{Config, Role, Taken},
    gateway::{Arrival, Gateway, GatewayError},
    home::Home,
    log_error,
    moving::{
        self, again_in,
        carrying::{Carried, Sending},
        hold_still, let_go, not_on_trial, reach, refuse,
    },
    update::trial,
};
use meh_link::{
    api::{
        Hidden, Moved,
        moving::{Expected, SendGateway, SettleMove},
    },
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    release::BuildNumber,
};
use meh_proto::id::DeviceId;
use std::{
    future::pending,
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

const SETTLE: Duration = Duration::from_secs(10);
const LONGEST_WAIT: Duration = Duration::from_secs(30);
const DATABASE: &str = "gateway.db";
const SECRETS: &str = "secrets.json";

pub struct Incoming {
    pub arrival: Arrival,
    pub name: String,
    pub database: Carried,
}

fn folder(home: &Home) -> PathBuf {
    home.0.join("moving")
}

fn incoming(home: &Home) -> PathBuf {
    folder(home).join("incoming")
}

fn before(home: &Home) -> PathBuf {
    folder(home).join("before")
}

pub async fn move_out(
    gateway: Gateway,
    app: DeviceId,
    expected: Expected,
) -> Result<Moved, GatewayError> {
    let own = gateway.may_move_out(app)?;
    let Expected {
        to: mut new,
        release,
        number,
        ticket,
    } = expected;
    if new.gateway == gateway.id() {
        return Err(refuse(format!("{own} is the gateway already")));
    }
    let number = number.or_else(|| BuildNumber::of(&release));
    if number.is_some_and(|number| number < BuildNumber::own()) {
        return Err(refuse(format!(
            "{} runs an older meh than {own}. Update it first",
            new.name
        )));
    }
    let home = Home(gateway.folder().to_owned());
    let not_called_off = Config::load(&home)?.calls_off;
    if not_called_off.iter().any(|it| it.gateway == new.gateway) {
        return Err(refuse(format!(
            "{} hasn't heard yet that the last move was called off. Try again in a minute",
            new.name
        )));
    }
    reach::everybody_reaches(&gateway, app, &own, &new).await?;
    new.addresses = reach::nearest_first(new.addresses).await;
    let _still = gateway.stands_still().await?;
    hold_still(&gateway, &own, &new.name)?;
    if let Err(error) = hand_everything(&gateway, &home, app, &own, &mut new, ticket).await {
        let_go(&gateway);
        call_off(&home, gateway.key());
        return Err(error);
    }
    let paired = new.paired(gateway.id());
    let settled = async {
        while !tell(&paired, gateway.key(), true).await {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let _ = timeout(SETTLE, settled).await;
    moving::pass_it_on(&gateway, &new).await;
    Ok(new)
}

async fn hand_everything(
    gateway: &Gateway,
    home: &Home,
    app: DeviceId,
    own: &str,
    new: &mut Moved,
    ticket: Hidden,
) -> Result<(), GatewayError> {
    gateway.note_move(app, &new.name);
    let (name, database) = gateway.all_it_keeps_for(new)?;
    new.name = name;
    let paired = new.paired(gateway.id());
    moving::heads_for(home, own, &paired, |config| {
        config.calls_off.push(paired.clone());
    })?;
    let asked = SendGateway {
        from: gateway.id(),
        name: new.name.clone(),
        size: Some(database.size()?),
    };
    let sending = Sending::begins();
    let body = database.sent(sending.clone(), pending()).await?;
    let body = reqwest::Body::wrap_stream(body.into_data_stream());
    let handed = tokio::select! {
        handed = client::hand_in(new, &ticket, &asked, body) => handed,
        () = sending.stalls() => Err(ClientError::Lost),
    };
    let started = handed.is_ok() && moving::answers(&paired, gateway.key()).await;
    if !started {
        moving::step_back(home)?;
        return Err(refuse(match handed {
            Err(error) => error.to_string(),
            Ok(()) => format!(
                "{} didn't start as the gateway, so {own} still is",
                new.name
            ),
        }));
    }
    moving::step_down(home, paired)?;
    Ok(())
}

async fn tell(to: &Paired, key: &DeviceKey, stays: bool) -> bool {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return true;
    };
    match client.ask(SettleMove { stays }).await {
        Ok(()) | Err(ClientError::Moved(_) | ClientError::WrongGateway { .. }) => true,
        Err(ClientError::Refused { code, .. }) => {
            code.is_certain() && !code.needs_a_newer_gateway()
        }
        Err(_) => false,
    }
}

pub fn call_off(home: &Home, key: &DeviceKey) {
    let config = Config::load(home).map(|config| config.calls_off);
    for to in config.unwrap_or_default() {
        tokio::spawn(call_one_off(home.clone(), key.clone(), to));
    }
}

fn is_called_off(home: &Home, to: &Paired) -> bool {
    Config::load(home).is_ok_and(|config| {
        let is_going_there = match &config.role {
            Role::Gateway { to: Some(now), .. } => now.gateway == to.gateway,
            _ => false,
        };
        config.calls_off.contains(to) && !is_going_there
    })
}

async fn call_one_off(home: Home, key: DeviceKey, to: Paired) {
    let mut wait = Duration::from_secs(1);
    while is_called_off(&home, &to) {
        if tell(&to, &key, false).await && is_called_off(&home, &to) {
            let forgotten = Config::change(&home, |config| {
                config.calls_off.retain(|it| *it != to);
            });
            log_error("couldn't save that a move was called off", forgotten);
            return;
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

pub async fn take_in(gateway: Gateway, incoming: Incoming) -> Result<(), GatewayError> {
    let still = gateway.stands_still().await?;
    let keeps = meh_telemetry::blocking(move || {
        let _still = still;
        keep_all(&gateway, incoming)
    });
    keeps.await.map_err(io::Error::other)?
}

fn keep_all(gateway: &Gateway, take: Incoming) -> Result<(), GatewayError> {
    let home = Home(gateway.folder().to_owned());
    not_on_trial(&home).map_err(refuse)?;
    take.arrival.is_taken()?;
    let worker = gateway.worker();
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.carry_on();
        return Err(refuse(
            "a thread is running there. Wait for it, or stop it".into(),
        ));
    }
    if let Err(error) = keep(gateway, &home, take) {
        let _ = std::fs::remove_dir_all(folder(&home));
        let_go(gateway);
        return Err(refuse(format!("couldn't keep the gateway's data: {error}")));
    }
    again_in(Duration::from_millis(500));
    Ok(())
}

fn keep(gateway: &Gateway, home: &Home, take: Incoming) -> Result<(), GatewayError> {
    let _ = std::fs::remove_dir_all(folder(home));
    put(&before(home), gateway.all_it_keeps()?)?;
    put(&incoming(home), take.database)?;
    gateway.is_known_in(&incoming(home))?;
    Ok(Config::change(home, |config| {
        config.taken = Some(Taken {
            from: take.arrival.from(),
            name_before: std::mem::replace(&mut config.name, take.name),
            started: false,
            undo: false,
        });
    })?)
}

fn put(folder: &Path, database: Carried) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    database.put(&folder.join(DATABASE))
}

pub fn put_in_place(home: &Home) -> io::Result<()> {
    let Some(taken) = Config::load(home)?.taken else {
        let _ = std::fs::remove_dir_all(folder(home));
        return Ok(());
    };
    let from = if taken.undo {
        before(home)
    } else {
        incoming(home)
    };
    if from.join(DATABASE).exists() {
        for name in ["gateway.db-wal", "gateway.db-shm"] {
            moving::remove(&home.0.join(name));
        }
        if from.join(SECRETS).exists() {
            std::fs::rename(from.join(SECRETS), home.0.join(SECRETS))?;
        }
        std::fs::rename(from.join(DATABASE), home.0.join(DATABASE))?;
    }
    if taken.undo {
        trial::forget_gateway(home);
        Config::change(home, |config| {
            config.taken = None;
            config.name = taken.name_before;
        })?;
        let _ = std::fs::remove_dir_all(folder(home));
    }
    Ok(())
}

fn change(home: &Home, change: impl FnOnce(&mut Taken)) -> io::Result<bool> {
    Config::change(home, |config| config.taken.as_mut().map(change).is_some())
}

pub fn give_up(home: &Home) -> bool {
    let config = Config::load(home).ok();
    let taken = config.and_then(|config| config.taken);
    if taken.is_none_or(|taken| taken.started || taken.undo) {
        return false;
    }
    let undone = change(home, |taken| taken.undo = true);
    log_error("couldn't go back to what this gateway had", undone).unwrap_or_default()
}

pub async fn settle_in(gateway: &Gateway, taken: &Taken) {
    let home = Home(gateway.folder().to_owned());
    while log_error(
        "couldn't save that this gateway started",
        change(&home, |taken| taken.started = true),
    )
    .is_none()
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    gateway.only(taken.from);
    while gateway.waits_for(taken.from) {
        if gateway.is_linked(taken.from) {
            settled(gateway, &home);
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub fn settle(gateway: &Gateway, device: DeviceId, stays: bool) -> Result<(), GatewayError> {
    let home = Home(gateway.folder().to_owned());
    let taken = Config::load(&home)?.taken;
    let is_from_it = taken.is_some_and(|taken| taken.from == device);
    match (is_from_it, stays) {
        (true, true) => settled(gateway, &home),
        (true, false) => {
            change(&home, |taken| taken.undo = true)?;
            tracing::warn!("the gateway before this one carries on instead");
            again_in(Duration::from_millis(500));
        }
        (false, true) => {}
        (false, false) => return Err(refuse("there's nothing to call off".into())),
    }
    Ok(())
}

fn settled(gateway: &Gateway, home: &Home) {
    trial::forget_gateway_once_it_works(home);
    let taken = Config::change(home, |config| config.taken.take());
    let Some(Some(taken)) = log_error("couldn't save that this is the gateway", taken) else {
        return;
    };
    let _ = std::fs::remove_dir_all(folder(home));
    gateway.carry_on();
    tracing::info!("this device is the gateway now");
    let noted = gateway.isnt_the_gateway(taken.from);
    log_error("couldn't note who the gateway is", noted);
}
