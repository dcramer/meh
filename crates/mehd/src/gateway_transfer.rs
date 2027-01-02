pub(crate) mod join;
pub mod move_out;
mod reachability;
mod requests;

pub use requests::routes;

use crate::{gateway_client::GatewayClient, log_error, worker::Worker};
use meh_daemon_common::{
    config::{self, Before, Config, Role},
    database_copy::DatabaseCopy,
    disk_reserve::describe_write_error,
    formatting::error_string,
    home::Home,
    operation_lock::{OperationLock, mark_restarting},
    ports::{self, PORTS},
    private::{self, remove_or_report},
    update::{self, rollback},
};
use meh_gateway::{Gateway, GatewayError, GatewayStorage, delete_unfinished_copies, empty_secrets};
use meh_link::{
    api::{
        ErrorCode, Index, Moved, devices::GetIndex, gateway_migration::BlockingThread,
        gateway_rpc::TakeOver, worker_commands,
    },
    client::{Client, ClientError, Paired, can_reach},
    dev_overrides,
    keys::DeviceKey,
    listen,
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
    tls::GatewayCertificate,
};
use meh_proto::id::DeviceId;
use std::{
    io,
    net::{SocketAddr, TcpListener},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::{
    sync::Notify,
    time::{Instant, timeout},
};

const TRY_IT: Duration = Duration::from_secs(2 * 60);
const UNTIL_AGAIN: Duration = Duration::from_secs(5 * 60);
const ASK: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(15);
const STARTS_SLOWLY: u32 = 12;
const POINT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

static RESTART: Notify = Notify::const_new();

static RESERVED: Mutex<Option<ReservedPorts>> = Mutex::new(None);

struct ReservedPorts {
    until: Instant,
    sockets: Vec<TcpListener>,
}

impl ReservedPorts {
    fn keep_for(&mut self, time: Duration) {
        let until = Instant::now() + time;
        self.until = until;
        tokio::spawn(async move {
            tokio::time::sleep_until(until).await;
            RESERVED.lock().unwrap().take_if(|held| held.until <= until);
        });
    }
}

pub fn restart(own: &Path) -> io::Error {
    let held = RESERVED.lock().unwrap().take();
    let reserved = held.as_ref().map_or(&[][..], |held| &held.sockets);
    update::restart_with(own, None, reserved)
}

pub async fn restart_requested() {
    RESTART.notified().await;
}

pub(crate) fn request_restart(wait: Duration) {
    mark_restarting();
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        RESTART.notify_one();
    });
}

pub fn reserve_address(home: &Home, own: DeviceId) -> Result<Moved, String> {
    let config = Config::load(home).map_err(error_string)?;
    let key = DeviceKey::load_or_create(&home.0.join("device.key")).map_err(error_string)?;
    let certificate = GatewayCertificate::load_or_create(&home.0).map_err(error_string)?;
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
    let mut held = RESERVED.lock().unwrap();
    let held = match &mut *held {
        Some(held) => held,
        none => {
            let (_, sockets) = ports::bind_first(&[], PORTS)
                .map_err(|error| format!("couldn't listen on a port there: {error}"))?;
            let until = Instant::now();
            none.insert(ReservedPorts { until, sockets })
        }
    };
    held.keep_for(TRY_IT);
    let addresses = held.sockets.iter().map(TcpListener::local_addr);
    let addresses: Vec<_> = addresses.collect::<io::Result<_>>().map_err(error_string)?;
    Ok(there(&addresses, config.name))
}

