use crate::{
    adapter::agents::Agents,
    agent_socket::{AgentSocket, OwnerHandler},
    blocking_mutex::BlockingMutex,
    cli::with_itself,
    config::{Config, Hosted, Role},
    doctor,
    gateway::{Elsewhere, Gateway, programs, updates},
    gateway_server,
    gateway_transfer::{self, join, move_out},
    habitat::sandbox::{Grounds, OnDevice, isolation},
    harness::on_device,
    home::{Home, home_folder},
    host_environment,
    install::{self, Installer},
    internet::Internet,
    link, log_error,
    mdns_advertiser::MdnsAdvertiser,
    now_ms,
    outpost::{Outpost, landlord::Outposts, models::Retries},
    panics::{self, keep},
    ports,
    runner::{client::Runners, multi_runtime::MultiRuntime},
    search_path,
    store::Store,
    system_load,
    tools::Tools,
    update::{
        Updater, pass_on_each,
        rollback::{self, Trial},
    },
    worker::{Worker, was_at_work},
};
use meh_link::{
    client::{Client, Paired},
    keys::DeviceKey,
    listen::{self, Entrance},
    notice::Notice,
    pairing::Code,
    release::{VERSION, Version},
};
use meh_proto::profile::Harness;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

type Error = Box<dyn std::error::Error + Send + Sync>;

const NETWORK: Duration = Duration::from_secs(20);
const SIGN_INS: Duration = Duration::from_secs(10);
const SIGN_INS_BEFORE_AN_UPDATE: Duration = Duration::from_secs(60);
const LAST_ANSWERS: Duration = Duration::from_secs(1);
const ACCOUNTS: Duration = Retries::LAST;
const GLANCE: Duration = Duration::from_secs(5);
const TRY_AGAIN: Duration = Duration::from_secs(10);
const ASK_THE_SHELL_AGAIN: Duration = Duration::from_secs(60);

pub struct Daemon {
    pub outpost: Outpost,
    pub gateway: Option<Gateway>,
    home: Home,
    updates: Updater,
    runners: Arc<MultiRuntime>,
}

