use crate::{
    icons::Icons, leaving::Leaving, look, notifications::Tag, packages::Packages, setup::Pick,
    shell::At, speech::Speech, tunnel::Tunnels, updates::AppUpdates,
};
use gpui_kit::*;
use meh_client::{
    answers::{self, Answer, Answers},
    asks::{self, About, Ask},
    board::{Board, Happened, Notice, Problem},
    cache::{Cache, Shelf, pack, unpack},
    changes::Change,
    compose,
    copies::{Copies, Limits},
    crowd::Crowd,
    devices,
    link::{Asked, Link, Network, Told},
    load::Reports,
    look::Theme,
    mock::{Mock, Pacing, Scenario},
    notifications,
    outbox::{self, Outbox},
    reach::Reach,
    settings::Wanted,
    usage::{Statistics, each_day_kept},
};
use meh_desktop::{
    prefs::{Folder, Prefs},
    setup,
    updater::Updater,
    wsl,
};
use meh_link::{
    api::{
        News, ThreadCommand, Why,
        devices::GetLoad,
        members::{SettleQuestion, TurnAway},
        notifications::SayHere,
        settings::Change as Setting,
    },
    client::Paired,
    concern::Concern,
    keys::DeviceKey,
    pairing::DeviceKind,
    release::VERSION,
};
use meh_proto::id::{DeviceId, MessageId, QuestionId, ThreadId};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Deref,
    time::{Duration, Instant},
};

const USED_FOR: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Online,
    Offline(String),
    Refused(String),
    Suspended,
    TooOld,
}

pub enum HubEvent {
    Problem(Problem),
    Open(At),
    Moved(String),
    Unsent(ThreadId, Problem),
    Answered(Answer),
    NotAnswered(Answer, Problem),
}

const APPROVE: &str = "approve";
pub const NOT_MINE: &str = "not mine";
const COPIES: Limits = Limits {
    early: 200,
    bytes: 16 << 20,
    pictures: 128 << 20,
};
const INDEX_BYTES: u64 = 8 << 20;
const INDEX_KEPT_EVERY: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    NotYet,
    ItsMine,
}

pub struct MockLaunch {
    pub scenario: Scenario,
    pub pacing: Pacing,
    pub theme: Option<Theme>,
    pub size: Option<[f32; 2]>,
}

pub struct Hub {
    folder: Folder,
    mock: Option<Mock>,
    pub prefs: Prefs,
    pub key: DeviceKey,
    pub device: DeviceId,
    network: Network,
    pub board: Board,
    hearing: Option<Task<()>>,
    cache: Cache,
    kept_index: Shelf,
    keeping_index: Option<Task<()>>,
    pub copies: Copies,
    pub usage: Statistics,
    pub loads: Reports,
    pub(crate) icons: Icons,
    pub(crate) packages: Packages,
    crowd: Option<Crowd>,
    pub status: Status,
    pub tunnels: Tunnels,
    pub updates: AppUpdates,
    pub speech: Entity<Speech>,
    pub leaving: Option<Leaving>,
    pub starting: bool,
    pub start_failed: Option<String>,
    pub hosted_here: bool,
    tried: bool,
    gone_since: Option<Instant>,
    here: Option<DeviceId>,
    awake_for: BTreeSet<DeviceId>,
    answered: bool,
    following: Option<Task<()>>,
    saving: Option<Task<()>>,
    notified: BTreeMap<Tag, Vec<ThreadId>>,
    used: Option<Instant>,
    added_here: BTreeMap<DeviceId, Said>,
    announced: Vec<Ask>,
    pub approving: Option<DeviceId>,
    at_the_door: BTreeSet<DeviceId>,
    pub last_used: Option<WindowId>,
    pub answered_in: BTreeMap<QuestionId, WindowId>,
    pub on_screen: Option<ThreadId>,
    pub moves_to: Option<DeviceId>,
}

impl EventEmitter<HubEvent> for Hub {}

impl Deref for Hub {
    type Target = Board;

    fn deref(&self) -> &Board {
        &self.board
    }
}

struct Shared(Entity<Hub>);
impl Global for Shared {}

pub fn hub(cx: &App) -> Entity<Hub> {
    cx.global::<Shared>().0.clone()
}

fn ring(tag: Tag, title: String, text: &str, cx: &App) {
    tracing::info!(%tag, "showed a notification");
    cx.show_system_notification(SystemNotification {
        tag: tag.to_string().into(),
        title: title.into(),
        body: text.to_owned().into(),
        actions: vec![],
    });
}

