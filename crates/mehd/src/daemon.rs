//! mehd itself: opens everything, connects it up, and runs until it's stopped.

use crate::{
    adapter::agents::Agents,
    config::{self, Config, Hosted, Role},
    desk::{Desk, Home, log_error},
    doctor,
    door::{Door, Owner},
    gateway::{Gateway, http},
    install::{self, Installer},
    link, moving, now_ms, processes, reporting,
    store::Store,
    tools::Tools,
    trial::{self, Trial},
    update::{Ready, Updates},
    worker::Worker,
};
use meh_link::{
    client::{Client, Paired},
    keys::DeviceKey,
    pairing::Code,
    shared::Op,
};
use meh_proto::profile::Harness;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// How often to notice that this computer moved to another network.
const NETWORK: Duration = Duration::from_secs(20);
const ACCOUNTS: Duration = Duration::from_secs(30 * 60);
/// The first wait after installing the agents failed. Each one after is twice as long.
const TRY_AGAIN: Duration = Duration::from_secs(10);

pub struct Daemon {
    pub desk: Desk,
    pub gateway: Option<Gateway>,
    home: Home,
    updates: Updates,
}

impl Daemon {
    /// Returns once it's ready to be connected to.
    pub async fn start(home: Home) -> Result<Self, Error> {
        std::fs::create_dir_all(&home.0)?;
        reporting::resume(&home);
        let key = DeviceKey::load_or_create(&home.0.join("device.key"))?;
        let config = moving::finish(&home, &key).await?;
        let program = std::env::current_exe()?;
        let door = Door::new(&home.0.join("run"), program);
        let tools = Tools::new();
        let programs = install::programs(&home);
        let installer = programs.installer.clone();
        let agents = Arc::new(Agents::new(programs, Arc::new(tools.clone()), door.clone()));
        let worker = Worker::start(Store::open(&home.0.join("threads.db"))?, agents.clone())?;
        let desk = Desk::new(config.device, home.clone(), worker, agents)?;
        tools.connect(desk.clone());

        let hosts = matches!(config.role, Role::Gateway { .. });
        let open = || Gateway::open(&home.0, config.device, key.clone(), &config.name);
        let gateway = hosts.then(open).transpose()?;
        if let Some(gateway) = &gateway {
            gateway.has_worker(desk.worker().clone());
        }
        if let Role::Gateway {
            from: Some(before), ..
        } = &config.role
        {
            gateway.iter().for_each(|it| it.only(before.paired.gateway));
        }
        if let Role::Worker { hosted, .. } = &config.role {
            // From a move that was cut off.
            moving::forget(&home, hosted.is_some());
        }
        let listening = Arc::<Mutex<BTreeSet<SocketAddr>>>::default();
        // First, because it's what stops two from running at once.
        let owner = owner(
            config.clone(),
            desk.clone(),
            gateway.clone(),
            listening.clone(),
        );
        door.open(Arc::new(tools), owner).await?;
        std::fs::write(home.0.join("run/mehd.pid"), std::process::id().to_string())?;

        let updates = desk.updates().clone();
        trial::tidy(&home);
        match (&config.role, &gateway) {
            (
                Role::Gateway {
                    listen, port, from, ..
                },
                Some(gateway),
            ) => {
                listen_on(gateway, &config::addresses(listen, *port), &listening).await?;
                updates.reached_gateway();
                let (gateway, listen, port) = (gateway.clone(), listen.clone(), *port);
                tokio::spawn(link::stay_here(gateway.clone(), desk.clone()));
                tokio::spawn(http::drop_silent(gateway.clone()));
                let (hosting, before, its_home) = (gateway.clone(), from.clone(), home.clone());
                tokio::spawn(async move {
                    // Until then the one before it may still need them as they are.
                    if let Some(before) = before
                        && !moving::settle_in(&hosting, &its_home, &before).await
                    {
                        return;
                    }
                    http::renew_sign_ins(hosting).await;
                });
                tokio::spawn(updates.clone().look());
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(NETWORK).await;
                        let now = config::addresses(&listen, port);
                        let moved = listen_on(&gateway, &now, &listening).await;
                        log_error("couldn't listen on a new network", moved);
                    }
                });
            }
            (Role::Worker { paired, hosted }, _) => {
                // It was the gateway, and tells devices that were away which one is now.
                let opened = hosted.as_ref().map(|_| open()).transpose();
                let old = log_error("couldn't point to the gateway", opened).flatten();
                if let (Some(hosted), Some(old)) = (hosted, &old) {
                    old.point_to(paired.moved());
                    tokio::spawn(point(old.clone(), home.clone(), hosted.clone()));
                }
                let mut paired = (**paired).clone();
                let mut client = Client::new(paired.clone(), key.clone())?;
                let (desk, updates, its_home) = (desk.clone(), updates.clone(), home.clone());
                tokio::spawn(async move {
                    loop {
                        let found = |addresses| {
                            let now = Paired {
                                addresses,
                                ..paired.clone()
                            };
                            if let Some(old) = &old {
                                old.point_to(now.moved());
                            }
                            let saved = Config::load(&its_home).and_then(|mut config| {
                                if let Role::Worker { paired, .. } = &mut config.role {
                                    **paired = now;
                                }
                                config.save(&its_home)
                            });
                            log_error("couldn't save the gateway's new addresses", saved);
                        };
                        let linked =
                            link::stay_linked(client, desk.clone(), updates.clone(), found);
                        let moved = linked.await;
                        paired = moving::follow(&its_home, &paired, &moved);
                        if let Some(old) = &old {
                            old.point_to(moved);
                        }
                        let next = Client::new(paired.clone(), key.clone());
                        let Some(next) = log_error("couldn't use the new gateway", next) else {
                            return;
                        };
                        client = next;
                    }
                });
            }
            _ => {
                return Err(
                    "this computer isn't set up yet. Run: meh setup gateway, or meh setup join"
                        .into(),
                );
            }
        }
        tokio::spawn(desk.clone().watch_prs());
        tokio::spawn(desk.clone().watch_waits());
        tokio::spawn(desk.clone().tidy());
        tokio::spawn(desk.clone().follow());
        if let Some(installer) = installer {
            let mut agents = installer.watch();
            let telling = desk.clone();
            tokio::spawn(async move {
                while agents.changed().await.is_ok() {
                    telling.show_agents();
                }
            });
            tokio::spawn(keep_agents(desk.clone(), installer));
        }
        Ok(Self {
            desk,
            gateway,
            home,
            updates,
        })
    }

    /// Returns when there's a new version to start as, and no turn it would cut off.
    pub async fn updated(&self) -> Ready {
        self.updates.ready(&self.home, &self.desk).await
    }

    pub async fn proven(&self, trial: Option<&Trial>) -> String {
        self.updates.prove(trial, &self.home).await
    }

    /// Stop what threads are running. They pick up where they left off next time.
    pub async fn stop(self) {
        self.desk.worker().stop().await;
        let threads = self
            .desk
            .worker()
            .all()
            .map(|all| all.into_keys().collect::<Vec<_>>());
        let threads = threads.unwrap_or_default();
        let _ = tokio::task::spawn_blocking(move || processes::stop_all(&threads)).await;
    }
}