impl Daemon {
    pub async fn start(home: Home) -> Result<Self, Error> {
        std::fs::create_dir_all(&home.0)?;
        home.disk_reserve().make_room();
        meh_link::reporting::resume(&home.0);
        join::finish(&home)?;
        let key = DeviceKey::load_or_create(&home.0.join("device.key"))?;
        move_out::install_received(&home)?;
        let mut config = gateway_transfer::finish_interrupted(&home, &key).await?;
        let program = std::env::current_exe()?;
        let agent_socket = AgentSocket::new(&home.0.join("run"), program.clone());
        let tools = Tools::new();
        let programs = install::programs(&home);
        let installer = programs.installer.clone();
        let threads_restored = rollback::threads_were_restored(&home);
        let mut store = Store::open(&home.0.join("threads.db"))?;
        let host = Arc::new(tools.clone());
        let on_host = Runners::new(home.clone(), program.clone(), host.clone());
        let landlord = Outposts::new();
        let both = Internet::usual_and_one_that_can_switch_protocols;
        let [internet, switches] = meh_telemetry::blocking(both).await?;
        let grounds = Grounds {
            home: home.clone(),
            person: home_folder(),
            program,
            agents: installer.where_they_are(),
            isolation: isolation::platform_backend(home_folder()),
            landlord: landlord.clone(),
            internet: switches,
        };
        let lodgers = Arc::new(BlockingMutex::new(
            store.reader()?.ok_or("threads have no file")?,
        ));
        let sandboxes = OnDevice::new(grounds, lodgers);
        let runners = MultiRuntime::new(on_host, Arc::new(sandboxes), host);
        let mut attached = runners.attach_all(threads_restored).await?;
        if threads_restored {
            rollback::clear_threads_restored(&home);
        }
        let attached_servers = std::mem::take(&mut attached.servers);
        let runtime = runners.runtime();
        let agents = Arc::new(Agents::new(
            programs,
            Arc::new(tools.clone()),
            agent_socket.clone(),
            runtime.clone(),
        ));
        store.keep_only_tool_calls(&attached.pending_calls)?;
        let threads = store.reads().all()?;
        let mut live_servers = Vec::with_capacity(attached_servers.len());
        for server in attached_servers {
            if server
                .thread
                .is_some_and(|thread| !threads.contains_key(&thread))
            {
                let _ = runtime.stop_local_server(&server.slot).await;
            } else {
                live_servers.push(server);
            }
        }
        let mut store_acked = BTreeMap::new();
        let mut cut_off = vec![];
        for (thread, (_, summary)) in threads {
            if let Ok(local) = store.local(thread)
                && let Some(run) = local.run
            {
                store_acked.insert(thread, (run.id, run.acked));
            }
            let goes_on =
                attached.sessions.contains_key(&thread) || attached.scripts.contains_key(&thread);
            if !goes_on && was_at_work(&summary, &store.handed(thread)?) {
                cut_off.push(thread);
            }
        }
        let _ = runtime.stop_processes(&cut_off, None).await;
        let worker = Worker::start_attached(store, agents.clone(), runtime.clone(), attached)?;
        let outpost = Outpost::new(
            config.device,
            home.clone(),
            home_folder(),
            worker,
            agents,
            runtime,
        )?;
        outpost.set_info(|info| info.update.is_proving = rollback::is_on_trial(&home));
        outpost.attach_servers(live_servers);
        tools.connect(outpost.clone());
        landlord.connect(outpost.clone());
        installer.asks(outpost.asks_for_agents());
        outpost.installs_commands_with(installer.clone());
        runners.begin_all(store_acked, outpost.tokens()).await;

        let hosts = matches!(config.role, Role::Gateway { .. });
        let (own, name) = (config.device, config.name.clone());
        let open = || {
            let elsewhere = Elsewhere::usual(internet.clone());
            Gateway::open_with(&home.0, own, key.clone(), &name, elsewhere)
        };
        let gateway = hosts.then(open).transpose()?;
        if let Some(gateway) = &gateway {
            updates::has_updates(gateway, outpost.updates().clone());
            if gateway.is_known_to_nobody() {
                config.hold_a_port(&home)?;
            }
        }
        if let Role::Gateway {
            from: Some(before), ..
        } = &config.role
        {
            gateway
                .iter()
                .for_each(|it| it.accept_only(before.paired.gateway));
        }
        if let (Some(_), Some(gateway)) = (&config.taken, &gateway) {
            gateway.reject_everyone();
        }
        if let Role::Worker { hosted, .. } = &config.role {
            gateway_transfer::delete_gateway_data(&home, hosted.is_some());
        }
        let listening = Arc::<Mutex<BTreeSet<Entrance>>>::default();
        let owner = owner(
            config.clone(),
            outpost.clone(),
            gateway.clone(),
            listening.clone(),
        );
        agent_socket.open(None, owner).await?;
        std::fs::write(home.0.join("run/mehd.pid"), std::process::id().to_string())?;

        let updates = outpost.updates().clone();
        let (looking, telling) = (updates.clone(), outpost.clone());
        meh_telemetry::blocking(move || {
            let running = looking.look_at_itself();
            telling.set_info(|info| info.update.build = running);
        });
        rollback::clean_up(&home);
        let (told, passing_on) = (installer.clone(), gateway.clone());
        let mut notice = updates.notice();
        let heed = move |notice: Option<Notice>| {
            let Some(notice) = notice else { return };
            told.take_at_most(notice.newest_agents.clone());
            if let Some(gateway) = &passing_on {
                updates::pass_on(gateway, notice.text);
                let most = programs::Most {
                    agents: notice.newest_agents,
                    commands: notice.newest_commands,
                };
                programs::hold_back(gateway, most);
            }
        };
        let known = notice.borrow_and_update().clone();
        heed(known);
        keep("passing on the notice", move || {
            pass_on_each(notice.clone(), heed.clone())
        });
        if let Some(gateway) = &gateway {
            let (nightly, gateway) = (updates.nightly(), gateway.clone());
            keep("following nightlies", move || {
                let (mut nightly, gateway) = (nightly.clone(), gateway.clone());
                async move {
                    while nightly.changed().await.is_ok() {
                        updates::follow_nightlies(&gateway);
                    }
                }
            });
        }
        move_out::send_cancellations(&home, &key);
        match (&config.role, &gateway) {
            (
                Role::Gateway {
                    listen, port, from, ..
                },
                Some(gateway),
            ) => {
                let here = link::Here::joins(gateway.clone(), outpost.clone());
                listen_on(&here, &listen::entrances(listen, *port), &listening).await?;
                let itself = with_itself(&home, own, config.name.clone(), &key, *port)?;
                let itself = Client::new(itself, key.clone())?;
                tokio::spawn(updates.clone().can_be_replaced(itself));
                let telling = outpost.clone();
                let say_who_can_reach_it = move |listen: &[IpAddr], own: &[Entrance]| {
                    let is_isolated = host_environment::is_wsl_network_isolated(listen, own);
                    telling.set_info(|info| {
                        info.wsl
                            .iter_mut()
                            .for_each(|it| it.is_shut_in = is_isolated);
                    });
                };
                say_who_can_reach_it(listen, &listen::entrances(listen, *port));
                let (gateway, listen, port) = (gateway.clone(), listen.clone(), *port);
                let stays = here.clone();
                keep("running the gateway's own threads", move || {
                    link::stay_here(stays.clone())
                });
                let listening_to = gateway.clone();
                let still = Arc::new(Mutex::new(Some(gateway.holds_what_cant_go_back())));
                let working = gateway.clone();
                keep("working in the background", move || working.clone().works());
                keep("dropping silent devices", move || {
                    listening_to.clone().ticks()
                });
                let (hosting, before, its_home) = (gateway.clone(), from.clone(), home.clone());
                let is_kept = updates.clone();
                let taken = config.taken.clone();
                keep("finishing a move", move || {
                    let (hosting, its_home) = (hosting.clone(), its_home.clone());
                    let (taken, before) = (taken.clone(), before.clone());
                    let (is_kept, still) = (is_kept.clone(), still.clone());
                    async move {
                        if let Some(taken) = taken {
                            move_out::confirm(&hosting, &taken).await;
                        }
                        if let Some(before) = before
                            && !gateway_transfer::confirm(&hosting, &its_home, &before).await
                        {
                            return;
                        }
                        is_kept.proven().await;
                        drop(still.lock().unwrap().take());
                    }
                });
                let looking = updates.clone();
                keep("looking for updates", move || looking.clone().look());
                let (offering, proven) = (gateway.clone(), updates.clone());
                tokio::spawn(async move {
                    proven.proven().await;
                    updates::is_proven(&offering);
                });
                let handing = gateway.clone();
                keep("handing out new versions", move || {
                    updates::hand_out(handing.clone())
                });
                keep("listening on new networks", move || {
                    let (here, listen) = (here.clone(), listen.clone());
                    let (listening, say) = (listening.clone(), say_who_can_reach_it.clone());
                    async move {
                        let mut advertiser = MdnsAdvertiser::new(here.gateway.id());
                        advertiser.update(&listen::entrances(&listen, port));
                        loop {
                            tokio::time::sleep(NETWORK).await;
                            let now = listen::entrances(&listen, port);
                            advertiser.update(&now);
                            say(&listen, &now);
                            let moved = listen_on(&here, &now, &listening).await;
                            log_error("couldn't listen on a new network", moved);
                        }
                    }
                });
            }
            (Role::Worker { paired, hosted }, _) => {
                let opened = hosted.as_ref().map(|_| open()).transpose();
                let old = log_error("couldn't point to the gateway", opened).flatten();
                if let (Some(hosted), Some(old)) = (hosted, &old) {
                    old.redirect_to(paired.moved());
                    ports::keep(&listen::addresses(&hosted.listen, hosted.port));
                    let (old, home, hosted) = (old.clone(), home.clone(), hosted.clone());
                    keep("pointing to the new gateway", move || {
                        point(old.clone(), home.clone(), hosted.clone())
                    });
                }
                Client::new((**paired).clone(), key.clone())?;
                let linking = Linking {
                    paired: Arc::new(Mutex::new((**paired).clone())),
                    key: key.clone(),
                    outpost: outpost.clone(),
                    updates: updates.clone(),
                    home: home.clone(),
                    old,
                };
                keep("staying linked to the gateway", move || {
                    linking.clone().stay()
                });
            }
            _ => {
                return Err(
                    "this device isn't set up yet. Run: meh setup gateway, or meh setup join"
                        .into(),
                );
            }
        }
        let its = outpost.clone();
        keep("bringing facts to threads", move || {
            its.clone().bring_facts_to_threads()
        });
        let its = outpost.clone();
        keep("noticing pushes", move || its.clone().notice_pushes());
        let its = outpost.clone();
        keep("looking for programs", move || {
            look_for_programs(its.clone())
        });
        let its = outpost.clone();
        keep("tidying up", move || its.clone().tidy());
        let (worker, proven) = (outpost.worker().clone(), updates.clone());
        keep("keeping output apart", move || {
            let (worker, proven) = (worker.clone(), proven.clone());
            async move {
                proven.proven().await;
                worker.keep_output_apart().await;
            }
        });
        let its_home = home.clone();
        keep("forgetting what was before updates", move || {
            rollback::delete_old_backups_daily(its_home.clone())
        });
        let its = outpost.clone();
        keep("watching extensions being tried", move || {
            its.clone().follow_trials()
        });
        let its = outpost.clone();
        keep("checking what extensions can do here", move || {
            its.clone().follow_extensions()
        });
        let its = outpost.clone();
        keep("keeping which screens agents used", move || {
            its.clone().follow_what_is_used()
        });
        let its = outpost.clone();
        keep(
            "keeping which commit a turn starts and ends at",
            move || its.clone().follow_checkouts(),
        );
        let its = outpost.clone();
        keep("measuring how busy this device is", move || {
            system_load::measure(its.clone())
        });
        let its = outpost.clone();
        keep("looking for what threads left running", move || {
            its.clone().follow_what_is_left()
        });
        let its = outpost.clone();
        keep("following threads", move || its.clone().follow());
        let its = outpost.clone();
        keep("reading what's left of limits", move || {
            its.clone().follow_limits()
        });
        let its = outpost.clone();
        keep("telling other devices", move || {
            its.clone().deliver_subthread_notifications()
        });
        let its = outpost.clone();
        keep("showing which threads wait for room", move || {
            its.clone().follow_room()
        });
        let (agents, telling) = (installer.watch(), outpost.clone());
        keep("showing which agents there are", move || {
            let (mut agents, telling) = (agents.clone(), telling.clone());
            async move {
                while agents.changed().await.is_ok() {
                    telling.show_agents();
                }
            }
        });
        tokio::spawn(outpost.clone().keeps_seeing_if_it_can_run_sandboxes());
        let its = outpost.clone();
        keep("keeping agents up to date", move || {
            keep_agents(its.clone(), installer.clone())
        });
        Ok(Self {
            outpost,
            gateway,
            home,
            updates,
            runners,
        })
    }