impl Hub {
    pub fn start(cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let folder = Folder::usual();
        let mut prefs = folder.load()?;
        let key = folder.key()?;
        let device = *prefs
            .device
            .get_or_insert_with(|| DeviceId::made_at(meh_client::now_ms()));
        folder.save(&prefs)?;
        prefs.diagnostics.apply(prefs.install);
        let network = Network::start()?;
        let cache = Cache::open(&folder.0.join("cache"), VERSION)?;
        let tunnels = Tunnels::new(network.handle());
        let updates = AppUpdates::new(Updater::new(&folder));
        let speech = cx.new(|cx| Speech::new(&folder, network.handle(), cx));
        let waiting = Outbox::open(outbox::folder(&folder.0));
        let going = Answers::open(answers::file(&folder.0), meh_client::now_ms());
        let (board, mut happened) = Board::new(waiting, going);
        let hub = cx.new(|_| Self {
            folder,
            mock: None,
            prefs,
            key,
            device,
            network,
            board,
            hearing: None,
            copies: Copies::on_disk(COPIES, &cache),
            usage: Statistics::on_disk(&cache),
            loads: Reports::on_disk(&cache),
            icons: Icons::default(),
            packages: Packages::default(),
            kept_index: cache.shelf("index", INDEX_BYTES),
            keeping_index: None,
            cache,
            crowd: Crowd::pretended(),
            status: Status::Connecting,
            tunnels,
            updates,
            speech,
            leaving: None,
            starting: false,
            start_failed: None,
            gone_since: None,
            hosted_here: false,
            tried: false,
            here: None,
            awake_for: BTreeSet::new(),
            answered: false,
            following: None,
            saving: None,
            notified: BTreeMap::new(),
            used: None,
            added_here: BTreeMap::new(),
            approving: None,
            at_the_door: BTreeSet::new(),
            announced: vec![],
            last_used: None,
            answered_in: BTreeMap::new(),
            on_screen: None,
            moves_to: None,
        });
        cx.set_global(Shared(hub.clone()));
        hub.update(cx, |hub, cx| {
            hub.hearing = Some(cx.spawn(async move |hub, cx| {
                while let Some(it) = happened.recv().await {
                    if hub.update(cx, |hub, cx| hub.happened(it, cx)).is_err() {
                        return;
                    }
                }
            }));
            if let Some(paired) = hub.prefs.paired.clone() {
                hub.show_kept_index();
                hub.connect(paired, cx);
            }
            hub.keep_app_updated(cx);
            hub.keep_giving(cx);
            let wanted = hub.prefs.speech;
            hub.speech.update(cx, |speech, cx| speech.start(wanted, cx));
            hub.find_carried(cx);
        });
        Ok(hub)
    }

    pub fn start_mock(launch: MockLaunch, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let folder = Folder(std::path::PathBuf::new());
        let mock = Mock::new(launch.scenario, launch.pacing);
        let paired = mock.paired().clone();
        let key = DeviceKey::generate();
        let device = paired.device;
        let mut prefs = Prefs::default();
        prefs.device = Some(device);
        prefs.paired = Some(paired);
        prefs.theme = launch.theme;
        prefs.welcomed = true;
        if let Some([width, height]) = launch.size {
            prefs.window.bounds = Some([0., 0., width, height]);
        }
        let network = Network::start()?;
        let cache = Cache::memory();
        let tunnels = Tunnels::new(network.handle());
        let updates = AppUpdates::new(None);
        let speech = cx.new(|cx| Speech::new(&folder, network.handle(), cx));
        let (board, mut happened) = Board::new(Outbox::memory(), Answers::memory());
        let link = mock.link(network.handle());
        let mut following = link.follow();
        let hub = cx.new(|_| Self {
            folder,
            mock: Some(mock),
            prefs,
            key,
            device,
            network,
            board,
            hearing: None,
            copies: Copies::on_disk(COPIES, &cache),
            usage: Statistics::on_disk(&cache),
            loads: Reports::on_disk(&cache),
            icons: Icons::default(),
            packages: Packages::default(),
            kept_index: cache.shelf("index", INDEX_BYTES),
            keeping_index: None,
            cache,
            crowd: None,
            status: Status::Connecting,
            tunnels,
            updates,
            speech,
            leaving: None,
            starting: false,
            start_failed: None,
            gone_since: None,
            hosted_here: false,
            tried: true,
            here: None,
            awake_for: BTreeSet::new(),
            answered: true,
            following: None,
            saving: None,
            notified: BTreeMap::new(),
            used: None,
            added_here: BTreeMap::new(),
            approving: None,
            at_the_door: BTreeSet::new(),
            announced: vec![],
            last_used: None,
            answered_in: BTreeMap::new(),
            on_screen: None,
            moves_to: None,
        });
        cx.set_global(Shared(hub.clone()));
        hub.update(cx, |hub, cx| {
            hub.hearing = Some(cx.spawn(async move |hub, cx| {
                while let Some(it) = happened.recv().await {
                    if hub.update(cx, |hub, cx| hub.happened(it, cx)).is_err() {
                        return;
                    }
                }
            }));
            hub.board.connects(link);
            hub.following = Some(cx.spawn(async move |hub, cx| {
                while let Some(told) = following.news.recv().await {
                    if hub.update(cx, |hub, cx| hub.told(told, cx)).is_err() {
                        return;
                    }
                }
            }));
        });
        Ok(hub)
    }

