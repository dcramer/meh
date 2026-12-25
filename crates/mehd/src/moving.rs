pub(crate) mod carrying;
pub mod moving_out;
mod reach;
pub(crate) mod stepping_in;

use crate::{
    config::{self, Before, Config, Role},
    gateway::{Gateway, GatewayError, empty_secrets},
    home::Home,
    log_error,
    outpost::Outpost,
    ports::{self, PORTS},
    private,
    spare::why_not_written,
    update::{self, trial},
    words::say,
};
use carrying::Carried;
use meh_link::{
    api::{ErrorCode, Index, Moved, devices::GetIndex, for_worker, order::TakeOver},
    client::{Client, ClientError, Paired, can_reach},
    keys::DeviceKey,
    listen,
    pairing::Bytes,
    pretend,
    tls::GatewayCertificate,
};
use meh_proto::id::DeviceId;
use std::{
    io,
    net::{SocketAddr, TcpListener},
    path::Path,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    sync::{Notify, watch},
    time::{Instant, timeout},
};

const TRY_IT: Duration = Duration::from_secs(2 * 60);
const UNTIL_AGAIN: Duration = Duration::from_secs(5 * 60);
const ASK: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(15);
const STARTS_SLOWLY: u32 = 12;
const POINT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

static AGAIN: Notify = Notify::const_new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnderWay {
    Nothing,
    AMove,
    AnUpdate,
    ARestart,
}

static UNDER_WAY: LazyLock<watch::Sender<UnderWay>> =
    LazyLock::new(|| watch::Sender::new(UnderWay::Nothing));

static HELD: Mutex<Option<Held>> = Mutex::new(None);

struct Held {
    until: Instant,
    sockets: Vec<TcpListener>,
}

impl Held {
    fn keep_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        self.until = until;
        tokio::spawn(async move {
            tokio::time::sleep_until(until).await;
            HELD.lock().unwrap().take_if(|held| held.until <= until);
        });
    }
}

pub fn start_over(own: &Path) -> io::Error {
    let held = HELD.lock().unwrap().take();
    let reserved = held.as_ref().map_or(&[][..], |held| &held.sockets);
    update::start_over_with(own, None, reserved)
}

pub async fn start_again() {
    AGAIN.notified().await;
}

pub struct Turn(UnderWay);

impl Turn {
    fn begins(what: UnderWay) -> Option<Self> {
        let begins = UNDER_WAY.send_if_modified(|now| {
            let is_free = *now == UnderWay::Nothing;
            if is_free {
                *now = what;
            }
            is_free
        });
        begins.then(|| Self(what))
    }

    pub(crate) fn to_move(on: &str) -> Result<Self, GatewayError> {
        Self::begins(UnderWay::AMove).ok_or_else(|| {
            let why = match *UNDER_WAY.borrow() {
                UnderWay::AnUpdate => "is updating",
                UnderWay::ARestart => "is about to start again",
                UnderWay::AMove | UnderWay::Nothing => "is busy with another move",
            };
            refuse(format!("{on} {why}. Try again in a few minutes"))
        })
    }

    pub async fn to_update() -> Self {
        let mut under_way = UNDER_WAY.subscribe();
        loop {
            if let Some(turn) = Self::begins(UnderWay::AnUpdate) {
                return turn;
            }
            let _ = under_way.wait_for(|now| *now == UnderWay::Nothing).await;
        }
    }

    pub fn until_it_restarts(self) {
        UNDER_WAY.send_replace(UnderWay::ARestart);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        UNDER_WAY.send_if_modified(|now| {
            let is_its = *now == self.0;
            if is_its {
                *now = UnderWay::Nothing;
            }
            is_its
        });
    }
}

pub(crate) fn again_in(wait: Duration) {
    UNDER_WAY.send_replace(UnderWay::ARestart);
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        AGAIN.notify_one();
    });
}