    pub async fn updated(&self, own: &Path) -> Version {
        let report = |next| self.outpost.set_info(|info| info.update.next = next);
        let version = self
            .updates
            .install_when_ready(&self.home, own, report)
            .await;
        self.outpost
            .set_info(|info| info.update.is_restarting = true);
        version
    }

    pub async fn proven(&self, trial: Option<&Trial>) -> String {
        self.outpost
            .set_info(|info| info.update.is_proving = trial.is_some());
        let passed = async {
            self.updates.proven().await;
            self.outpost.set_info(|info| info.update.is_proving = false);
            std::future::pending().await
        };
        tokio::select! {
            did = self.updates.prove(trial, &self.home) => did,
            did = passed => did,
        }
    }

    pub async fn broken(&self) {
        panics::until(|| {
            let gateway = self.gateway.as_ref();
            self.outpost.is_broken() || gateway.is_some_and(Gateway::is_broken)
        })
        .await;
    }

    pub async fn finishes_sign_ins(&self) {
        if let Some(gateway) = &self.gateway {
            gateway.finishes_sign_ins(SIGN_INS_BEFORE_AN_UPDATE).await;
        }
    }

    pub async fn stop_once_signed_in(&self, detach: bool) -> impl Sized + use<> {
        let sign_ins = async {
            match &self.gateway {
                Some(gateway) => Some(gateway.stops_within(SIGN_INS).await),
                None => None,
            }
        };
        let end = async {
            match detach {
                true => self.detach().await,
                false => self.stop().await,
            }
        };
        tokio::join!(sign_ins, end).0
    }