    pub fn is_mock(&self) -> bool {
        self.mock.is_some()
    }

    pub fn enter_mock(&mut self, scenario: Scenario, cx: &mut Context<Self>) {
        let mock = Mock::new(scenario, Pacing::Interactive);
        let paired = mock.paired().clone();
        let cache = Cache::memory();
        self.mock = Some(mock.clone());
        self.following = None;
        self.saving = None;
        self.keeping_index = None;
        self.tunnels = Tunnels::new(self.network.handle());
        self.updates = AppUpdates::new(None);
        self.crowd = None;
        self.hosted_here = false;
        self.tried = true;
        self.here = None;
        self.awake_for.clear();
        self.answered = true;
        self.device = paired.device;
        self.key = DeviceKey::generate();
        let theme = self.prefs.theme;
        let window = self.prefs.window.clone();
        let mut prefs = Prefs::default();
        prefs.device = Some(self.device);
        prefs.paired = Some(paired);
        prefs.theme = theme;
        prefs.window = window;
        prefs.welcomed = true;
        self.prefs = prefs;
        self.copies = Copies::on_disk(COPIES, &cache);
        self.usage = Statistics::on_disk(&cache);
        self.loads = Reports::on_disk(&cache);
        self.kept_index = cache.shelf("index", INDEX_BYTES);
        self.cache = cache;
        self.board.swap_stores(Outbox::memory(), Answers::memory());
        let link = mock.link(self.network.handle());
        let mut following = link.follow();
        self.board.connects(link);
        self.status = Status::Connecting;
        self.following = Some(cx.spawn(async move |hub, cx| {
            while let Some(told) = following.news.recv().await {
                if hub.update(cx, |hub, cx| hub.told(told, cx)).is_err() {
                    return;
                }
            }
        }));
        cx.notify();
    }

    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.network.handle()
    }

    pub fn is_gateway_updating(&self) -> bool {
        let gateway = self.board.link.as_ref().map(|link| link.paired().gateway);
        gateway.zip(self.gone_since).is_some_and(|(id, since)| {
            meh_client::devices::is_restarting(&self.board.index, id, since.elapsed())
        })
    }

    pub fn cut_off(&self) -> Option<String> {
        let name = self.gateway_name();
        (self.status != Status::Online)
            .then(|| format!("Can't reach {name}. Your answer is still here, so try again later."))
    }

    pub fn remember(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Prefs)) {
        let was = self.prefs.clone();
        change(&mut self.prefs);
        if was == self.prefs {
            return;
        }
        self.saving = Some(cx.spawn(async move |hub, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = hub.update(cx, Self::save);
        }));
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.saving = None;
        if self.is_mock() {
            return;
        }
        if let Err(error) = self.folder.save(&self.prefs) {
            cx.emit(HubEvent::Problem(Problem {
                what: "Couldn't save this window's settings".into(),
                why: error.to_string(),
                again: None,
            }));
        }
    }

    pub fn switch(
        &mut self,
        paired: Paired,
        key: DeviceKey,
        wsl: Option<wsl::InWsl>,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let key = self.folder.keep_key(&key)?;
        if let Some(before) = self.prefs.paired.clone() {
            let address = self.board.link.as_ref().and_then(Link::address);
            let address = address.or_else(|| before.addresses.first().cloned());
            let address = address.unwrap_or_default();
            self.prefs.leave_tunnels(&before, address, paired.gateway);
        }
        (self.device, self.key) = (paired.device, key);
        self.prefs.device = Some(self.device);
        (self.prefs.wsl, self.prefs.thread) = (wsl, None);
        self.board.starts_over();
        self.forget_copies();
        self.pair(paired, cx);
        Ok(())
    }

    pub fn moved_to(&mut self, paired: Paired, wsl: Option<wsl::InWsl>, cx: &mut Context<Self>) {
        if wsl.is_some() {
            self.prefs.wsl = wsl;
        }
        self.pair(paired, cx);
    }

    fn in_wsl(&self, gateway: DeviceId) -> Option<&wsl::InWsl> {
        let wsl = self.prefs.wsl.as_ref();
        wsl.filter(|wsl| wsl.gateway == gateway)
    }

    pub fn gateway_here(&self) -> Option<Pick> {
        let gateway = self.prefs.paired.as_ref()?.gateway;
        let system = self.in_wsl(gateway).map(|wsl| wsl.system.clone());
        self.hosted_here
            .then(|| system.map_or(Pick::Here, Pick::Wsl))
    }

    pub fn pair(&mut self, paired: Paired, cx: &mut Context<Self>) {
        self.prefs.paired = Some(paired.clone());
        self.save(cx);
        self.connect(paired, cx);
    }

    fn connect(&mut self, mut paired: Paired, cx: &mut Context<Self>) {
        self.status = Status::Connecting;
        self.here = setup::worker_here();
        self.answered = false;
        self.awake_for.clear();
        let in_wsl = self.in_wsl(paired.gateway).cloned();
        let here = in_wsl.as_ref().map(wsl::InWsl::address);
        let here = here.or_else(|| setup::address_here(paired.gateway));
        (self.hosted_here, self.start_failed) = (here.is_some(), None);
        if let Some(address) = here {
            paired.addresses.retain(|known| *known != address);
            paired.addresses.insert(0, address);
        }
        let link = match Link::new(paired, self.key.clone(), self.network.handle()) {
            Ok(link) => link,
            Err(error) => {
                self.status = Status::Refused(error.to_string());
                return cx.notify();
            }
        };
        let mut following = link.follow();
        self.board.connects(link);
        self.following = Some(cx.spawn(async move |hub, cx| {
            while let Some(told) = following.news.recv().await {
                if hub.update(cx, |hub, cx| hub.told(told, cx)).is_err() {
                    return;
                }
            }
        }));
        self.keep_tunnels();
        self.bring_icons(cx);
        self.bring_packages(cx);
        if in_wsl.is_some() {
            self.start_gateway(cx);
        }
        cx.notify();
    }

    pub fn start_gateway(&mut self, cx: &mut Context<Self>) {
        self.tried = true;
        let gateway = self.board.link.as_ref().map(|link| link.paired().gateway);
        match gateway.and_then(|gateway| self.in_wsl(gateway)).cloned() {
            Some(wsl) => self.starting(cx, move || wsl::keep(&wsl.system)),
            None => self.starting(cx, setup::start_here),
        }
    }

    fn keep_wsl_awake(&mut self, cx: &mut Context<Self>) {
        if self.is_mock() {
            return;
        }
        let devices = self.board.index.state.devices.iter();
        let computers = devices.filter(|(_, device)| device.kind == DeviceKind::Computer);
        let ours: BTreeSet<_> = computers.map(|(id, _)| *id).collect();
        if !wsl::is_here() || self.awake_for == ours {
            return;
        }
        self.awake_for = ours.clone();
        let found = cx.background_spawn(async { wsl::devices() });
        cx.spawn(async move |hub, cx| {
            let found = found.await;
            let _ = hub.update(cx, |hub, cx| {
                if hub.awake_for != ours {
                    return;
                }
                let is_ours = |device| ours.contains(&device);
                let awake = wsl::worth_keeping(&hub.prefs.awake, found, is_ours);
                hub.remember(cx, |prefs| prefs.awake.clone_from(&awake));
                for wsl::Awake { device, system } in awake {
                    if hub.in_wsl(device).is_none() {
                        cx.background_spawn(async move {
                            if let Err(error) = wsl::keep_awake(&system) {
                                tracing::warn!("exception.message" = %error, "couldn't keep WSL awake");
                            }
                        })
                        .detach();
                    }
                }
            });
        })
        .detach();
    }

    pub fn keep_new_one_awake(&mut self, new: wsl::Awake, cx: &mut Context<Self>) {
        let system = new.system.clone();
        self.remember(cx, |prefs| {
            prefs.awake.retain(|known| known.system != new.system);
            prefs.awake.push(new);
        });
        cx.background_spawn(async move {
            if let Err(error) = wsl::keep_awake(&system) {
                tracing::warn!("exception.message" = %error, "couldn't keep WSL awake");
            }
        })
        .detach();
    }

    pub fn reach(&self) -> Reach {
        let Some(gateway) = self.board.link.as_ref().map(|link| link.paired().gateway) else {
            return Reach::ItsNetwork;
        };
        let its_own = Reach::of(&self.board.index, gateway);
        let worker = self.board.index.workers.get(&gateway);
        let says_so = worker.is_some_and(|worker| worker.wsl.is_some());
        match self.in_wsl(gateway) {
            Some(_) if !says_so && its_own != Reach::Anywhere => Reach::OnlyItsPc,
            _ => its_own,
        }
    }

    pub fn is_shut_in(&self) -> bool {
        self.reach() == Reach::OnlyItsPc
    }

    pub fn keep_tunnels(&mut self) {
        if self.is_mock() {
            return;
        }
        self.tunnels.keep(&self.prefs, self.board.link.as_ref());
    }

    fn told(&mut self, told: Told, cx: &mut Context<Self>) {
        if !matches!(told, Told::News(_)) {
            self.board.is_cut_off();
        }
        match told {
            Told::News(News::Alert {
                thread,
                why,
                text,
                threads,
            }) => match threads.len() {
                0 | 1 => self.alert(thread, why, &text, cx),
                _ => self.alert_of_many(threads, &text, cx),
            },
            Told::News(news) => {
                let settings = matches!(news, News::All { .. } | News::State { .. });
                let is_back = matches!(news, News::All { .. });
                let has_icons = is_back || matches!(news, News::Icons { .. });
                if self.status != Status::Online {
                    meh_telemetry::happened("reach the gateway").tell();
                }
                self.status = Status::Online;
                (self.start_failed, self.gone_since) = (None, None);
                self.tried = true;
                if is_back && self.board.has_an_older_gateway() {
                    self.answered = false;
                    for said in self.added_here.values_mut() {
                        *said = Said::NotYet;
                    }
                }
                let had = (settings && !is_back).then(|| self.board.index.state.extensions.clone());
                let crowd = &self.crowd;
                self.board.hears(news);
                self.board
                    .index
                    .beneath(|index| crowd.iter().for_each(|crowd| crowd.join(index)));
                if let Some(had) = had {
                    self.show_updated_extensions(&had, cx);
                }
                if is_back {
                    self.bring_packages_again(cx);
                } else if settings {
                    self.bring_packages(cx);
                }
                if settings {
                    self.follow_settings(cx);
                    self.follow_asks(cx);
                }
                self.follow_the_door(cx);
                self.follow_updates(cx);
                self.learn_addresses(cx);
                self.clear_answered(cx);
                self.give_builds(cx);
                self.keep_copies(is_back);
                if has_icons {
                    self.bring_icons(cx);
                }
                self.keep_index_soon(cx);
            }
            Told::Offline(_) if self.starting => {}
            Told::Offline(why) => {
                self.gone_since.get_or_insert_with(Instant::now);
                if self.status == Status::Online {
                    meh_telemetry::happened("lose the gateway").tell();
                }
                self.status = Status::Offline(why);
                self.keep_index();
                self.start_here(cx);
            }
            Told::Refused(why) => {
                self.status = Status::Refused(why);
                self.forget_copies();
                self.board.was_refused();
            }
            Told::Suspended(_) if self.status == Status::Suspended => {}
            Told::Suspended(_) => {
                self.status = Status::Suspended;
                self.forget_copies();
            }
            Told::TooOld => {
                self.status = Status::TooOld;
                self.update_app(cx);
            }
            Told::Moved(paired) => {
                let name = paired.gateway_name.clone();
                self.pair(*paired, cx);
                self.moves_to = None;
                cx.emit(HubEvent::Moved(name));
            }
        }
        cx.notify();
    }

    fn keep_copies(&self, is_back: bool) {
        if is_back {
            self.copies.is_back(&self.board.index);
        }
        if let Some(link) = &self.board.link {
            self.copies.keep_up(link, &self.board.index);
        }
    }

    fn forget_copies(&mut self) {
        self.keeping_index = None;
        self.copies.forget();
        self.usage.forget();
        self.loads.forget();
        self.forget_icons();
        self.forget_packages();
        self.cache.clear();
    }

    pub fn ask_usage(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let Some(asked) = self.usage.ask() else {
            return;
        };
        cx.spawn(async move |hub, cx| {
            let answer = link.ask(each_day_kept(meh_client::now_ms())).await;
            let _ = hub.update(cx, |hub, cx| {
                let answer = answer.map_err(|error| hub.why(&error));
                hub.usage.answered(asked, answer);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ask_load(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        let asked = self.loads.ask(id);
        let Some(link) = self.link.clone() else {
            return;
        };
        cx.spawn(async move |hub, cx| {
            let Ok(report) = link.ask(GetLoad { device: id }).await else {
                return;
            };
            let _ = hub.update(cx, |hub, cx| {
                hub.loads.answered(asked, id, report);
                cx.notify();
            });
        })
        .detach();
    }

    fn show_kept_index(&mut self) {
        let kept = self.kept_index.get("index");
        if let Some(kept) = kept.and_then(|kept| unpack(&kept)) {
            self.board.index.beneath(|index| *index = kept);
        }
    }

    fn keep_index_soon(&mut self, cx: &mut Context<Self>) {
        if self.is_mock() || self.keeping_index.is_some() || self.crowd.is_some() {
            return;
        }
        self.keeping_index = Some(cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(INDEX_KEPT_EVERY).await;
            let _ = hub.update(cx, |hub, _| hub.keep_index());
        }));
    }

    fn keep_index(&mut self) {
        if self.is_mock() || self.keeping_index.take().is_none() {
            return;
        }
        let mut index = self.board.index.beneath(|index| index.clone());
        index.threads.retain(|_, listed| listed.summary.seq > 0);
        if let Some(packed) = pack(&index) {
            self.kept_index.put("index", packed);
        }
    }

    pub fn finish_keeping(&mut self) {
        self.keep_index();
        self.cache.flush();
    }

    pub fn went_back(&mut self, message: MessageId, cx: &mut Context<Self>) {
        self.board.went_back(message);
        cx.notify();
    }

    fn follow_settings(&mut self, cx: &mut Context<Self>) {
        self.follow_diagnostics(cx);
        self.follow_automatic_updates(cx);
        self.keep_wsl_awake(cx);
    }

    fn learn_addresses(&mut self, cx: &mut Context<Self>) {
        let learned = self
            .link
            .as_ref()
            .and_then(|link| link.learn(&self.board.index.state));
        if let (Some(addresses), Some(paired)) = (learned, &mut self.prefs.paired) {
            paired.addresses = addresses;
            self.save(cx);
        }
    }

    pub fn keep_addresses(&mut self, cx: &mut Context<Self>) {
        let addresses = self.board.link.as_ref().map(Link::addresses);
        if let (Some(addresses), Some(paired)) = (addresses, &mut self.prefs.paired) {
            paired.addresses = addresses;
            self.save(cx);
        }
    }

    fn start_here(&mut self, cx: &mut Context<Self>) {
        if self.is_mock() {
            return;
        }
        if !self.tried && self.hosted_here {
            self.start_gateway(cx);
        }
    }

    fn starting(
        &mut self,
        cx: &mut Context<Self>,
        start: impl FnOnce() -> Result<(), setup::LocalError> + Send + 'static,
    ) {
        (self.starting, self.start_failed) = (true, None);
        self.status = Status::Connecting;
        let started = cx.background_spawn(async move { start() });
        cx.spawn(async move |hub, cx| {
            let started = started.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.starting = false;
                if let (Err(error), Status::Connecting) = (started, &hub.status) {
                    hub.start_failed = Some(error.why_it_didnt_start());
                    hub.status = Status::Offline(error.to_string());
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn alert(&mut self, thread: ThreadId, why: Why, text: &str, cx: &mut Context<Self>) {
        let wanted = match why {
            Why::NeedsYou | Why::Failed => true,
            Why::Finished => !self.prefs.finishes_quietly,
        };
        let looking = cx.active_window().is_some() && self.on_screen == Some(thread);
        if !wanted || looking {
            return;
        }
        let Some(title) = meh_client::title_and_where(&self.board.index, thread) else {
            return;
        };
        ring(Tag::Thread(thread), title, text, cx);
        if why == Why::NeedsYou || self.board.index.notifications.unread.contains_key(&thread) {
            self.notified.insert(Tag::Thread(thread), vec![thread]);
        }
    }

    fn alert_of_many(&mut self, threads: Vec<ThreadId>, titles: &str, cx: &mut Context<Self>) {
        let Some(first) = threads.first().filter(|_| !self.prefs.finishes_quietly) else {
            return;
        };
        let tag = Tag::Several(*first);
        ring(tag, notifications::many_finished(threads.len()), titles, cx);
        self.notified.insert(tag, threads);
    }

    pub fn is_used(&mut self) {
        let is_known = self.used.is_some_and(|at| at.elapsed() < USED_FOR);
        if let Some(link) = self.board.link.as_ref().filter(|_| !is_known) {
            drop(link.ask(SayHere {}));
            self.used = Some(Instant::now());
        }
    }

    pub fn asks(&self) -> Vec<Ask> {
        asks::all(&self.board.index, self.device)
    }

    pub fn ask_line(&self, about: About, devices: &[DeviceId]) -> String {
        let name = |id: &DeviceId| match *id == self.device {
            true => "This app".to_owned(),
            false => self.device_name(*id),
        };
        let names: Vec<_> = devices.iter().map(name).collect();
        asks::line(about, &names)
    }

    pub fn added_here(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        self.added_here.insert(device, Said::NotYet);
        self.follow_asks(cx);
    }

    fn follow_asks(&mut self, cx: &mut Context<Self>) {
        let waits = self.board.has_an_older_gateway();
        let is_ours = |it: &Ask| {
            let said = self.added_here.get(&it.device);
            let is_ours = said.is_some_and(|said| waits || *said == Said::NotYet);
            it.about == About::Concern(Concern::Joined) && is_ours
        };
        let (ours, open): (Vec<_>, Vec<_>) = self.asks().into_iter().partition(is_ours);
        for it in ours.iter().filter(|_| !waits) {
            self.added_here.insert(it.device, Said::ItsMine);
            self.board.change_by_itself(SettleQuestion {
                device: it.device,
                question: Concern::Joined,
                since_ms: None,
            });
        }
        let is_open = |it: &Ask| open.iter().any(|its| its.tag() == it.tag());
        let workers = &self.board.index.workers;
        let is_away = |it: &Ask| workers.get(&it.device).is_some_and(|info| !info.online);
        let answered: Vec<_> = self
            .announced
            .extract_if(.., |it| !is_open(it) && !is_away(it))
            .collect();
        for it in answered {
            cx.dismiss_system_notification(&it.tag()).detach();
        }
        let is_seen = cx.active_window().is_some();
        for it in open {
            if self.announced.iter().any(|its| its.tag() == it.tag()) {
                continue;
            }
            if !is_seen {
                cx.show_system_notification(SystemNotification {
                    tag: it.tag().into(),
                    title: self.ask_line(it.about, &[it.device]).into(),
                    body: asks::advice(it.about).into(),
                    actions: vec![],
                });
            }
            self.announced.push(it);
        }
    }

    pub fn approve(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        self.approving = Some(device);
        cx.notify();
    }

    pub fn turn_away(&self, device: DeviceId) {
        if let Some(link) = &self.board.link {
            drop(link.ask(TurnAway { device }));
        }
    }

    fn follow_the_door(&mut self, cx: &mut Context<Self>) {
        let waiting = &self.board.index.waiting;
        let waits = |device: &DeviceId| waiting.iter().any(|it| it.device == *device);
        for gone in self.at_the_door.extract_if(.., |it| !waits(it)) {
            let tag = Tag::Door(gone).to_string();
            cx.dismiss_system_notification(&tag).detach();
        }
        self.approving = self.approving.filter(waits);
        let is_seen = cx.active_window().is_some();
        for its in waiting {
            if !self.at_the_door.insert(its.device) || is_seen {
                continue;
            }
            let action = |id: &'static str, label: &'static str| SystemNotificationAction {
                id: id.into(),
                label: label.into(),
            };
            cx.show_system_notification(SystemNotification {
                tag: Tag::Door(its.device).to_string().into(),
                title: format!("Let {} in?", its.name).into(),
                body: "It wants to use your meh.".into(),
                actions: vec![action(APPROVE, "Approve"), action(NOT_MINE, "Not mine")],
            });
        }
    }

    fn clear_answered(&mut self, cx: &mut Context<Self>) {
        let waits = |thread: &ThreadId| {
            let listed = self.board.index.threads.get(thread);
            let needs_you = listed.is_some_and(|it| it.summary.now().needs.is_some());
            needs_you || self.board.index.notifications.unread.contains_key(thread)
        };
        let answered = self
            .notified
            .extract_if(.., |_, threads| !threads.iter().any(waits));
        for (tag, _) in answered {
            cx.dismiss_system_notification(&tag.to_string()).detach();
        }
    }

    pub fn change(&mut self, wanted: impl Into<Wanted>, cx: &mut Context<Self>) {
        self.board.change(wanted);
        cx.notify();
    }

    pub fn read(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        if self.board.read(thread) {
            cx.notify();
        }
    }

    pub fn tell(&mut self, thread: ThreadId, command: ThreadCommand, cx: &mut Context<Self>) {
        self.board.tell(thread, command);
        cx.notify();
    }

    pub fn read_notifications(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        self.board.read_notifications(ids);
        cx.notify();
    }

    pub fn clear_notifications(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        self.board.clear_notifications(ids);
        cx.notify();
    }

    pub fn see_notifications(&mut self, cx: &mut Context<Self>) {
        if notifications::news(&self.board.index).is_some() {
            self.board.see_notifications();
            cx.notify();
        }
    }

    pub fn change_draft(
        &mut self,
        key: String,
        change: impl FnOnce(&str) -> String,
        cx: &mut Context<Self>,
    ) {
        self.remember(cx, |prefs| {
            let typed = prefs.drafts.remove(&key).unwrap_or_default();
            let text = change(&typed);
            if !text.trim().is_empty() {
                prefs.drafts.insert(key, text);
            }
        });
    }

    pub fn try_again(&mut self, change: Change, cx: &mut Context<Self>) {
        self.board.try_again(change);
        cx.notify();
    }

    fn happened(&mut self, happened: Happened, cx: &mut Context<Self>) {
        for notice in self.board.happened(happened) {
            match notice {
                Notice::Problem(problem) => cx.emit(HubEvent::Problem(problem)),
                Notice::NotSent(thread, problem) => cx.emit(HubEvent::Unsent(thread, problem)),
                Notice::NotAnswered(answer, problem) => {
                    let words = answer.typed.as_ref().filter(|_| cx.windows().is_empty());
                    if let Some(words) = words {
                        let back = |typed: &str| compose::above(words, typed);
                        self.change_draft(answer.thread.to_string(), back, cx);
                    }
                    cx.emit(HubEvent::NotAnswered(answer, problem));
                }
                Notice::Answered(answer) => {
                    let is_unseen = answer.is_back && cx.windows().is_empty();
                    if let Some(words) = answer.typed.as_ref().filter(|_| is_unseen) {
                        let left = |typed: &str| compose::without(words, typed);
                        self.change_draft(answer.thread.to_string(), left, cx);
                    }
                    cx.emit(HubEvent::Answered(answer));
                }
                Notice::SettingsAreBack => {
                    self.follow_settings(cx);
                    self.follow_asks(cx);
                }
            }
        }
        cx.notify();
    }

    pub fn report<T: Send + 'static>(
        &self,
        asked: Asked<T>,
        what: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let what = what.into();
        cx.spawn(async move |hub, cx| {
            if let Err(error) = asked.await {
                let _ = hub.update(cx, |hub, cx| {
                    let why = hub.why(&error);
                    let again = None;
                    cx.emit(HubEvent::Problem(Problem { what, why, again }));
                });
            }
        })
        .detach();
    }

    pub fn answer_diagnostics(&mut self, share: bool, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.diagnostics.share = Some(share));
        self.prefs.diagnostics.apply(self.prefs.install);
        if self.status == Status::Online {
            self.follow_diagnostics(cx);
        }
    }

    fn follow_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.is_mock() {
            return;
        }
        let theirs = self.board.index.state.diagnostics.clone();
        let ours = self.prefs.diagnostics.clone();
        if theirs.share.is_some() || ours.share.is_none() {
            let install = self.board.index.state.install;
            self.remember(cx, |prefs| {
                (prefs.diagnostics, prefs.install) = (theirs, install);
            });
            self.board.index.state.apply_to_reports();
        } else if !std::mem::replace(&mut self.answered, true) {
            let ours = Setting::Diagnostics { diagnostics: ours };
            self.board.change_by_itself(ours);
        }
    }

    pub fn theme(&self) -> Theme {
        self.prefs.theme.unwrap_or_default()
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.theme = Some(theme));
        look::apply(theme, cx);
    }

    pub fn set_less_motion(&mut self, less: bool, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.system_less_motion = less);
        cx.set_reduce_motion(less);
    }

    pub fn device_name(&self, device: DeviceId) -> String {
        self.board
            .index
            .state
            .devices
            .get(&device)
            .map_or_else(|| "a removed device".into(), |d| d.name.clone())
    }

    pub fn is_here(&self, worker: DeviceId) -> bool {
        self.here == Some(worker) || self.in_wsl(worker).is_some()
    }

    fn system_of(&self, device: DeviceId) -> Option<String> {
        let known = self.prefs.awake.iter().find(|it| it.device == device);
        let known = known.map(|known| known.system.clone());
        known.or_else(|| devices::system_on(&self.board.index, device, &setup::own_name()))
    }

    pub fn place_here(&self, device: DeviceId) -> Option<Pick> {
        if wsl::is_here() {
            return self.system_of(device).map(Pick::Wsl);
        }
        (setup::worker_here() == Some(device)).then_some(Pick::Here)
    }

    pub fn device_in(&self, place: &Pick) -> Option<DeviceId> {
        let ours = self.board.index.state.devices.keys().copied();
        let mut its: Vec<_> = ours
            .filter(|id| self.place_here(*id).as_ref() == Some(place))
            .collect();
        its.sort_by_key(|id| (devices::is_online(&self.board.index, *id), *id));
        its.pop()
    }
}