/// Have the agents that are used here, no others, and know who's signed in to them.
async fn keep_agents(desk: Desk, installer: Arc<Installer>) {
    let mut wait = TRY_AGAIN;
    let mut looked = None;
    loop {
        let used = desk.used_agents();
        installer.expect(&used);
        desk.show_agents();
        let mut installing = JoinSet::new();
        for of in used.iter().copied() {
            let installer = installer.clone();
            installing.spawn(async move { (of, installer.need(of).await) });
        }
        let mut ready = true;
        for (of, done) in installing.join_all().await {
            match log_error("couldn't install an agent", done) {
                Some(()) => desk.used_agent(of),
                None => ready = false,
            }
        }
        let mut keep = desk.used_agents();
        keep.extend(Harness::ALL.into_iter().filter(|of| desk.is_working(*of)));
        installer.keep_only(&keep).await;
        // The list of agents changes far more often than who's signed in to them.
        let here = installer.now().installed;
        if looked
            .as_ref()
            .is_none_or(|(at, them): &(Instant, _)| *them != here || at.elapsed() >= ACCOUNTS)
        {
            desk.look_for_accounts().await;
            desk.set_trouble(doctor::problems().await);
            looked = Some((Instant::now(), here));
        }
        // Usually it's the network, and nothing runs here until it works.
        let rest = if ready { ACCOUNTS } else { wait };
        wait = if ready {
            TRY_AGAIN
        } else {
            ACCOUNTS.min(wait * 2)
        };
        let sleep = tokio::time::sleep(rest);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                () = &mut sleep => break,
                () = desk.agents_changed() => if desk.used_agents() != used { break },
            }
        }
    }
}

