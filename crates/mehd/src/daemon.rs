use crate::{
    adapter::agents::Agents,
    agent_socket::{AgentSocket, OwnerHandler},
    cli::with_itself,
    doctor, gateway_server,
    gateway_transfer::{self, join, move_out},
    habitat::sandbox::{LocalSandboxProvider, SandboxRuntimeConfig, isolation},
    harness::on_device,
    install::{self, Installer},
    link,
    local_device::{LocalDevice, models::Retries, sandbox_host::SandboxHost},
    log_error,
    mdns_advertiser::MdnsAdvertiser,
    now_ms,
    panics::{self, keep},
    runner::{client::Runners, multi_runtime::MultiRuntime},
    search_path,
    store::Store,
    system_load,
    tools::Tools,
    worker::{Worker, had_active_work},
};
use meh_daemon_common::{
    blocking_mutex::BlockingMutex,
    config::{Config, Hosted, Role},
    home::{Home, home_folder},
    host_environment,
    internet::Internet,
    ports,
    update::{
        pass_on_each,
        rollback::{self, Trial},
    },
};
use meh_gateway::{Elsewhere, Gateway, programs, updates};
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
use tokio::{sync::watch, task::JoinSet};

type Error = Box<dyn std::error::Error + Send + Sync>;

const NETWORK: Duration = Duration::from_secs(20);
const LISTENS_WITHIN: Duration = Duration::from_secs(10);
const SIGN_INS: Duration = Duration::from_secs(10);
const SIGN_INS_BEFORE_AN_UPDATE: Duration = Duration::from_secs(60);
const LAST_ANSWERS: Duration = Duration::from_secs(1);
const ACCOUNTS: Duration = Retries::LAST;
const GLANCE: Duration = Duration::from_secs(5);
const TRY_AGAIN: Duration = Duration::from_secs(10);
const ASK_THE_SHELL_AGAIN: Duration = Duration::from_secs(60);

