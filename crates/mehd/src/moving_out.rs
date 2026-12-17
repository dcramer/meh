use crate::{
    config::{Config, Role, Taken},
    desk::{Home, log_error},
    gateway::{Gateway, GatewayError},
    moving::{self, again_in},
    secrets::write_private,
};
use meh_link::{
    api::{Expected, Moved, Settle, TakeIn, WorkerCommand},
    client::{self, Client, ClientError, Paired, can_reach},
    keys::DeviceKey,
    pairing::Bytes,
    release::Version,
    shared::Op,
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeMap, future::Future};
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;

const ASK: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(10);
const LONGEST_WAIT: Duration = Duration::from_secs(30);
const DATABASE: &str = "gateway.db";
const SECRETS: &str = "secrets.json";

fn folder(home: &Home) -> PathBuf {
    home.0.join("moving")
}

fn incoming(home: &Home) -> PathBuf {
    folder(home).join("incoming")
}

fn before(home: &Home) -> PathBuf {
    folder(home).join("before")
}

async fn all<T: Send + 'static>(
    asked: impl IntoIterator<Item = impl Future<Output = T> + Send + 'static>,
) -> Vec<T> {
    let asked: Vec<_> = asked.into_iter().map(tokio::spawn).collect();
    let mut answers = vec![];
    for answer in asked {
        answers.extend(answer.await);
    }
    answers
}

pub(crate) fn refuse(why: String) -> GatewayError {
    GatewayError::Worker(why)
}

async fn cut_off(gateway: &Gateway, app: DeviceId, addresses: &[String]) -> Vec<String> {
    let asked = gateway.other_workers().into_iter().map(|(worker, name)| {
        let addresses = addresses.to_vec();
        let gateway = gateway.clone();
        async move {
            let command = WorkerCommand::CanReach { addresses };
            let answer = timeout(ASK, gateway.ask_worker(app, worker, command)).await;
            let cant = matches!(answer, Ok(Ok(answer)) if answer == false);
            cant.then_some(name)
        }
    });
    all(asked).await.into_iter().flatten().collect()
}

pub(crate) async fn those_that_answer(addresses: &[String]) -> Vec<String> {
    let tried = addresses.iter().cloned().map(|address| async move {
        let answers = can_reach(std::slice::from_ref(&address)).await;
        answers.then_some(address)
    });
    all(tried).await.into_iter().flatten().collect()
}

async fn nearest_first(addresses: Vec<String>) -> Vec<String> {
    let tried = addresses.into_iter().map(|address| async move {
        let answers = can_reach(std::slice::from_ref(&address)).await;
        (address, answers)
    });
    let (near, far): (Vec<_>, Vec<_>) = all(tried).await.into_iter().partition(|it| it.1);
    near.into_iter().chain(far).map(|(it, _)| it).collect()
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
        ticket,
    } = expected;
    if new.gateway == gateway.id() {
        return Err(refuse(format!("{own} is the gateway already")));
    }
    if release
        .parse::<Version>()
        .is_ok_and(|release| release < Version::own())
    {
        return Err(refuse(format!(
            "{} runs an older meh than {own}. Update it first",
            new.name
        )));
    }
    if !can_reach(&new.addresses).await {
        let at = new.addresses.join(" or ");
        return Err(refuse(format!("{own} can't reach {} at {at}", new.name)));
    }
    let cut_off = cut_off(&gateway, app, &new.addresses).await;
    if !cut_off.is_empty() {
        return Err(refuse(format!(
            "{} can't reach {}. Put them on the same network, or remove what you don't use anymore",
            cut_off.join(" and "),
            new.name
        )));
    }
    new.addresses = nearest_first(new.addresses).await;
    gateway.hold(&new.name)?;
    let worker = gateway.worker();
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.carry_on();
        return Err(refuse(format!(
            "{own} is running a thread. Wait for it to finish, or stop it"
        )));
    }
    let home = Home(gateway.folder().to_owned());
    if let Err(error) = hand_everything(&gateway, &home, app, &own, &mut new, ticket).await {
        gateway.carry_on();
        if let Some(worker) = worker {
            worker.let_turns();
        }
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
    ticket: String,
) -> Result<(), GatewayError> {
    let _renewing = gateway.renewing().await;
    gateway.note_move(app, &new.name);
    let (name, database, secrets) = gateway.all_it_keeps_for(new)?;
    new.name = name;
    let paired = new.paired(gateway.id());
    let mut config = Config::load(home)?;
    let Role::Gateway { to, .. } = &mut config.role else {
        return Err(refuse(format!("{own} isn't set up as a gateway")));
    };
    *to = Some(Box::new(paired.clone()));
    config.calls_off.retain(|it| it.gateway != paired.gateway);
    config.calls_off.push(paired.clone());
    config.save(home)?;
    let take = TakeIn {
        from: gateway.id(),
        name: new.name.clone(),
        database,
        secrets,
    };
    let handed = client::hand_in(new, &ticket, &take).await;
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
    match client.post("/v1/gateway/settle", &Settle { stays }).await {
        Ok(()) | Err(ClientError::Moved(_) | ClientError::WrongGateway { .. }) => true,
        Err(ClientError::Refused { status, .. }) => status < 500,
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
            let forgotten = Config::load(&home).and_then(|mut config| {
                config.calls_off.retain(|it| *it != to);
                config.save(&home)
            });
            log_error("couldn't save that a move was called off", forgotten);
            return;
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_WAIT);
    }
}