pub async fn take_over(
    home: &Home,
    worker: &Worker,
    gateway_client: Option<GatewayClient>,
    take: TakeOver,
) -> Result<(), RpcError> {
    let _lock = OperationLock::try_transfer("this device")?;
    let TakeOver { to, size } = take;
    let config = Config::load(home).map_err(error_string)?;
    let (device, name) = (config.device, config.name.clone());
    let Role::Worker { paired, hosted } = config.role else {
        return Err("this device doesn't belong to that gateway".into());
    };
    let port = to.addresses.first().and_then(|address| {
        let (_, port) = address.rsplit_once(':')?;
        port.parse().ok()
    });
    let port = port.ok_or("it didn't say which port to use")?;
    check_not_on_trial(home)?;
    if !worker.hold_turns() {
        let threads = running_blockers(worker, device, &name);
        let why = "a thread is running there. Wait for it, or stop it";
        return Err(RpcError::new(RpcErrorKind::Other, why).with_blocked_by(threads));
    }
    let held = RESERVED.lock().unwrap().take();
    let before = Before { paired, hosted };
    let becomes = async {
        let database = download_database(home, gateway_client, size).await;
        let database =
            database.map_err(|error| format!("couldn't get the gateway's data: {error}"))?;
        save_as_gateway(home, &to, port, before, database)
    };
    if let Err(error) = becomes.await {
        worker.let_turns();
        return Err(error.into());
    }
    if let Some(mut held) = held {
        held.keep_for(UNTIL_AGAIN);
        *RESERVED.lock().unwrap() = Some(held);
    }
    request_restart(Duration::from_millis(500));
    Ok(())
}

async fn download_database(
    home: &Home,
    gateway_client: Option<GatewayClient>,
    size: u64,
) -> Result<DatabaseCopy, String> {
    let gateway_client = gateway_client.ok_or("it isn't linked to that gateway")?;
    let database = gateway_client.download_database().await?;
    let received = DatabaseCopy::receive(&home.0, Some(size), database).await;
    received.map_err(|error| describe_write_error(&error))
}

fn save_as_gateway(
    home: &Home,
    to: &Moved,
    port: u16,
    before: Before,
    database: DatabaseCopy,
) -> Result<(), String> {
    check_not_on_trial(home)?;
    let hosted = before.hosted.clone();
    let was_gateway = hosted.is_some();
    let role = Role::Gateway {
        listen: hosted.map(|its| its.listen).unwrap_or_default(),
        port,
        from: Some(before),
        to: None,
    };
    let keep = || {
        remove_or_report(&home.0.join("gateway.db-wal"));
        remove_or_report(&home.0.join("gateway.db-shm"));
        database.move_to(&home.0.join("gateway.db"))?;
        Config::change(home, |config| {
            config.name.clone_from(&to.name);
            config.role = role;
        })
    };
    keep().map_err(|error| {
        delete_gateway_data(home, was_gateway);
        format!("couldn't keep the gateway's data: {error}")
    })
}

pub(crate) fn save_error(error: io::Error) -> GatewayError {
    let why = describe_write_error(&error);
    refusal(format!("couldn't keep the gateway's data: {why}"))
}

pub(crate) fn check_not_on_trial(home: &Home) -> Result<(), String> {
    match rollback::is_on_trial(home) {
        true => Err("it was just updated. Try again in a few minutes".into()),
        false => Ok(()),
    }
}

