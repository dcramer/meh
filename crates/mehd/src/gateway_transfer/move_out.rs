use crate::{
    gateway_transfer::{
        PreviousRole, abort, check_not_on_trial, pause, reachability, redirect_devices, refusal,
        request_restart, resume, save_as_worker, save_target, wait_for_start,
    },
    log_error,
    worker::Worker,
};
use meh_daemon_common::{
    config::{Config, Role, Taken},
    database_copy::{DatabaseCopy, SendProgress},
    home::Home,
    operation_lock::OperationLock,
    private::remove_or_report,
    update::rollback,
};
use meh_gateway::{Gateway, GatewayError, IncomingTransfer};
use meh_link::{
    api::{
        Hidden, Moved,
        gateway_migration::{Expected, SendGateway, SettleMove},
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

pub struct ReceivedGateway {
    pub transfer: IncomingTransfer,
    pub name: String,
    pub database: DatabaseCopy,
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
    worker: Option<Worker>,
    app: DeviceId,
    expected: Expected,
) -> Result<Moved, GatewayError> {
    let own = gateway.check_transfer(app)?;
    let Expected {
        to: mut new,
        release,
        number,
        ticket,
    } = expected;
    if new.gateway == gateway.id() {
        return Err(refusal(format!("{own} is the gateway already")));
    }
    let number = number.or_else(|| BuildNumber::of(&release));
    if number.is_some_and(|number| number < BuildNumber::own()) {
        return Err(refusal(format!(
            "{} runs an older version of meh than {own}. Update it first",
            new.name
        )));
    }
    let home = Home(gateway.folder().to_owned());
    let not_called_off = Config::load(&home)?.calls_off;
    if not_called_off.iter().any(|it| it.gateway == new.gateway) {
        return Err(refusal(format!(
            "{} hasn't confirmed yet that the last move was canceled. Try again in a minute",
            new.name
        )));
    }
    reachability::check_all_devices(&gateway, app, &own, &new).await?;
    new.addresses = reachability::order_by_reachable(new.addresses).await;
    let _still = gateway.pause_work().await?;
    let _lock = pause(&gateway, worker.as_ref(), &own, &new.name)?;
    if let Err(error) = send_everything(&gateway, &home, app, &own, &mut new, ticket).await {
        abort(&gateway, worker.as_ref(), &home);
        send_cancellations(&home, gateway.key());
        return Err(error);
    }
    let paired = new.paired(gateway.id());
    let settled = async {
        while !send_outcome(&paired, gateway.key(), true).await {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let _ = timeout(SETTLE, settled).await;
    redirect_devices(&gateway, &new).await;
    Ok(new)
}

async fn send_everything(
    gateway: &Gateway,
    home: &Home,
    app: DeviceId,
    own: &str,
    new: &mut Moved,
    ticket: Hidden,
) -> Result<(), GatewayError> {
    gateway.audit_transfer(app, &new.name);
    let (name, database) = gateway.copy_database_for(new)?;
    new.name = name;
    let paired = new.paired(gateway.id());
    save_target(home, own, &paired, |config| {
        config.calls_off.push(paired.clone());
    })?;
    let asked = SendGateway {
        from: gateway.id(),
        name: new.name.clone(),
        size: Some(database.size()?),
    };
    let progress = SendProgress::new();
    let body = database.into_body(progress.clone(), pending()).await?;
    let body = reqwest::Body::wrap_stream(body.into_data_stream());
    let handed = tokio::select! {
        handed = client::hand_in(new, &ticket, &asked, body) => handed,
        () = progress.stalls() => Err(ClientError::Lost),
    };
    handed.map_err(|error| refusal(error.to_string()))?;
    wait_for_start(gateway, own, &paired, PreviousRole::Gateway).await?;
    save_as_worker(home, paired, Some(gateway))?;
    Ok(())
}

async fn send_outcome(to: &Paired, key: &DeviceKey, stays: bool) -> bool {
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

pub fn send_cancellations(home: &Home, key: &DeviceKey) {
    let config = Config::load(home).map(|config| config.calls_off);
    for to in config.unwrap_or_default() {
        tokio::spawn(send_cancellation(home.clone(), key.clone(), to));
    }
}

fn is_cancelled(home: &Home, to: &Paired) -> bool {
    Config::load(home).is_ok_and(|config| {
        let is_going_there = match &config.role {
            Role::Gateway { to: Some(now), .. } => now.gateway == to.gateway,
            _ => false,
        };
        config.calls_off.contains(to) && !is_going_there
    })
}

async fn send_cancellation(home: Home, key: DeviceKey, to: Paired) {
    let mut wait = Duration::from_secs(1);
    while is_cancelled(&home, &to) {
        if send_outcome(&to, &key, false).await && is_cancelled(&home, &to) {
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

pub async fn receive(
    gateway: Gateway,
    worker: Option<Worker>,
    incoming: ReceivedGateway,
    lock: OperationLock,
) -> Result<(), GatewayError> {
    let still = gateway.pause_work().await?;
    let keeps = meh_telemetry::blocking(move || {
        let _both = (still, lock);
        save_received(&gateway, worker.as_ref(), incoming)
    });
    keeps.await.map_err(io::Error::other)?
}

fn save_received(
    gateway: &Gateway,
    worker: Option<&Worker>,
    take: ReceivedGateway,
) -> Result<(), GatewayError> {
    let home = Home(gateway.folder().to_owned());
    check_not_on_trial(&home).map_err(refusal)?;
    take.transfer.accept()?;
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.unfreeze();
        return Err(refusal(
            "a thread is running there. Wait for it, or stop it".into(),
        ));
    }
    if let Err(error) = save(gateway, &home, take) {
        let _ = std::fs::remove_dir_all(folder(&home));
        resume(gateway, worker);
        return Err(refusal(format!(
            "couldn't keep the gateway's data: {error}"
        )));
    }
    request_restart(Duration::from_millis(500));
    Ok(())
}

fn save(gateway: &Gateway, home: &Home, take: ReceivedGateway) -> Result<(), GatewayError> {
    let _ = std::fs::remove_dir_all(folder(home));
    save_copy(&before(home), gateway.copy_database()?)?;
    save_copy(&incoming(home), take.database)?;
    gateway.check_is_known_in(&incoming(home))?;
    Ok(Config::change(home, |config| {
        config.taken = Some(Taken {
            from: take.transfer.from(),
            name_before: std::mem::replace(&mut config.name, take.name),
            started: false,
            undo: false,
        });
    })?)
}

fn save_copy(folder: &Path, database: DatabaseCopy) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    database.move_to(&folder.join(DATABASE))
}

pub fn install_received(home: &Home) -> io::Result<()> {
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
            remove_or_report(&home.0.join(name));
        }
        if from.join(SECRETS).exists() {
            std::fs::rename(from.join(SECRETS), home.0.join(SECRETS))?;
        }
        std::fs::rename(from.join(DATABASE), home.0.join(DATABASE))?;
    }
    if taken.undo {
        rollback::delete_gateway_backups(home);
        Config::change(home, |config| {
            config.taken = None;
            config.name = taken.name_before;
        })?;
        let _ = std::fs::remove_dir_all(folder(home));
    }
    Ok(())
}

fn change_received(home: &Home, change: impl FnOnce(&mut Taken)) -> io::Result<bool> {
    Config::change(home, |config| config.taken.as_mut().map(change).is_some())
}

pub fn roll_back(home: &Home) -> bool {
    let config = Config::load(home).ok();
    let taken = config.and_then(|config| config.taken);
    if taken.is_none_or(|taken| taken.started || taken.undo) {
        return false;
    }
    let undone = change_received(home, |taken| taken.undo = true);
    log_error("couldn't go back to what this gateway had", undone).unwrap_or_default()
}

pub async fn confirm(gateway: &Gateway, taken: &Taken) {
    let home = Home(gateway.folder().to_owned());
    while log_error(
        "couldn't save that this gateway started",
        change_received(&home, |taken| taken.started = true),
    )
    .is_none()
    {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    gateway.accept_only(taken.from);
    while gateway.is_waiting_for(taken.from) {
        if gateway.is_linked(taken.from) {
            finish(gateway, &home);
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
        (true, true) => finish(gateway, &home),
        (true, false) => {
            change_received(&home, |taken| taken.undo = true)?;
            tracing::warn!("the gateway before this one carries on instead");
            request_restart(Duration::from_millis(500));
        }
        (false, true) => {}
        (false, false) => return Err(refusal("there's no move to cancel".into())),
    }
    Ok(())
}

fn finish(gateway: &Gateway, home: &Home) {
    rollback::delete_gateway_backups_after_trial(home);
    let taken = Config::change(home, |config| config.taken.take());
    let Some(Some(_)) = log_error("couldn't save that this is the gateway", taken) else {
        return;
    };
    let _ = std::fs::remove_dir_all(folder(home));
    gateway.unfreeze();
    tracing::info!("this device is the gateway now");
    let noted = gateway.clear_other_gateways();
    log_error("couldn't note who the gateway is", noted);
}