    pub async fn finishes_answers(&self) {
        if let Some(gateway) = &self.gateway {
            gateway.finishes_answers(LAST_ANSWERS).await;
        }
    }

    pub async fn detach(&self) {
        self.runners.prepare_detach().await;
        self.outpost.worker().detach().await;
        self.outpost.mcp_proxy().detach().await;
        let _ = self.outpost.catalog().stop().await;
        self.runners.close_connections();
    }

    pub async fn stop(&self) {
        self.outpost.worker().stop().await;
        self.outpost
            .mcp_proxy()
            .stop(self.outpost.runtime_arc())
            .await;
        let _ = self.outpost.catalog().stop().await;
        let threads = self.outpost.worker().threads();
        let _ = self.outpost.runtime().stop_processes(&threads, None).await;
        self.runners.shutdown_all().await;
    }
}

#[derive(Clone)]
struct Linking {
    paired: Arc<Mutex<Paired>>,
    key: DeviceKey,
    outpost: Outpost,
    updates: Updater,
    home: Home,
    old: Option<Gateway>,
}

impl Linking {
    async fn stay(self) {
        loop {
            let paired = self.paired.lock().unwrap().clone();
            let client = Client::new(paired.clone(), self.key.clone());
            let Some(client) = log_error("couldn't use the gateway", client) else {
                return;
            };
            let found = |addresses| {
                let now = Paired {
                    addresses,
                    ..paired.clone()
                };
                if let Some(old) = &self.old {
                    old.redirect_to(now.moved());
                }
                let saved = Config::change(&self.home, |config| {
                    if let Role::Worker { paired, .. } = &mut config.role {
                        **paired = now;
                    }
                });
                log_error("couldn't save the gateway's new addresses", saved);
            };
            let (outpost, updates) = (self.outpost.clone(), self.updates.clone());
            let moved = link::stay_linked(client, outpost, updates, found).await;
            *self.paired.lock().unwrap() =
                gateway_transfer::follow_new_gateway(&self.home, &paired, &moved);
            if let Some(old) = &self.old {
                old.redirect_to(moved);
            }
        }
    }
}