pub struct Daemon {
    pub local_device: LocalDevice,
    pub gateway: Option<Gateway>,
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
        let sandbox_host = Arc::<SandboxHost>::default();
        let both = Internet::usual_and_one_that_can_switch_protocols;
        let [internet, switches] = meh_telemetry::blocking(both).await?;
        let sandbox_config = SandboxRuntimeConfig {
            home: home.clone(),
            user_home: home_folder(),
            program,
            agents: installer.where_they_are(),
            isolation: isolation::platform_backend(home_folder()),
            context: sandbox_host.clone(),
            internet: switches,
        };
        let sandbox_lookup = Arc::new(BlockingMutex::new(
            store.reader()?.ok_or("threads have no file")?,
        ));
        let sandboxes = LocalSandboxProvider::new(sandbox_config, sandbox_lookup);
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
            if !goes_on && had_active_work(&summary, &store.handed(thread)?) {
                cut_off.push(thread);
            }
        }
        let _ = runtime.stop_processes(&cut_off, None).await;
        let worker = Worker::start_attached(store, agents.clone(), runtime.clone(), attached)?;
        let local_device = LocalDevice::new(
            config.device,
            home.clone(),
            home_folder(),
            worker,
            agents,
            runtime,
        )?;
        local_device.set_info(|info| info.update.is_proving = rollback::is_on_trial(&home));
        local_device.attach_servers(live_servers);
        tools.connect(local_device.clone());
        sandbox_host.connect(local_device.clone());
        installer.asks(local_device.asks_for_agents());
        local_device.installs_commands_with(installer.clone());
        runners
            .begin_all(
                store_acked,
                local_device.token_bundle(),
                Some(local_device.telemetry_config()),
            )
            .await;

        let hosts = matches!(config.role, Role::Gateway { .. });
        let (own, name) = (config.device, config.name.clone());
        let open = || {
            let elsewhere = Elsewhere::usual(internet.clone());
            Gateway::open_with(&home.0, own, key.clone(), &name, elsewhere)
        };
        let gateway = hosts.then(open).transpose()?;
        if let Some(gateway) = &gateway {
            gateway.use_credentials_of_git(|| Box::pin(search_path::first()));
            updates::has_updates(gateway, local_device.updates().clone());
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
        let listening = Arc::<watch::Sender<BTreeSet<Entrance>>>::default();
        let owner = owner(
            config.clone(),
            local_device.clone(),
            gateway.clone(),
            listening.clone(),
        );
        agent_socket.open(None, owner).await?;
        std::fs::write(home.0.join("run/mehd.pid"), std::process::id().to_string())?;

        let updates = local_device.updates().clone();
        let (looking, telling) = (updates.clone(), local_device.clone());
        meh_telemetry::blocking(move || {
            let running = looking.look_at_itself();
            telling.set_info(|info| info.update.build = running);
        });
        rollback::clean_up(&home);
        let (told, passing_on, sync_telemetry) =
            (installer.clone(), gateway.clone(), local_device.clone());
        let mut notice = updates.notice();
        let heed = move |notice: Option<Notice>| {
            let Some(notice) = notice else { return };
            sync_telemetry.sync_telemetry();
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
                let here = link::Here::joins(gateway.clone(), local_device.clone());
                listen_on(&here, &listen::entrances(listen, *port), &listening).await?;
                let itself = with_itself(&home, own, config.name.clone(), &key, *port)?;
                let itself = Client::new(itself, key.clone())?;
                tokio::spawn(updates.clone().can_be_replaced(itself));
                let telling = local_device.clone();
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
                    local_device: local_device.clone(),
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
        let its = local_device.clone();
        keep("bringing facts to threads", move || {
            its.clone().bring_facts_to_threads()
        });
        let its = local_device.clone();
        keep("noticing pushes", move || its.clone().notice_pushes());
        let its = local_device.clone();
        keep("looking for programs", move || {
            look_for_programs(its.clone())
        });
        let its = local_device.clone();
        keep("tidying up", move || its.clone().tidy());
        let (worker, proven) = (local_device.worker().clone(), updates.clone());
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
        let its = local_device.clone();
        keep("watching extensions being tried", move || {
            its.clone().follow_trials()
        });
        let its = local_device.clone();
        keep("checking what extensions can do here", move || {
            its.clone().follow_extensions()
        });
        let its = local_device.clone();
        keep("telling agents what became of their requests", move || {
            its.clone().follow_permission_outcomes()
        });
        let its = local_device.clone();
        keep("keeping which screens agents used", move || {
            its.clone().track_screen_usage()
        });
        let its = local_device.clone();
        keep(
            "keeping which commit a turn starts and ends at",
            move || its.clone().follow_checkouts(),
        );
        let its = local_device.clone();
        keep("measuring how busy this device is", move || {
            system_load::measure(its.clone())
        });
        let its = local_device.clone();
        keep("looking for what threads left running", move || {
            its.clone().monitor_leftover_processes()
        });
        let its = local_device.clone();
        keep("following threads", move || its.clone().follow());
        let its = local_device.clone();
        keep("reading what's left of limits", move || {
            its.clone().follow_limits()
        });
        let its = local_device.clone();
        keep("telling other devices", move || {
            its.clone().deliver_subthread_notifications()
        });
        let its = local_device.clone();
        keep("showing which threads wait for room", move || {
            its.clone().follow_room()
        });
        let (agents, telling) = (installer.watch(), local_device.clone());
        keep("showing which agents there are", move || {
            let (mut agents, telling) = (agents.clone(), telling.clone());
            async move {
                while agents.changed().await.is_ok() {
                    telling.show_agents();
                }
            }
        });
        tokio::spawn(local_device.clone().keeps_seeing_if_it_can_run_sandboxes());
        let its = local_device.clone();
        keep("keeping agents up to date", move || {
            keep_agents(its.clone(), installer.clone())
        });
        Ok(Self {
            local_device,
            gateway,
            runners,
        })
    }

    pub async fn updated(&self, own: &Path) -> Version {
        let updates = self.local_device.updates();
        updates.mark_local_install_ready();
        let report = |next| self.local_device.set_info(|info| info.update.next = next);
        let version = updates
            .install_when_ready(self.local_device.home(), own, report)
            .await;
        self.local_device
            .set_info(|info| info.update.is_restarting = true);
        version
    }

    pub async fn proven(&self, trial: Option<&Trial>) -> String {
        let updates = self.local_device.updates();
        let passed = async {
            updates.proven().await;
            self.local_device
                .set_info(|info| info.update.is_proving = false);
            std::future::pending().await
        };
        tokio::select! {
            did = updates.prove(trial, self.local_device.home()) => did,
            did = passed => did,
        }
    }

    pub async fn broken(&self) {
        panics::until(|| {
            let gateway = self.gateway.as_ref();
            self.local_device.is_broken() || gateway.is_some_and(Gateway::is_broken)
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
        self.local_device.set_stopping();
        self.runners.prepare_detach().await;
        self.local_device.worker().detach().await;
        self.local_device.mcp_proxy().detach().await;
        let _ = self.local_device.catalog().stop().await;
        self.runners.close_connections();
    }

    pub async fn stop(&self) {
        self.local_device.set_stopping();
        self.local_device.worker().stop().await;
        self.local_device
            .mcp_proxy()
            .stop(self.local_device.runtime_arc())
            .await;
        let _ = self.local_device.catalog().stop().await;
        let threads = self.local_device.worker().threads();
        let _ = self
            .local_device
            .runtime()
            .stop_processes(&threads, None)
            .await;
        self.runners.shutdown_all().await;
    }
}

#[derive(Clone)]
struct Linking {
    paired: Arc<Mutex<Paired>>,
    key: DeviceKey,
    local_device: LocalDevice,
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
                let saved = Config::change(self.local_device.home(), |config| {
                    if let Role::Worker { paired, .. } = &mut config.role {
                        **paired = now;
                    }
                });
                log_error("couldn't save the gateway's new addresses", saved);
            };
            let (local_device, updates) = (
                self.local_device.clone(),
                self.local_device.updates().clone(),
            );
            let moved = link::stay_linked(client, local_device, updates, found).await;
            *self.paired.lock().unwrap() =
                gateway_transfer::follow_new_gateway(self.local_device.home(), &paired, &moved);
            if let Some(old) = &self.old {
                old.redirect_to(moved);
            }
        }
    }
}