/// Listen where this computer's gateway was, for as long as `hosted` says.
async fn point(gateway: Gateway, home: Home, hosted: Hosted) {
    let mut listening = BTreeSet::new();
    while now_ms() < hosted.until_ms {
        for address in config::addresses(&hosted.listen, hosted.port) {
            if !listening.contains(&address)
                && http::serve(gateway.clone(), &[address]).await.is_ok()
            {
                listening.insert(address);
            }
        }
        tokio::time::sleep(NETWORK).await;
    }
    let saved = Config::load(&home).and_then(|mut config| {
        if let Role::Worker { hosted, .. } = &mut config.role {
            *hosted = None;
        }
        config.save(&home)
    });
    log_error("couldn't stop pointing to the new gateway", saved);
    moving::forget(&home, false);
}

/// Start listening on addresses that are new, and tell apps where to find this
/// gateway.
async fn listen_on(
    gateway: &Gateway,
    addresses: &[SocketAddr],
    listening: &Mutex<BTreeSet<SocketAddr>>,
) -> Result<(), Error> {
    let known = listening.lock().unwrap().clone();
    let new: Vec<_> = addresses
        .iter()
        .filter(|a| !known.contains(a))
        .copied()
        .collect();
    for address in &new {
        match http::serve(gateway.clone(), &[*address]).await {
            Ok(_) => drop(listening.lock().unwrap().insert(*address)),
            // One bad network mustn't take the others down.
            Err(error) if addresses.len() > 1 && !address.ip().is_loopback() => {
                tracing::warn!("exception.message" = %error, "network.local.address" = %address.ip(), "couldn't listen on a network");
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(format!("another program already uses port {}", address.port()).into());
            }
            Err(error) => return Err(format!("couldn't listen on {address}: {error}").into()),
        }
    }
    let reachable = moving::reachable(addresses);
    let state = gateway.index().state;
    let own = state
        .devices
        .get(&gateway.id())
        .and_then(|device| device.gateway.as_ref());
    if own.is_none_or(|own| own.addresses != reachable) {
        let certificate = meh_link::pairing::Bytes(gateway.certificate().fingerprint().to_vec());
        let gateway_id = gateway.id();
        gateway.set(Op::Gateway {
            id: gateway_id,
            addresses: reachable,
            certificate,
        })?;
    }
    Ok(())
}

/// What `meh` can ask when it's the person at a prompt, not an agent.
fn owner(
    config: Config,
    desk: Desk,
    gateway: Option<Gateway>,
    listening: Arc<Mutex<BTreeSet<SocketAddr>>>,
) -> Owner {
    Arc::new(move |method, params: Value| {
        let (config, desk, gateway) = (config.clone(), desk.clone(), gateway.clone());
        let listening = listening.clone();
        Box::pin(async move {
            let hosting = || {
                gateway
                    .as_ref()
                    .ok_or("this computer isn't a gateway".to_owned())
            };
            match method.as_str() {
                "offer" => {
                    let code: Code = params["code"]
                        .as_str()
                        .unwrap_or_default()
                        .parse()
                        .map_err(|error: meh_link::pairing::PairError| error.to_string())?;
                    hosting()?.offer(code);
                    Ok(Value::Null)
                }
                "code" => Ok(json!(hosting()?.new_code())),
                "audit" => {
                    let gateway = hosting()?;
                    let limit = params["limit"]
                        .as_u64()
                        .and_then(|limit| limit.try_into().ok())
                        .unwrap_or(50);
                    let audited = gateway.audited(limit).map_err(|error| error.to_string())?;
                    let devices = gateway.index().state.devices;
                    let name = |id: &str| {
                        id.parse()
                            .ok()
                            .and_then(|id| devices.get(&id))
                            .map(|it| it.name.clone())
                    };
                    Ok(audited.iter().map(|it| json!({"at_ms": it.at_ms, "device": name(&it.device), "id": it.device, "what": it.what})).collect())
                }
                "status" => Ok(json!({
                    "name": config.name,
                    "device": config.device,
                    "release": env!("CARGO_PKG_VERSION"),
                    "gateway": gateway.as_ref().map(|_| listening.lock().unwrap().clone()),
                    "belongs_to": config.belongs_to(),
                    "linked": desk.is_linked(),
                    "agents": desk.info(),
                    "running": desk.worker().all().map_err(|error| error.to_string())?
                        .values().filter(|(_, summary)| summary.running).count(),
                })),
                "accounts" => Ok(json!(desk.look_for_accounts().await)),
                "token" => {
                    let name = params["name"].as_str().unwrap_or_default();
                    let token = desk.chatgpt_token(name);
                    let why = "your gateway hasn't lent this computer a ChatGPT sign-in";
                    token.map(Value::String).ok_or_else(|| why.to_owned())
                }
                _ => Err(format!("mehd has no method called {method}")),
            }
        })
    })
}