pub fn could_host(home: &Home, own: DeviceId) -> Result<Moved, String> {
    let config = Config::load(home).map_err(say)?;
    let key = DeviceKey::load_or_create(&home.0.join("device.key")).map_err(say)?;
    let certificate = GatewayCertificate::load_or_create(&home.0).map_err(say)?;
    let there = |addresses: &[SocketAddr], name| Moved {
        gateway: own,
        key: key.public(),
        name,
        addresses: listen::for_others(addresses)
            .iter()
            .map(ToString::to_string)
            .collect(),
        certificate: Bytes(certificate.fingerprint().to_vec()),
    };
    if let Role::Worker {
        hosted: Some(hosted),
        ..
    } = &config.role
    {
        let addresses = listen::addresses(&hosted.listen, hosted.port);
        return Ok(there(&addresses, config.name));
    }
    let mut held = HELD.lock().unwrap();
    let held = match &mut *held {
        Some(held) => held,
        none => {
            let (_, sockets) = ports::bind_first(&[], PORTS)
                .map_err(|error| format!("couldn't listen on a port there: {error}"))?;
            let until = Instant::now();
            none.insert(Held { until, sockets })
        }
    };
    held.keep_for(TRY_IT);
    let addresses = held.sockets.iter().map(TcpListener::local_addr);
    let addresses: Vec<_> = addresses.collect::<io::Result<_>>().map_err(say)?;
    Ok(there(&addresses, config.name))
}

pub async fn take_over(outpost: &Outpost, take: TakeOver) -> Result<(), String> {
    let _turn = Turn::to_move("this device").map_err(say)?;
    let TakeOver { to, size } = take;
    let home = outpost.home();
    let config = Config::load(home).map_err(say)?;
    let Role::Worker { paired, hosted } = config.role else {
        return Err("this device doesn't belong to that gateway".into());
    };
    let port = to.addresses.first().and_then(|address| {
        let (_, port) = address.rsplit_once(':')?;
        port.parse().ok()
    });
    let port = port.ok_or("it didn't say which port to use")?;
    not_on_trial(home)?;
    if !outpost.worker().hold_turns() {
        return Err("a thread is running there. Wait for it, or stop it".into());
    }
    let held = HELD.lock().unwrap().take();
    let before = Before { paired, hosted };
    let becomes = async {
        let database = brings(outpost, size).await;
        let database =
            database.map_err(|error| format!("couldn't get the gateway's data: {error}"))?;
        becomes_it(home, &to, port, before, database)
    };
    if let Err(error) = becomes.await {
        outpost.worker().let_turns();
        return Err(error);
    }
    if let Some(mut held) = held {
        held.keep_for(UNTIL_AGAIN);
        *HELD.lock().unwrap() = Some(held);
    }
    again_in(Duration::from_millis(500));
    Ok(())
}

async fn brings(outpost: &Outpost, size: u64) -> Result<Carried, String> {
    let gateway_client = outpost
        .gateway_client()
        .ok_or("it isn't linked to that gateway")?;
    let database = gateway_client.download_database().await?;
    let received = Carried::received(&outpost.home().0, Some(size), database).await;
    received.map_err(|error| why_not_written(&error))
}

fn becomes_it(
    home: &Home,
    to: &Moved,
    port: u16,
    before: Before,
    database: Carried,
) -> Result<(), String> {
    not_on_trial(home)?;
    let hosted = before.hosted.clone();
    let was_gateway = hosted.is_some();
    let role = Role::Gateway {
        listen: hosted.map(|its| its.listen).unwrap_or_default(),
        port,
        from: Some(before),
        to: None,
    };
    let keep = || {
        remove(&home.0.join("gateway.db-wal"));
        remove(&home.0.join("gateway.db-shm"));
        database.put(&home.0.join("gateway.db"))?;
        Config::change(home, |config| {
            config.name.clone_from(&to.name);
            config.role = role;
        })
    };
    keep().map_err(|error| {
        forget(home, was_gateway);
        format!("couldn't keep the gateway's data: {error}")
    })
}

pub(crate) fn not_kept(error: io::Error) -> GatewayError {
    let why = why_not_written(&error);
    refuse(format!("couldn't keep the gateway's data: {why}"))
}