async fn look_for_programs(local_device: LocalDevice) {
    search_path::first().await;
    local_device.lay_out_commands(None);
    local_device.search_path_changed();
    local_device.show_agents();
    let mut shown = None;
    loop {
        tokio::select! {
            now = search_path::problem_other_than(shown.as_deref()) => {
                shown = now;
                local_device.set_trouble(doctor::problems().await);
                local_device.search_path_changed();
                local_device.show_agents();
            }
            () = tokio::time::sleep(ASK_THE_SHELL_AGAIN), if shown.is_some() => {
                search_path::now().await;
                local_device.search_path_changed();
            }
        }
    }
}

const DISCOVER_AGAIN: Duration = Duration::from_secs(30);

async fn keep_agents(local_device: LocalDevice, installer: Arc<Installer>) {
    let mut wait = TRY_AGAIN;
    let mut looked = None;
    let mut retries = Retries::new(Instant::now());
    loop {
        let used = local_device.used_agents();
        let signs = local_device.signs_of_sign_ins();
        installer.expect(&used);
        installer.discover_all(&used).await;
        local_device.show_agents();
        let mut installing = JoinSet::new();
        for of in used.iter().copied() {
            if installer.should_auto_install(of) {
                let installer = installer.clone();
                installing.spawn(async move { (of, installer.need(of).await) });
            }
        }
        let mut ready = true;
        for (of, done) in installing.join_all().await {
            match log_error("couldn't install an agent", done) {
                Some(_) => local_device.used_agent(of),
                None => ready = false,
            }
        }
        if let Some(state) = local_device.heard_state() {
            let mut keep = local_device.used_agents();
            keep.extend(state.agents().filter(|of| local_device.is_agent_open(*of)));
            installer
                .keep_only(
                    &keep,
                    local_device.needs_node(),
                    &local_device.runtime().using_paths(),
                )
                .await;
        }
        for of in Harness::IN_MEH
            .into_iter()
            .filter(|of| !local_device.is_agent_open(*of))
        {
            let cleaned = on_device(of).clean_settings();
            log_error("couldn't take meh out of an agent's settings", cleaned);
        }
        for of in used.iter().copied() {
            let is_automatic = !local_device.state().no_updates;
            let is_idle = || !local_device.has_a_turn(of);
            let updated = installer.update(of, is_automatic, is_idle).await;
            log_error("couldn't update an agent", updated);
        }
        let now = installer.now();
        let version = |of: &Harness| {
            (
                now.versions.get(of).map(|its| its.version.clone()),
                now.stamps.get(of).cloned(),
            )
        };
        let here: Vec<_> = now.installed.iter().map(|of| (*of, version(of))).collect();
        if looked
            .as_ref()
            .is_none_or(|(at, them, its): &(Instant, _, _)| {
                *them != here || *its != signs || at.elapsed() >= ACCOUNTS
            })
        {
            local_device.look_for_accounts().await;
            retries.tried(local_device.without_current_models(), Instant::now());
            let is_settled = local_device.signs_of_sign_ins() == signs;
            local_device.set_trouble(doctor::problems().await);
            looked = is_settled.then(|| (Instant::now(), here, signs.clone()));
        }
        let lacking = retries.due(local_device.without_current_models(), Instant::now());
        if !lacking.is_empty() {
            local_device.look_for_models_of(&lacking).await;
            retries.tried(local_device.without_current_models(), Instant::now());
        }
        let rest = if ready { ACCOUNTS } else { wait };
        let rest = if used.iter().any(|of| now.not_installing.contains(of)) {
            rest.min(DISCOVER_AGAIN)
        } else {
            rest
        };
        let rest = rest.min(retries.rest(&local_device.without_current_models(), Instant::now()));
        let rest = if looked.is_none() {
            rest.min(GLANCE)
        } else {
            rest
        };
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
                () = local_device.agents_changed() => {
                    let lacking = retries.due(local_device.without_current_models(), Instant::now());
                    if local_device.used_agents() != used || !lacking.is_empty() {
                        break;
                    }
                }
                () = tokio::time::sleep(GLANCE) => {
                    let has_come_idle =
                        |of: &Harness| installer.waits_to_change_over(*of) && !local_device.has_a_turn(*of);
                    if used.iter().any(has_come_idle) || local_device.signs_of_sign_ins() != signs || local_device.used_agents() != used {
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
    listening: &watch::Sender<BTreeSet<Entrance>>,
) -> Result<(), Error> {
    let gateway = &here.gateway;
    let mut open = listening.borrow().clone();
    let known: Vec<_> = open.iter().map(|it| it.at).collect();
    for entrance in entrances.iter().filter(|it| !known.contains(&it.at)) {
        let address = entrance.at;
        let worker = here.local_device.worker().clone();
        match gateway_server::serve(gateway.clone(), Some(worker), &[address]).await {
            Ok(_) => drop(open.insert(*entrance)),
            Err(error) if entrances.len() > 1 && !address.ip().is_loopback() => {
                tracing::warn!("exception.message" = %error, "network.local.address" = %address.ip(), "couldn't listen on a network");
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(format!("another program already uses port {}", address.port()).into());
            }
            Err(error) => return Err(format!("couldn't listen on {address}: {error}").into()),
        }
    }
    let saved = gateway.save_addresses(entrances);
    if saved.is_ok() || !known.is_empty() {
        listening.send_replace(open);
    }
    Ok(saved?)
}

fn owner(
    config: Config,
    local_device: LocalDevice,
    gateway: Option<Gateway>,
    listening: Arc<watch::Sender<BTreeSet<Entrance>>>,
) -> OwnerHandler {
    Arc::new(move |method, params: Value| {
        let (config, local_device, gateway) =
            (config.clone(), local_device.clone(), gateway.clone());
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
                "code" => {
                    let gateway = hosting()?;
                    let mut open = listening.subscribe();
                    let listens = open.wait_for(|open| !open.is_empty());
                    let listens = tokio::time::timeout(LISTENS_WITHIN, listens).await;
                    if listens.is_err() {
                        return Err("this gateway is still starting".to_owned());
                    }
                    Ok(json!(gateway.new_code()))
                }
                "status" => Ok(json!({
                    "name": config.name,
                    "device": config.device,
                    "release": VERSION,
                    "gateway": gateway.as_ref().map(|_| listen::from_afar_first(listening.borrow().clone())),
                    "belongs_to": config.belongs_to(),
                    "linked": local_device.is_linked(),
                    "refused": local_device.refused(),
                    "path": search_path::answer(),
                    "agents": local_device.info(),
                    "running": local_device.worker().all().map_err(|error| error.to_string())?
                        .values().filter(|(_, summary)| summary.now().is_running()).count(),
                })),
                "token" => {
                    let name = params["name"].as_str().unwrap_or_default();
                    let token = local_device.token(name);
                    let why = "your gateway hasn't lent this device that sign-in";
                    token.map(Value::String).ok_or_else(|| why.to_owned())
                }
                _ => Err(format!("mehd has no method called {method}")),
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_worker;
    use meh_proto::id::DeviceId;
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn an_invitation_asked_for_too_early_waits_for_the_gateways_address() {
        let folder = meh_testing::TestDir::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let local_device = test_worker::local_device(&folder);
        let config = Config::load(&Home(folder.join("home"))).unwrap();
        let listening = Arc::<watch::Sender<BTreeSet<Entrance>>>::default();
        let answers = owner(
            config,
            local_device.clone(),
            Some(gateway.clone()),
            listening.clone(),
        );
        let asks = |method: &str| answers(method.to_owned(), Value::Null);
        assert_eq!(asks("status").await.unwrap()["gateway"], json!([]));
        let gives_up = meh_testing::quickly(asks("code")).await;
        assert_eq!(gives_up, Err("this gateway is still starting".to_owned()));

        let code = tokio::spawn(asks("code"));
        meh_testing::comes_to_rest().await;
        assert!(!code.is_finished(), "it has no address yet");
        let here = link::Here::joins(gateway, local_device);
        let entrances = listen::entrances(&[Ipv4Addr::LOCALHOST.into()], 0);
        listen_on(&here, &entrances, &listening).await.unwrap();
        let code = meh_testing::soon(code).await.unwrap().unwrap();
        assert_eq!(code["addresses"], json!(["127.0.0.1:0"]));
    }

    #[tokio::test]
    async fn a_gateway_that_opened_only_some_of_its_addresses_doesnt_listen_yet() {
        let folder = meh_testing::TestDir::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let here = link::Here::joins(gateway, test_worker::local_device(&folder));
        let other_program = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let taken = other_program.local_addr().unwrap().port();
        let at = |port| listen::entrances(&[Ipv4Addr::LOCALHOST.into()], port);
        let listening = watch::Sender::default();
        let opened = listen_on(&here, &[at(0), at(taken)].concat(), &listening).await;
        assert!(
            opened
                .unwrap_err()
                .to_string()
                .contains("already uses port")
        );
        assert!(listening.borrow().is_empty());
    }
}