async fn look_for_programs(outpost: Outpost) {
    search_path::first().await;
    outpost.lay_out_commands(None);
    outpost.show_agents();
    let mut shown = None;
    loop {
        tokio::select! {
            now = search_path::problem_other_than(shown.as_deref()) => {
                shown = now;
                outpost.set_trouble(doctor::problems().await);
            }
            () = tokio::time::sleep(ASK_THE_SHELL_AGAIN), if shown.is_some() => {
                search_path::now().await;
            }
        }
    }
}

async fn keep_agents(outpost: Outpost, installer: Arc<Installer>) {
    let mut wait = TRY_AGAIN;
    let mut looked = None;
    let mut retries = Retries::new(Instant::now());
    loop {
        let used = outpost.used_agents();
        let signs = outpost.signs_of_sign_ins();
        installer.expect(&used);
        outpost.show_agents();
        let mut installing = JoinSet::new();
        for of in used.iter().copied() {
            let installer = installer.clone();
            installing.spawn(async move { (of, installer.need(of).await) });
        }
        let mut ready = true;
        for (of, done) in installing.join_all().await {
            match log_error("couldn't install an agent", done) {
                Some(_) => outpost.used_agent(of),
                None => ready = false,
            }
        }
        if outpost.knows_whats_used() {
            let mut keep = outpost.used_agents();
            keep.extend(
                outpost
                    .state()
                    .agents()
                    .filter(|of| outpost.is_agent_open(*of)),
            );
            installer
                .keep_only(
                    &keep,
                    outpost.needs_node(),
                    &outpost.runtime().using_paths(),
                )
                .await;
        }
        for of in Harness::IN_MEH
            .into_iter()
            .filter(|of| !outpost.is_agent_open(*of))
        {
            let cleaned = on_device(of).clean_settings();
            log_error("couldn't take meh out of an agent's settings", cleaned);
        }
        for of in used.iter().copied() {
            let is_automatic = !outpost.state().no_updates;
            let is_idle = || !outpost.has_a_turn(of);
            let updated = installer.update(of, is_automatic, is_idle).await;
            log_error("couldn't update an agent", updated);
        }
        let now = installer.now();
        let version = |of: &Harness| now.versions.get(of).map(|its| its.version.clone());
        let here: Vec<_> = now.installed.iter().map(|of| (*of, version(of))).collect();
        if looked
            .as_ref()
            .is_none_or(|(at, them, its): &(Instant, _, _)| {
                *them != here || *its != signs || at.elapsed() >= ACCOUNTS
            })
        {
            outpost.look_for_accounts().await;
            retries.tried(outpost.without_current_models(), Instant::now());
            outpost.set_trouble(doctor::problems().await);
            looked = Some((Instant::now(), here, signs.clone()));
        }
        let lacking = retries.due(outpost.without_current_models(), Instant::now());
        if !lacking.is_empty() {
            outpost.look_for_models_of(&lacking).await;
            retries.tried(outpost.without_current_models(), Instant::now());
        }
        let rest = if ready { ACCOUNTS } else { wait };
        let rest = rest.min(retries.rest(&outpost.without_current_models(), Instant::now()));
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
                () = installer.has_news() => break,
                () = outpost.agents_changed() => {
                    let lacking = retries.due(outpost.without_current_models(), Instant::now());
                    if outpost.used_agents() != used || !lacking.is_empty() {
                        break;
                    }
                }
                () = tokio::time::sleep(GLANCE) => {
                    let has_come_idle =
                        |of: &Harness| installer.waits_to_change_over(*of) && !outpost.has_a_turn(*of);
                    if used.iter().any(has_come_idle) || outpost.signs_of_sign_ins() != signs || outpost.used_agents() != used {
                        break;
                    }
                }
            }
        }
    }
}