pub(crate) fn not_on_trial(home: &Home) -> Result<(), String> {
    match trial::is_on(home) {
        true => Err("it was just updated. Try again in a few minutes".into()),
        false => Ok(()),
    }
}

async fn is_it_me(before: &Paired, own: DeviceId, key: &DeviceKey) -> bool {
    let mut wait = Duration::from_millis(200);
    loop {
        let client = Client::new(before.clone(), key.clone());
        let answer = match &client {
            Ok(client) => client.ask(GetIndex::OURS).await.map(drop),
            Err(error) => {
                meh_telemetry::report!(error, "couldn't ask the gateway");
                return false;
            }
        };
        match answer {
            Ok(())
            | Err(ClientError::Refused {
                code: ErrorCode::NotPaired,
                ..
            }) => return false,
            Err(ClientError::Moved(to)) => return to.gateway == own,
            Err(ClientError::Refused { .. }) => wait = Duration::from_millis(200),
            Err(_) => wait = (wait * 2).min(Duration::from_secs(10)),
        }
        tokio::time::sleep(wait).await;
    }
}

async fn works_for(gateway: &Gateway, before: DeviceId) {
    while !gateway.is_linked(before) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub async fn settle_in(gateway: &Gateway, home: &Home, before: &Before) -> bool {
    let is_it = tokio::select! {
        is_it = is_it_me(&before.paired, gateway.id(), gateway.key()) => is_it,
        () = works_for(gateway, before.paired.gateway) => true,
    };
    if !is_it {
        tracing::warn!("the gateway before this one carries on instead");
        go_back(home, before);
        again_in(Duration::ZERO);
        return false;
    }
    gateway.carry_on();
    tracing::info!("this device is the gateway now");
    trial::forget_gateway_once_it_works(home);
    let saved = Config::change(home, |config| {
        if let Role::Gateway { from, .. } = &mut config.role {
            *from = None;
        }
    });
    log_error("couldn't save that this is the gateway", saved);
    let noted = gateway.is_the_only_one();
    log_error("couldn't note who the gateway is", noted);
    true
}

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
    let saved = Config::change(home, |config| {
        config.role = Role::Worker {
            paired: before.paired.clone(),
            hosted: before.hosted.clone(),
        };
    });
    let saved = log_error("couldn't save who the gateway is", saved).is_some();
    if saved {
        trial::forget_gateway(home);
        forget(home, before.hosted.is_some());
    }
    saved
}

fn refuse(why: String) -> GatewayError {
    GatewayError::Worker(why.into())
}

fn hold_still(gateway: &Gateway, own: &str, goes_to: &str) -> Result<Turn, GatewayError> {
    let turn = Turn::to_move(own)?;
    gateway.hold(goes_to)?;
    if gateway.worker().is_none_or(|worker| worker.hold_turns()) {
        return Ok(turn);
    }
    gateway.carry_on();
    Err(refuse(format!(
        "{own} is running a thread. Wait for it to finish, or stop it"
    )))
}

fn let_go(gateway: &Gateway) {
    gateway.carry_on();
    if let Some(worker) = gateway.worker() {
        worker.let_turns();
    }
}

pub(crate) fn carries_on(gateway: &Gateway, home: &Home) {
    log_error(
        "couldn't save that this is still the gateway",
        step_back(home),
    );
    let_go(gateway);
}

pub async fn could_move(
    gateway: &Gateway,
    device: DeviceId,
    to: DeviceId,
) -> Result<(String, Moved), GatewayError> {
    let (own, name) = gateway.may_move(device, to)?;
    let command = for_worker::CouldHost {};
    let mut new = gateway.ask_worker(device, to, command, ASK).await?;
    if new.gateway != to {
        return Err(refuse(format!("{name} didn't say who it is")));
    }
    new.name = name;
    Ok((own, new))
}