pub fn take_in(gateway: &Gateway, take: &TakeIn) -> Result<(), GatewayError> {
    let home = Home(gateway.folder().to_owned());
    gateway.wait_for(take.from)?;
    let worker = gateway.worker();
    if worker.is_some_and(|worker| !worker.hold_turns()) {
        gateway.carry_on();
        return Err(refuse(
            "a thread is running there. Wait for it, or stop it".into(),
        ));
    }
    if let Err(error) = keep(gateway, &home, take) {
        let _ = std::fs::remove_dir_all(folder(&home));
        gateway.carry_on();
        if let Some(worker) = worker {
            worker.let_turns();
        }
        return Err(refuse(format!("couldn't keep the gateway's data: {error}")));
    }
    again_in(Duration::from_millis(500));
    Ok(())
}

fn keep(gateway: &Gateway, home: &Home, take: &TakeIn) -> Result<(), GatewayError> {
    let _ = std::fs::remove_dir_all(folder(home));
    let (database, secrets) = gateway.all_it_keeps()?;
    put(&before(home), &database, &secrets.0)?;
    put(&incoming(home), &take.database, &take.secrets.0)?;
    gateway.is_known_in(&incoming(home))?;
    let mut config = Config::load(home)?;
    config.taken = Some(Taken {
        from: take.from,
        name_before: std::mem::replace(&mut config.name, take.name.clone()),
        started: false,
        undo: false,
    });
    Ok(config.save(home)?)
}

fn put(folder: &Path, database: &Bytes, secrets: &BTreeMap<String, String>) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    write_private(&folder.join(DATABASE), &database.0)?;
    write_private(&folder.join(SECRETS), &serde_json::to_vec(secrets)?)
}

pub fn put_in_place(home: &Home) -> io::Result<()> {
    let mut config = Config::load(home)?;
    let Some(taken) = config.taken.clone() else {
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
        config.taken = None;
        config.name = taken.name_before;
        config.save(home)?;
        let _ = std::fs::remove_dir_all(folder(home));
    }
    Ok(())
}

fn change(home: &Home, change: impl FnOnce(&mut Taken)) -> io::Result<bool> {
    let mut config = Config::load(home)?;
    let Some(taken) = &mut config.taken else {
        return Ok(false);
    };
    change(taken);
    config.save(home)?;
    Ok(true)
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
    let taken = Config::load(home).and_then(|mut config| {
        let taken = config.taken.take();
        config.save(home)?;
        Ok(taken)
    });
    let Some(Some(taken)) = log_error("couldn't save that this is the gateway", taken) else {
        return;
    };
    let _ = std::fs::remove_dir_all(folder(home));
    gateway.carry_on();
    tracing::info!("this device is the gateway now");
    let gone = Op::Gateway {
        id: taken.from,
        addresses: vec![],
        certificate: Bytes(vec![]),
    };
    log_error("couldn't note who the gateway is", gateway.set(gone));
}