async fn is_confirmed_gateway(before: &Paired, own: DeviceId, key: &DeviceKey) -> bool {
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

async fn wait_until_linked(gateway: &Gateway, before: DeviceId) {
    while !gateway.is_linked(before) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub async fn confirm(gateway: &Gateway, home: &Home, before: &Before) -> bool {
    let is_it = tokio::select! {
        is_it = is_confirmed_gateway(&before.paired, gateway.id(), gateway.key()) => is_it,
        () = wait_until_linked(gateway, before.paired.gateway) => true,
    };
    if !is_it {
        tracing::warn!("the gateway before this one carries on instead");
        restore_previous(home, before);
        request_restart(Duration::ZERO);
        return false;
    }
    gateway.unfreeze();
    tracing::info!("this device is the gateway now");
    rollback::delete_gateway_backups_after_trial(home);
    let saved = Config::change(home, |config| {
        if let Role::Gateway { from, .. } = &mut config.role {
            *from = None;
        }
    });
    log_error("couldn't save that this is the gateway", saved);
    let noted = gateway.clear_other_gateways();
    log_error("couldn't note who the gateway is", noted);
    true
}

pub async fn roll_back(home: &Home) -> bool {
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
    !is_confirmed_gateway(&before.paired, own, &key).await && restore_previous(home, &before)
}

fn restore_previous(home: &Home, before: &Before) -> bool {
    let saved = Config::change(home, |config| {
        config.role = Role::Worker {
            paired: before.paired.clone(),
            hosted: before.hosted.clone(),
        };
    });
    let saved = log_error("couldn't save who the gateway is", saved).is_some();
    if saved {
        rollback::delete_gateway_backups(home);
        delete_gateway_data(home, before.hosted.is_some());
    }
    saved
}

pub(crate) fn refusal(why: String) -> GatewayError {
    GatewayError::Worker(why.into())
}

pub(crate) fn blocked(why: String, blocked_by: Vec<BlockingThread>) -> GatewayError {
    GatewayError::Worker(RpcError::new(RpcErrorKind::Other, why).with_blocked_by(blocked_by))
}

pub(crate) fn running_blockers(
    worker: &Worker,
    device: DeviceId,
    device_name: &str,
) -> Vec<BlockingThread> {
    worker
        .running_threads()
        .into_iter()
        .map(|(thread, title)| BlockingThread {
            thread,
            title,
            device,
            device_name: device_name.to_owned(),
        })
        .collect()
}

fn pause(
    gateway: &Gateway,
    worker: Option<&Worker>,
    own: &str,
    goes_to: &str,
) -> Result<OperationLock, GatewayError> {
    let lock = OperationLock::try_transfer(own).map_err(refusal)?;
    gateway.freeze(goes_to)?;
    if worker.is_none_or(Worker::hold_turns) {
        return Ok(lock);
    }
    gateway.unfreeze();
    let threads = worker
        .map(|worker| running_blockers(worker, gateway.id(), own))
        .unwrap_or_default();
    Err(blocked(
        format!("{own} is running a thread. Wait for it to finish, or stop it"),
        threads,
    ))
}

fn resume(gateway: &Gateway, worker: Option<&Worker>) {
    gateway.unfreeze();
    if let Some(worker) = worker {
        worker.let_turns();
    }
}

pub(crate) fn abort(gateway: &Gateway, worker: Option<&Worker>, home: &Home) {
    log_error(
        "couldn't save that this is still the gateway",
        Config::clear_transfer_target(home),
    );
    resume(gateway, worker);
}

pub async fn check(
    gateway: &Gateway,
    device: DeviceId,
    to: DeviceId,
) -> Result<(String, Moved), GatewayError> {
    let (own, name) = gateway.check_transfer_to(device, to)?;
    let command = worker_commands::CouldHost {};
    let mut new = gateway.ask_worker(device, to, command, ASK).await?;
    if new.gateway != to {
        return Err(refusal(format!("{name} didn't identify itself")));
    }
    new.name = name;
    Ok((own, new))
}

pub async fn transfer(
    gateway: Gateway,
    worker: Option<Worker>,
    device: DeviceId,
    to: DeviceId,
) -> Result<Moved, GatewayError> {
    let (own, new) = check(&gateway, device, to).await?;
    let name = new.name.clone();
    reachability::check_all_devices(&gateway, device, &own, &new).await?;
    let _still = gateway.pause_work().await?;
    let _lock = pause(&gateway, worker.as_ref(), &own, &name)?;
    let home = Home(gateway.folder().to_owned());
    let result = async {
        gateway.audit_transfer(device, &name);
        let database = gateway.copy_database()?;
        let paired = new.paired(gateway.id());
        save_target(&home, &own, &paired, |_| ())?;
        gateway.send_database(to, new.clone(), database).await?;
        wait_for_start(&gateway, &own, &paired, PreviousRole::Worker).await?;
        save_as_worker(&home, paired, Some(&gateway))?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        abort(&gateway, worker.as_ref(), &home);
        return Err(error);
    }
    redirect_devices(&gateway, &new).await;
    Ok(new)
}

pub(crate) async fn redirect_devices(gateway: &Gateway, new: &Moved) {
    gateway.mark_transferred(new.clone());
    let paired = new.paired(gateway.id());
    let _ = timeout(ASK, wait_for_address_removal(&paired, gateway.key())).await;
    gateway.redirect_to(new.clone());
    request_restart(Duration::from_secs(2));
}

pub async fn finish_interrupted(home: &Home, key: &DeviceKey) -> io::Result<Config> {
    let config = Config::load(home)?;
    let Role::Gateway { to: Some(to), .. } = &config.role else {
        return Ok(config);
    };
    let was_a_gateway = config.calls_off.iter().any(|it| it.gateway == to.gateway);
    let was = if was_a_gateway {
        PreviousRole::Gateway
    } else {
        PreviousRole::Worker
    };
    if wait_for_answer(to, key, (was, start_timeout()), || ()).await {
        save_as_worker(home, (**to).clone(), None)?;
    } else {
        Config::clear_transfer_target(home)?;
    }
    Config::load(home)
}

fn save_target(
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
        false => Err(refusal(format!("{own} isn't set up as a gateway"))),
    }
}

pub(crate) fn save_as_worker(
    home: &Home,
    paired: Paired,
    gateway: Option<&Gateway>,
) -> io::Result<()> {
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
    if let Some(gateway) = gateway {
        gateway.close_extension_cache();
    }
    rollback::delete_gateway_backups(home);
    delete_secrets(home);
    GatewayStorage::new(&home.0).delete_owned_dirs();
    Ok(())
}

fn delete_secrets(home: &Home) -> bool {
    remove_or_report(&home.0.join("secrets.json"));
    delete_unfinished_copies(home);
    let emptied = empty_secrets(&home.0.join("gateway.db"));
    let emptied = log_error(
        "couldn't delete the gateway's keys from its database",
        emptied,
    );
    emptied.unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviousRole {
    Worker,
    Gateway,
}

impl PreviousRole {
    fn is_running_again(self, answer: &ClientError) -> bool {
        match answer {
            ClientError::WrongGateway { .. } => true,
            ClientError::Refused { code, .. } => {
                self == Self::Gateway && *code == ErrorCode::NotPaired
            }
            _ => false,
        }
    }
}

pub(crate) async fn wait_for_start(
    gateway: &Gateway,
    own: &str,
    to: &Paired,
    was: PreviousRole,
) -> Result<(), GatewayError> {
    let name = &to.gateway_name;
    let cancelled = gateway.begin_start_wait();
    let is_slow = || gateway.report_slow_start(to.gateway, name);
    let started = tokio::select! {
        _ = cancelled => false,
        started = wait_for_answer(to, gateway.key(), (was, start_timeout()), is_slow) => started,
    };
    if !gateway.end_start_wait() {
        return Err(refusal(format!(
            "the move was canceled, so {own} is still the gateway"
        )));
    }
    match started {
        true => Ok(()),
        false => Err(refusal(format!(
            "{name} didn't start as the gateway, so {own} still is"
        ))),
    }
}

fn start_timeout() -> Duration {
    dev_overrides::wait_for_start().unwrap_or(START)
}

async fn wait_for_answer(
    to: &Paired,
    key: &DeviceKey,
    (was, start): (PreviousRole, Duration),
    is_slow: impl FnOnce(),
) -> bool {
    let Ok(client) = Client::new(to.clone(), key.clone()) else {
        return false;
    };
    let is_as_before = AtomicBool::new(false);
    let answers = async {
        while let Err(error) = client.ask(GetIndex::OURS).await {
            is_as_before.store(was.is_running_again(&error), Relaxed);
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

async fn wait_for_address_removal(to: &Paired, key: &DeviceKey) {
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

pub fn follow_new_gateway(home: &Home, now: &Paired, to: &Moved) -> Paired {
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

pub fn leave_gateway(config: &mut Config, home: &Home) -> io::Result<()> {
    config.role = Role::Undecided;
    config.taken = None;
    config.calls_off.clear();
    config.save(home)?;
    delete_gateway_data(home, false);
    Ok(())
}

pub fn delete_gateway_data(home: &Home, points: bool) {
    let is_empty = delete_secrets(home);
    GatewayStorage::new(&home.0).delete_owned_dirs();
    rollback::delete_gateway_backups_with_secrets(home);
    if !points || !is_empty {
        let database = home.0.join(GatewayStorage::DATABASE);
        private::beside(&database).for_each(|file| remove_or_report(&file));
        remove_or_report(&database);
    }
    if !points {
        rollback::delete_gateway_backups(home);
    }
}

#[cfg(test)]
mod tests {
    mod transfer;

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

    fn home() -> meh_testing::Scoped<Home> {
        meh_testing::TestDir::new().holds(Home)
    }

    fn save(home: &Home, role: impl FnOnce(DeviceId) -> Role) -> Config {
        let mut config = Config::load(home).unwrap();
        config.role = role(config.device);
        config.save(home).unwrap();
        config
    }

    #[tokio::test]
    async fn pausing_names_the_running_threads() {
        use crate::{
            simulation::FakeAgentRuntime,
            store::Store,
            worker::{NewThread, Worker},
        };
        use meh_link::api::gateway_migration::BlockingThread;
        use meh_proto::{
            content::Block,
            event::ModelChoice,
            id::{ProfileId, ProjectId, ThreadId},
        };
        use std::sync::Arc;

        let dir = meh_testing::TestDir::new();
        let repo = dir.repository("repo");
        let root = dir.to_path_buf();
        let runtime = Arc::new(FakeAgentRuntime::led());
        let worker = Worker::start(Store::in_memory().unwrap(), runtime.clone(), runtime).unwrap();
        let thread = ThreadId::made_at(7);
        let new = NewThread {
            id: thread,
            title: Some("Fix race".into()),
            target: ProjectId::made_at(1).into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo,
            is_chat: false,
            opens: None,
            root,
            from: "HEAD".into(),
            sandbox: None,
            parent: None,
            sender: None,
            artifact: None,
            message: None,
            content: vec![Block::text("Fix the race")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: None,
        };
        worker.create(new).await.unwrap();
        meh_testing::until(
            async || {
                worker
                    .summary(thread)
                    .is_ok_and(|its| its.now().is_running())
            },
            |running| *running,
        )
        .await;
        let device = DeviceId::made_at(2);
        let expected = vec![BlockingThread {
            thread,
            title: "Fix race".into(),
            device,
            device_name: "studio".into(),
        }];
        assert_eq!(running_blockers(&worker, device, "studio"), expected);
        let own = DeviceId::made_at(1);
        let gateway = Gateway::open(dir.as_ref(), own, DeviceKey::generate(), "atlas").unwrap();
        let refused = match pause(&gateway, Some(&worker), "atlas", "studio") {
            Err(error) => error,
            Ok(_) => panic!("a running thread should block the move"),
        };
        assert_eq!(
            refused.blocked_by(),
            [BlockingThread {
                device: own,
                device_name: "atlas".into(),
                ..expected[0].clone()
            }]
        );
        assert_eq!(
            refused.to_string(),
            "atlas is running a thread. Wait for it to finish, or stop it"
        );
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
        let settling = confirm(&gateway, &home, before.as_ref().unwrap());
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
        let config = finish_interrupted(&home, &DeviceKey::generate())
            .await
            .unwrap();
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
            let answered = wait_for_answer(&to, &key, (PreviousRole::Worker, start), is_slow);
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
        for was in [PreviousRole::Worker, PreviousRole::Gateway] {
            assert!(was.is_running_again(&another));
            assert!(!was.is_running_again(&refused(ErrorCode::Moving)));
            assert!(!was.is_running_again(&ClientError::Lost));
        }
        assert!(PreviousRole::Gateway.is_running_again(&refused(ErrorCode::NotPaired)));
        assert!(!PreviousRole::Worker.is_running_again(&refused(ErrorCode::NotPaired)));
    }

    #[tokio::test]
    async fn a_device_that_cant_keep_what_it_was_given_stays_a_worker() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let home = local_device.home();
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
        let refused = take_over(
            home,
            local_device.worker(),
            local_device.gateway_client(),
            take,
        )
        .await
        .unwrap_err();
        assert!(refused.to_string().starts_with("couldn't get"), "{refused}");
        assert_eq!(Config::load(home).unwrap(), config);
        assert!(
            local_device.worker().hold_turns(),
            "it lets turns begin again"
        );

        std::fs::create_dir_all(home.0.join("gateway.db/full")).unwrap();
        let database = DatabaseCopy::empty(&home.0).unwrap();
        let before = Before { paired, hosted };
        let refused = save_as_gateway(home, &to, 1, before, database).unwrap_err();
        assert!(refused.starts_with("couldn't keep"), "{refused}");
        assert_eq!(Config::load(home).unwrap(), config);
    }

    #[test]
    fn demotion_and_gateway_cleanup_delete_extension_cache() {
        let home = home();
        let config = save(&home, |_| Role::Gateway {
            listen: vec![],
            port: PORTS.start,
            from: None,
            to: None,
        });
        let key = DeviceKey::generate();
        let gateway = Gateway::open(&home.0, config.device, key, "gw").unwrap();
        let cache_file = home.0.join("extension-cache.db");
        let legacy_dir = home.0.join("extension-dbs");
        let cache = gateway.extension_cache();
        let ext: meh_proto::extension::ExtensionId = "own:open-cache".parse().unwrap();
        let ns = meh_gateway::namespace_for(ext, "inst", "gen");
        cache.sync_live([ns.clone()].into(), true);
        let mut budget = meh_extensions::CacheBudget::default();
        cache
            .run(
                &ns,
                &meh_extensions::CacheAsk::CacheSet {
                    key: "item".to_owned(),
                    value: serde_json::json!(1),
                    ttl_ms: None,
                },
                &mut budget,
            )
            .unwrap();
        assert!(cache_file.exists());

        let bad_home = Home(home.0.join("missing-config-dir"));
        std::fs::create_dir_all(bad_home.0.join("meh.json")).unwrap();
        let failed = save_as_worker(&bad_home, paired(config.device, "other"), Some(&gateway));
        assert!(failed.is_err());
        assert!(cache_file.exists());
        let still_open = cache
            .run(
                &ns,
                &meh_extensions::CacheAsk::CacheGet {
                    key: "item".to_owned(),
                },
                &mut budget,
            )
            .unwrap();
        assert_eq!(still_open, serde_json::json!({"hit": true, "value": 1}));

        save_as_worker(&home, paired(config.device, "other"), Some(&gateway)).unwrap();
        assert!(!cache_file.exists());

        let after_close = cache.run(
            &ns,
            &meh_extensions::CacheAsk::CacheGet {
                key: "item".to_owned(),
            },
            &mut budget,
        );
        assert!(after_close.is_err());
        assert!(!cache_file.exists());

        std::fs::write(&cache_file, b"data").unwrap();
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(legacy_dir.join("def.db"), b"data").unwrap();
        delete_gateway_data(&home, true);
        assert!(!cache_file.exists());
        assert!(!legacy_dir.exists());
    }

    #[test]
    fn gateway_cleanup_deletes_all_owned_dirs_and_keeps_worker_and_redirect_files() {
        let home = home();
        let config = save(&home, |_| Role::Gateway {
            listen: vec![],
            port: PORTS.start,
            from: None,
            to: None,
        });
        let key = DeviceKey::generate();
        let gateway = Gateway::open(&home.0, config.device, key, "gw").unwrap();
        let seed_owned = || {
            for dir in GatewayStorage::OWNED_DIRS {
                let target = home.0.join(dir);
                std::fs::create_dir_all(&target).unwrap();
                std::fs::write(target.join("entry"), b"data").unwrap();
            }
        };
        let kept_files = [
            home.0.join("skills/ready/skill.md"),
            home.0.join("skills/served/archive"),
            home.0.join("repositories/repo"),
            home.0.join("threads.db"),
            home.0.join("gateway.crt"),
            home.0.join("gateway.key"),
        ];
        for file in &kept_files {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            if !file.exists() {
                std::fs::write(file, b"keep").unwrap();
            }
        }
        let assert_owned_gone = || {
            for dir in GatewayStorage::OWNED_DIRS {
                assert!(
                    !home.0.join(dir).exists(),
                    "gateway-owned dir {dir} should have been removed"
                );
            }
        };
        let assert_kept_intact = || {
            for file in &kept_files {
                assert!(file.exists(), "{} must not be deleted", file.display());
            }
        };

        seed_owned();
        save_as_worker(&home, paired(config.device, "other"), Some(&gateway)).unwrap();
        assert_owned_gone();
        assert_kept_intact();
        assert!(home.0.join(GatewayStorage::DATABASE).exists());

        seed_owned();
        delete_gateway_data(&home, true);
        assert_owned_gone();
        assert_kept_intact();
        assert!(home.0.join(GatewayStorage::DATABASE).exists());

        seed_owned();
        delete_gateway_data(&home, false);
        assert_owned_gone();
        assert_kept_intact();
        assert!(!home.0.join(GatewayStorage::DATABASE).exists());
    }
}