pub async fn hand_over(
    gateway: Gateway,
    device: DeviceId,
    to: DeviceId,
) -> Result<Moved, GatewayError> {
    let (own, new) = could_move(&gateway, device, to).await?;
    let name = new.name.clone();
    reach::everybody_reaches(&gateway, device, &own, &new).await?;
    let _still = gateway.stands_still().await?;
    let _turn = hold_still(&gateway, &own, &name)?;
    let home = Home(gateway.folder().to_owned());
    let result = async {
        gateway.note_move(device, &name);
        let database = gateway.all_it_keeps()?;
        let paired = new.paired(gateway.id());
        heads_for(&home, &own, &paired, |_| ())?;
        gateway.hand(to, new.clone(), database).await?;
        starts(&gateway, &own, &paired, Was::AWorker).await?;
        step_down(&home, paired)?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        carries_on(&gateway, &home);
        return Err(error);
    }
    pass_it_on(&gateway, &new).await;
    Ok(new)
}

pub(crate) async fn pass_it_on(gateway: &Gateway, new: &Moved) {
    gateway.step_down(new.clone());
    let paired = new.paired(gateway.id());
    let _ = timeout(ASK, there_for_everybody(&paired, gateway.key())).await;
    gateway.point_to(new.clone());
    again_in(Duration::from_secs(2));
}

pub async fn finish(home: &Home, key: &DeviceKey) -> io::Result<Config> {
    let config = Config::load(home)?;
    let Role::Gateway { to: Some(to), .. } = &config.role else {
        return Ok(config);
    };
    let was_a_gateway = config.calls_off.iter().any(|it| it.gateway == to.gateway);
    let was = if was_a_gateway {
        Was::AGateway
    } else {
        Was::AWorker
    };
    if answers_while_it_starts(to, key, (was, start()), || ()).await {
        step_down(home, (**to).clone())?;
    } else {
        step_back(home)?;
    }
    Config::load(home)
}

fn heads_for(
    home: &Home,
    own: &str,
    new: &Paired,
    also: impl FnOnce(&mut Config),
) -> Result<(), GatewayError> {
    let is_a_gateway = Config::change(home, |config| {
        let Role::Gateway { to, .. } = &mut config.role else {
            return false;
        };
        *to = Some(Box::new(new.clone()));
        also(config);
        true
    })?;
    match is_a_gateway {
        true => Ok(()),
        false => Err(refuse(format!("{own} isn't set up as a gateway"))),
    }
}

pub(crate) fn step_back(home: &Home) -> io::Result<()> {
    Config::change(home, |config| {
        if let Role::Gateway { to, .. } = &mut config.role {
            *to = None;
        }
    })
}

pub(crate) fn step_down(home: &Home, paired: Paired) -> io::Result<()> {
    Config::change(home, |config| {
        config.calls_off.retain(|it| it.gateway != paired.gateway);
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
    })?;
    trial::forget_gateway(home);
    keep_no_secrets(home);
    Ok(())
}

fn keep_no_secrets(home: &Home) -> bool {
    remove(&home.0.join("secrets.json"));
    forget_half_made(home);
    let emptied = empty_secrets(&home.0.join("gateway.db"));
    let emptied = log_error(
        "couldn't delete the gateway's keys from its database",
        emptied,
    );
    emptied.unwrap_or_default()
}