async fn point(gateway: Gateway, home: Home, hosted: Hosted) {
    let mut listening = BTreeSet::new();
    while now_ms() < hosted.until_ms {
        for address in listen::addresses(&hosted.listen, hosted.port) {
            if !listening.contains(&address)
                && gateway_server::serve(gateway.clone(), None, &[address])
                    .await
                    .is_ok()
            {
                listening.insert(address);
            }
        }
        tokio::time::sleep(NETWORK).await;
    }
    let saved = Config::change(&home, |config| {
        if let Role::Worker { hosted, .. } = &mut config.role {
            *hosted = None;
        }
    });
    log_error("couldn't stop pointing to the new gateway", saved);
    gateway_transfer::delete_gateway_data(&home, false);
}

async fn listen_on(
    here: &link::Here,
    entrances: &[Entrance],
    listening: &Mutex<BTreeSet<Entrance>>,
) -> Result<(), Error> {
    let gateway = &here.gateway;
    let known: Vec<_> = listening.lock().unwrap().iter().map(|it| it.at).collect();
    for entrance in entrances.iter().filter(|it| !known.contains(&it.at)) {
        let address = entrance.at;
        let worker = here.outpost.worker().clone();
        match gateway_server::serve(gateway.clone(), Some(worker), &[address]).await {
            Ok(_) => drop(listening.lock().unwrap().insert(*entrance)),
            Err(error) if entrances.len() > 1 && !address.ip().is_loopback() => {
                tracing::warn!("exception.message" = %error, "network.local.address" = %address.ip(), "couldn't listen on a network");
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(format!("another program already uses port {}", address.port()).into());
            }
            Err(error) => return Err(format!("couldn't listen on {address}: {error}").into()),
        }
    }
    Ok(gateway.save_addresses(entrances)?)
}

fn owner(
    config: Config,
    outpost: Outpost,
    gateway: Option<Gateway>,
    listening: Arc<Mutex<BTreeSet<Entrance>>>,
) -> OwnerHandler {
    Arc::new(move |method, params: Value| {
        let (config, outpost, gateway) = (config.clone(), outpost.clone(), gateway.clone());
        let listening = listening.clone();
        Box::pin(async move {
            let hosting = || {
                gateway
                    .as_ref()
                    .ok_or("this device isn't a gateway".to_owned())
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
                "status" => Ok(json!({
                    "name": config.name,
                    "device": config.device,
                    "release": VERSION,
                    "gateway": gateway.as_ref().map(|_| listen::from_afar_first(listening.lock().unwrap().clone())),
                    "belongs_to": config.belongs_to(),
                    "linked": outpost.is_linked(),
                    "refused": outpost.refused(),
                    "path": search_path::answer(),
                    "agents": outpost.info(),
                    "running": outpost.worker().all().map_err(|error| error.to_string())?
                        .values().filter(|(_, summary)| summary.now().is_running()).count(),
                })),
                "token" => {
                    let name = params["name"].as_str().unwrap_or_default();
                    let token = outpost.token(name);
                    let why = "your gateway hasn't lent this device that sign-in";
                    token.map(Value::String).ok_or_else(|| why.to_owned())
                }
                _ => Err(format!("mehd has no method called {method}")),
            }
        })
    })
}