pub(crate) fn forget_half_made(home: &Home) {
    trial::forget_half_made(home);
    carrying::clear(home);
    for name in ["gateway.copy", "gateway.with", "gateway.new", "secrets.new"] {
        let file = home.0.join(name);
        private::beside(&file).for_each(|file| remove(&file));
        remove(&file);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Was {
    AWorker,
    AGateway,
}

impl Was {
    fn is_again(self, answer: &ClientError) -> bool {
        match answer {
            ClientError::WrongGateway { .. } => true,
            ClientError::Refused { code, .. } => {
                self == Self::AGateway && *code == ErrorCode::NotPaired
            }
            _ => false,
        }
    }
}

pub(crate) async fn starts(
    gateway: &Gateway,
    own: &str,
    to: &Paired,
    was: Was,
) -> Result<(), GatewayError> {
    let name = &to.gateway_name;
    let cancelled = gateway.waits_for_start();
    let is_slow = || gateway.start_is_slow(to.gateway, name);
    let started = tokio::select! {
        _ = cancelled => false,
        started = answers_while_it_starts(to, gateway.key(), (was, start()), is_slow) => started,
    };
    if !gateway.waits_no_more() {
        return Err(refuse(format!(
            "the move was cancelled, so {own} is still the gateway"
        )));
    }
    match started {
        true => Ok(()),
        false => Err(refuse(format!(
            "{name} didn't start as the gateway, so {own} still is"
        ))),
    }
}

fn start() -> Duration {
    pretend::wait_for_start().unwrap_or(START)
}

async fn answers_while_it_starts(
    to: &Paired,
    key: &DeviceKey,
    (was, start): (Was, Duration),
    is_slow: impl FnOnce(),
) -> bool {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return false;
    };
    let is_as_before = AtomicBool::new(false);
    let answers = async {
        while let Err(error) = client.ask(GetIndex::OURS).await {
            is_as_before.store(was.is_again(&error), Relaxed);
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    };
    let gives_up = async {
        let (began, mut is_slow) = (Instant::now(), Some(is_slow));
        let mut starting = began;
        loop {
            let still_starts = can_reach(&to.addresses).await && !is_as_before.load(Relaxed);
            if still_starts {
                starting = Instant::now();
            }
            if starting.elapsed() >= start || began.elapsed() >= start * STARTS_SLOWLY {
                return;
            }
            if still_starts
                && began.elapsed() >= start
                && let Some(is_slow) = is_slow.take()
            {
                is_slow();
            }
            tokio::time::sleep(start / 3).await;
        }
    };
    tokio::select! {
        () = answers => true,
        () = gives_up => false,
    }
}

async fn there_for_everybody(to: &Paired, key: &DeviceKey) {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return;
    };
    let settled = |index: Index| {
        let this = index.state.devices.get(&to.device);
        this.is_some_and(|this| this.gateway.is_none())
    };
    while !client.ask(GetIndex::OURS).await.is_ok_and(settled) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub fn follow(home: &Home, now: &Paired, to: &Moved) -> Paired {
    let new = now.with(to);
    let saved = Config::change(home, |config| {
        if let Role::Worker { paired, .. } = &mut config.role {
            **paired = new.clone();
        }
    });
    log_error("couldn't save who the gateway is", saved);
    tracing::info!("{} is the gateway now", to.name);
    new
}

pub fn forget(home: &Home, points: bool) {
    let is_empty = keep_no_secrets(home);
    trial::forget_gateway_with_secrets(home);
    if !points || !is_empty {
        let database = home.0.join("gateway.db");
        private::beside(&database).for_each(|file| remove(&file));
        remove(&database);
    }
    if !points {
        trial::forget_gateway(home);
        let _ = std::fs::remove_dir_all(crate::gateway::updates::folder(&home.0));
    }
}

pub(crate) fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            meh_telemetry::report!(error, "file.path" = %path.display(), "couldn't remove a file");
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired(device: DeviceId, name: &str) -> Paired {
        Paired {
            device,
            gateway: DeviceId::made_at(1),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: name.into(),
            addresses: vec!["127.0.0.1:1".into()],
            certificate: Bytes(vec![0; 32]),
        }
    }

    fn home() -> meh_testing::Within<Home> {
        meh_testing::Folder::new().holds(Home)
    }

    fn save(home: &Home, role: impl FnOnce(DeviceId) -> Role) -> Config {
        let mut config = Config::load(home).unwrap();
        config.role = role(config.device);
        config.save(home).unwrap();
        config
    }

    #[tokio::test(start_paused = true)]
    async fn a_move_thats_refused_leaves_the_one_going_on_alone() {
        let first = Turn::to_move("atlas").unwrap();
        for _ in 0..2 {
            let refused = Turn::to_move("atlas").err().unwrap();
            assert!(refused.to_string().contains("busy with another move"));
        }
        let mut update = std::pin::pin!(Turn::to_update());
        let early = timeout(Duration::from_secs(1), &mut update).await;
        assert!(early.is_err(), "an update began during a move");
        drop(first);
        update.await;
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
                port: PORTS.start,
                from: before.clone(),
                to: None,
            }
        });
        let key = DeviceKey::generate();
        let gateway = Gateway::open(&home.0, config.device, key, "gpu").unwrap();
        std::fs::write(home.0.join("secrets.json"), "{}").unwrap();
        let settling = settle_in(&gateway, &home, before.as_ref().unwrap());
        assert!(
            timeout(Duration::from_secs(60 * 60), settling)
                .await
                .is_err()
        );
        assert_eq!(Config::load(&home).unwrap(), config);
        assert!(home.0.join("secrets.json").exists());
    }

    #[tokio::test(start_paused = true)]
    async fn a_gateway_that_stopped_halfway_still_works() {
        let home = home();
        save(&home, |device| Role::Gateway {
            listen: vec![],
            port: PORTS.start,
            from: None,
            to: Some(Box::new(paired(device, "gpu"))),
        });
        let began = Instant::now();
        let config = finish(&home, &DeviceKey::generate()).await.unwrap();
        assert!(matches!(config.role, Role::Gateway { to: None, .. }));
        let devices_without_a_gateway = began.elapsed();
        assert!(devices_without_a_gateway < Duration::from_secs(30));
    }

    #[tokio::test]
    async fn a_gateway_that_still_starts_is_waited_for_but_not_forever() {
        let start = Duration::from_millis(200);
        let key = DeviceKey::generate();
        let was_slow = async |address: &str| {
            let to = Paired {
                addresses: vec![address.to_owned()],
                ..paired(DeviceId::made_at(2), "gpu")
            };
            let mut was_slow = false;
            let is_slow = || was_slow = true;
            let answered = answers_while_it_starts(&to, &key, (Was::AWorker, start), is_slow);
            assert!(!answered.await);
            was_slow
        };
        let listens = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listens.local_addr().unwrap().to_string();
        assert!(was_slow(&address).await);
        drop(listens);
        assert!(!was_slow(&address).await, "nothing starts there");
    }

    #[test]
    fn a_gateway_that_went_back_isnt_starting() {
        let refused = |code| ClientError::Refused {
            code,
            message: String::new(),
        };
        let another = ClientError::WrongGateway {
            address: String::new(),
        };
        for was in [Was::AWorker, Was::AGateway] {
            assert!(was.is_again(&another));
            assert!(!was.is_again(&refused(ErrorCode::Moving)));
            assert!(!was.is_again(&ClientError::Lost));
        }
        assert!(Was::AGateway.is_again(&refused(ErrorCode::NotPaired)));
        assert!(!Was::AWorker.is_again(&refused(ErrorCode::NotPaired)));
    }

    #[tokio::test]
    async fn a_device_that_cant_keep_what_it_was_given_stays_a_worker() {
        let folder = meh_testing::Folder::new();
        let outpost = crate::no_agents::outpost(&folder);
        let home = outpost.home();
        let config = save(home, |device| Role::Worker {
            paired: Box::new(paired(device, "atlas")),
            hosted: None,
        });
        let to = Moved {
            gateway: config.device,
            key: DeviceKey::generate().public(),
            name: "gpu".into(),
            addresses: vec!["127.0.0.1:1".into()],
            certificate: Bytes(vec![0; 32]),
        };
        let Role::Worker { paired, hosted } = config.role.clone() else {
            unreachable!()
        };
        let take = TakeOver {
            to: Box::new(to.clone()),
            size: 1,
        };
        let refused = take_over(&outpost, take).await.unwrap_err();
        assert!(refused.starts_with("couldn't get"), "{refused}");
        assert_eq!(Config::load(home).unwrap(), config);
        assert!(outpost.worker().hold_turns(), "it lets turns begin again");

        std::fs::create_dir_all(home.0.join("gateway.db/full")).unwrap();
        let database = Carried::empty(&home.0).unwrap();
        let before = Before { paired, hosted };
        let refused = becomes_it(home, &to, 1, before, database).unwrap_err();
        assert!(refused.starts_with("couldn't keep"), "{refused}");
        assert_eq!(Config::load(home).unwrap(), config);
    }
}
