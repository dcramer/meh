use crate::{
    asking::Asking, leaving::Leaving, look, notifications::Tag, setup::Pick, shell::At,
    speech::Speech, tunnel::Tunnels, updates::AppUpdates,
};
use gpui_kit::*;
use meh_client::sidebar::State;
use meh_client::{
    cache::{Cache, Shelf, pack, unpack},
    changes::{Change, Shown},
    concerns,
    copies::{Copies, Limits},
    crowd::Crowd,
    devices,
    link::{Asked, Link, Network, Told},
    notifications,
    outbox::{self, Errand, Gone, NotSent, Notice, Outbox, Outcome, Row},
    reach::Reach,
};
use meh_desktop::{
    prefs::{Folder, Prefs},
    setup,
    updater::Updater,
    wsl,
};
use meh_link::{
    api::{Index, News, StartThread, ThreadCommand, Why, read_with},
    client::{ClientError, Paired},
    concern::Concern,
    keys::DeviceKey,
    notification::ForNotifications,
    pairing::DeviceKind,
    release::VERSION,
    shared::Op,
};
use meh_proto::{
    content::Block,
    id::{DeviceId, MessageId, ThreadId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};
use tracing::Instrument as _;

const NEWS_FOLLOWS_WITHIN: Duration = Duration::from_secs(5);
const USED_FOR: Duration = Duration::from_secs(60);
const LOOKS_AT_WHAT_WAITS_EVERY: Duration = Duration::from_secs(1);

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
    Unsent(ThreadId, NotSent),
}

pub struct Problem {
    pub what: String,
    pub why: String,
    pub again: Option<Change>,
}

const COPIES: Limits = Limits {
    early: 200,
    bytes: 16 << 20,
    pictures: 128 << 20,
};
const INDEX_BYTES: u64 = 8 << 20;
const INDEX_KEPT_EVERY: Duration = Duration::from_secs(20);

pub struct Hub {
    folder: Folder,
    pub prefs: Prefs,
    pub key: DeviceKey,
    pub device: DeviceId,
    network: Network,
    pub link: Option<Link>,
    pub index: Shown,
    cache: Cache,
    kept_index: Shelf,
    keeping_index: Option<Task<()>>,
    pub copies: Copies,
    crowd: Option<Crowd>,
    outbox: Outbox,
    sending: Option<Task<()>>,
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
    added_here: BTreeSet<DeviceId>,
    announced: BTreeSet<(DeviceId, Concern)>,
    pub last_used: Option<WindowId>,
    pub on_screen: Option<ThreadId>,
    pub moves_to: Option<DeviceId>,
}

impl EventEmitter<HubEvent> for Hub {}

fn concern_tag((id, concern): (DeviceId, Concern)) -> String {
    format!("{}-{id}", concern.name())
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
        let hub = cx.new(|_| Self {
            folder,
            prefs,
            key,
            device,
            network,
            link: None,
            index: Shown::default(),
            copies: Copies::on_disk(COPIES, &cache),
            kept_index: cache.shelf("index", INDEX_BYTES),
            keeping_index: None,
            cache,
            crowd: Crowd::pretended(),
            outbox: waiting,
            sending: None,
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
            added_here: BTreeSet::new(),
            announced: BTreeSet::new(),
            last_used: None,
            on_screen: None,
            moves_to: None,
        });
        cx.set_global(Shared(hub.clone()));
        hub.update(cx, |hub, cx| {
            if let Some(paired) = hub.prefs.paired.clone() {
                hub.show_kept_index();
                hub.connect(paired, cx);
                hub.send_what_waits(cx);
            }
            hub.keep_app_updated(cx);
            hub.keep_giving(cx);
            let wanted = hub.prefs.speech;
            hub.speech.update(cx, |speech, cx| speech.start(wanted, cx));
            hub.find_carried(cx);
        });
        Ok(hub)
    }

    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.network.handle()
    }

    pub fn is_gateway_updating(&self) -> bool {
        let gateway = self.link.as_ref().map(|link| link.paired().gateway);
        gateway.zip(self.gone_since).is_some_and(|(id, since)| {
            meh_client::devices::is_restarting(&self.index, id, since.elapsed())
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
            let address = self.link.as_ref().and_then(Link::address);
            let address = address.or_else(|| before.addresses.first().cloned());
            let address = address.unwrap_or_default();
            self.prefs.leave_tunnels(&before, address, paired.gateway);
        }
        (self.device, self.key) = (paired.device, key);
        self.prefs.device = Some(self.device);
        (self.prefs.wsl, self.prefs.thread) = (wsl, None);
        self.index = Shown::default();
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
        self.link = Some(link);
        self.following = Some(cx.spawn(async move |hub, cx| {
            while let Some(told) = following.news.recv().await {
                if hub.update(cx, |hub, cx| hub.told(told, cx)).is_err() {
                    return;
                }
            }
        }));
        self.keep_tunnels();
        if in_wsl.is_some() {
            self.start_gateway(cx);
        }
        cx.notify();
    }

    pub fn start_gateway(&mut self, cx: &mut Context<Self>) {
        self.tried = true;
        let gateway = self.link.as_ref().map(|link| link.paired().gateway);
        match gateway.and_then(|gateway| self.in_wsl(gateway)).cloned() {
            Some(wsl) => self.starting(cx, move || wsl::keep(&wsl.system)),
            None => self.starting(cx, setup::start_here),
        }
    }

    fn keep_wsl_awake(&mut self, cx: &mut Context<Self>) {
        let devices = self.index.state.devices.iter();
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
        let Some(gateway) = self.link.as_ref().map(|link| link.paired().gateway) else {
            return Reach::ItsNetwork;
        };
        let its_own = Reach::of(&self.index, gateway);
        let worker = self.index.workers.get(&gateway);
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
        self.tunnels.keep(&self.prefs, self.link.as_ref());
    }

    fn told(&mut self, told: Told, cx: &mut Context<Self>) {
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
                if self.status != Status::Online {
                    meh_telemetry::happened("reach the gateway").tell();
                }
                self.status = Status::Online;
                if is_back {
                    self.outbox.is_back();
                }
                (self.start_failed, self.gone_since) = (None, None);
                self.tried = true;
                let crowd = &self.crowd;
                self.index.beneath(|index| {
                    index.apply(news);
                    crowd.iter().for_each(|crowd| crowd.join(index));
                });
                self.send_what_waits(cx);
                if settings {
                    self.follow_settings(cx);
                    self.follow_concerns(cx);
                }
                self.updates.follow(&self.index);
                self.learn_addresses(cx);
                self.clear_answered(cx);
                self.give_builds(cx);
                self.keep_copies(is_back);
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
                if let Some(link) = &self.link {
                    self.outbox.was_refused_by(link.paired().gateway);
                }
                self.send_what_waits(cx);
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
            self.copies.is_back(&self.index);
        }
        if let Some(link) = &self.link {
            self.copies.keep_up(link, &self.index);
        }
    }

    fn forget_copies(&mut self) {
        self.keeping_index = None;
        self.copies.forget();
        self.cache.clear();
    }

    fn show_kept_index(&mut self) {
        let kept = self.kept_index.get("index");
        if let Some(kept) = kept.and_then(|kept| unpack(&kept)) {
            self.index.beneath(|index| *index = kept);
        }
    }

    fn keep_index_soon(&mut self, cx: &mut Context<Self>) {
        if self.keeping_index.is_some() || self.crowd.is_some() {
            return;
        }
        self.keeping_index = Some(cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(INDEX_KEPT_EVERY).await;
            let _ = hub.update(cx, |hub, _| hub.keep_index());
        }));
    }

    fn keep_index(&mut self) {
        if self.keeping_index.take().is_none() {
            return;
        }
        let mut index = self.index.beneath(|index| index.clone());
        index.threads.retain(|_, listed| listed.summary.seq > 0);
        if let Some(packed) = pack(&index) {
            self.kept_index.put("index", packed);
        }
    }

    pub fn finish_keeping(&mut self) {
        self.keep_index();
        self.cache.flush();
    }

    fn tell_problem(&self, what: &str, why: &str, cx: &mut Context<Self>) {
        cx.emit(HubEvent::Problem(Problem {
            what: what.into(),
            why: why.into(),
            again: None,
        }));
    }

    pub fn say(
        &mut self,
        thread: ThreadId,
        content: Vec<Block>,
        cx: &mut Context<Self>,
    ) -> Option<Asking> {
        let gateway = self.link.as_ref()?.paired().gateway;
        let summary = &self.index.threads.get(&thread)?.summary;
        let now = meh_client::now_ms();
        let id = self.outbox.say(gateway, thread, summary, content, now);
        self.send_first(id, Asking::message(thread, id), cx)
    }

    pub fn start_thread(
        &mut self,
        start: StartThread,
        worker: DeviceId,
        cx: &mut Context<Self>,
    ) -> Option<Asking> {
        let gateway = self.link.as_ref()?.paired().gateway;
        let (thread, now) = (start.id, meh_client::now_ms());
        let id = self.outbox.start(gateway, start, worker, now);
        self.send_first(id, Asking::thread(thread), cx)
    }

    fn send_first(
        &mut self,
        id: MessageId,
        asking: Asking,
        cx: &mut Context<Self>,
    ) -> Option<Asking> {
        asking.within(|| self.send_what_waits(cx));
        if self.outbox.is_going(id) {
            return Some(asking);
        }
        asking.failed("waits");
        None
    }

    pub fn change_unsent(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Outbox, &Shown),
    ) {
        change(&mut self.outbox, &self.index);
        self.send_what_waits(cx);
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    pub fn unsent(&self, thread: ThreadId) -> Vec<Row> {
        let is_online = self.status == Status::Online;
        let gateway = self.gateway_name();
        self.outbox.rows(thread, &self.index, &gateway, is_online)
    }

    fn send_what_waits(&mut self, cx: &mut Context<Self>) {
        let link = self.link.clone().filter(|_| self.status == Status::Online);
        if let Some(link) = link {
            let (own, gateway) = (link.paired().device, link.paired().gateway);
            let now = meh_client::now_ms();
            let outbox = &mut self.outbox;
            let tidy = |index: &mut Index| outbox.tidy(index, gateway, now);
            for gone in self.index.beneath(tidy) {
                let (what, why) = match gone {
                    Gone::Thread => ("Couldn't send your message", "its thread was deleted"),
                    Gone::Project => ("Couldn't start your thread", "its project was removed"),
                    Gone::Gateway => ("Couldn't send your message", "it was for another gateway"),
                };
                self.tell_problem(what, why, cx);
            }
            for errand in self.outbox.next(&self.index, own, now) {
                self.send_one(errand, &link, cx);
            }
        }
        if let Some(error) = self.outbox.couldnt_keep() {
            self.tell_problem("Couldn't keep your message on this device", &error, cx);
        }
        let outbox = &mut self.outbox;
        self.index.beneath(|index| outbox.show(index));
        if self.sending.is_none() && self.outbox.is_waiting() {
            self.sending = Some(cx.spawn(async move |hub, cx| {
                loop {
                    let timer = cx.background_executor().timer(LOOKS_AT_WHAT_WAITS_EVERY);
                    timer.await;
                    let goes_on = hub.update(cx, |hub, cx| {
                        if hub.outbox.is_waiting() {
                            hub.send_what_waits(cx);
                            return true;
                        }
                        hub.sending = None;
                        false
                    });
                    if !goes_on.unwrap_or(false) {
                        return;
                    }
                }
            }));
        }
        cx.notify();
    }

    fn send_one(&self, errand: Errand, link: &Link, cx: &mut Context<Self>) {
        let id = errand.id;
        let going = self
            .network
            .handle()
            .spawn(errand.run(link.clone()).in_current_span());
        cx.spawn(async move |hub, cx| {
            let outcome = going.await.unwrap_or(Outcome::Unsure);
            let _ = hub.update(cx, |hub, cx| {
                let said = hub.outbox.went(id, outcome, meh_client::now_ms());
                match said {
                    Some(Notice::NotSent(thread, why)) => cx.emit(HubEvent::Unsent(thread, why)),
                    Some(Notice::NotChanged(thread, command, why)) => {
                        let change = Change::Thread { thread, command };
                        hub.tell_problem(&change.didnt_happen(&hub.index), &why, cx);
                    }
                    None => {}
                }
                hub.send_what_waits(cx);
            });
        })
        .detach();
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
            .and_then(|link| link.learn(&self.index.state));
        if let (Some(addresses), Some(paired)) = (learned, &mut self.prefs.paired) {
            paired.addresses = addresses;
            self.save(cx);
        }
    }

    pub fn keep_addresses(&mut self, cx: &mut Context<Self>) {
        let addresses = self.link.as_ref().map(Link::addresses);
        if let (Some(addresses), Some(paired)) = (addresses, &mut self.prefs.paired) {
            paired.addresses = addresses;
            self.save(cx);
        }
    }

    fn start_here(&mut self, cx: &mut Context<Self>) {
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
        let Some((project, title)) = meh_client::path(&self.index, thread) else {
            return;
        };
        let title = format!("{title} ({project})");
        ring(Tag::Thread(thread), title, text, cx);
        if why == Why::NeedsYou || self.index.notifications.unread.contains_key(&thread) {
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
        if let Some(link) = self.link.as_ref().filter(|_| !is_known) {
            link.say_its_used();
            self.used = Some(Instant::now());
        }
    }

    pub fn concerns(&self) -> Vec<concerns::Open> {
        concerns::open(&self.index, self.device)
    }

    pub fn concern_line(&self, concern: Concern, devices: &[DeviceId]) -> String {
        let name = |id: &DeviceId| match *id == self.device {
            true => "This app".to_owned(),
            false => self.device_name(*id),
        };
        let names: Vec<_> = devices.iter().map(name).collect();
        concerns::line(concern, &names)
    }

    pub fn added_here(&mut self, device: DeviceId, cx: &mut Context<Self>) {
        self.added_here.insert(device);
        self.follow_concerns(cx);
    }

    fn follow_concerns(&mut self, cx: &mut Context<Self>) {
        let open = self.concerns().into_iter();
        let open = open.map(|it| (it.device, it.concern));
        let (ours, open): (Vec<_>, Vec<_>) = open
            .partition(|(id, concern)| *concern == Concern::Joined && self.added_here.contains(id));
        for (id, _) in &ours {
            self.added_here.remove(id);
        }
        if !ours.is_empty() {
            let settled = |(id, concern)| concerns::settle(id, concern);
            self.change(ours.into_iter().map(settled).collect(), cx);
        }
        let answered: Vec<_> = self
            .announced
            .extract_if(.., |it| !open.contains(it))
            .collect();
        for it in answered {
            cx.dismiss_system_notification(&concern_tag(it)).detach();
        }
        let is_seen = cx.active_window().is_some();
        for (id, concern) in open {
            if self.announced.insert((id, concern)) && !is_seen {
                cx.show_system_notification(SystemNotification {
                    tag: concern_tag((id, concern)).into(),
                    title: self.concern_line(concern, &[id]).into(),
                    body: concerns::advice(concern).into(),
                    actions: vec![],
                });
            }
        }
    }

    fn clear_answered(&mut self, cx: &mut Context<Self>) {
        let waits = |thread: &ThreadId| {
            let listed = self.index.threads.get(thread);
            let needs_you = listed.is_some_and(|it| it.summary.now().needs.is_some());
            needs_you || self.index.notifications.unread.contains_key(thread)
        };
        let answered = self
            .notified
            .extract_if(.., |_, threads| !threads.iter().any(waits));
        for (tag, _) in answered {
            cx.dismiss_system_notification(&tag.to_string()).detach();
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn change(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        self.show_early(link.change(ops.clone()), Change::Settings(ops), cx);
    }

    pub fn read(&mut self, thread: ThreadId, cx: &mut Context<Self>) -> Option<State> {
        self.link.as_ref()?;
        let unread = read_with(&self.index, thread);
        unread.first()?;
        let summary = &self.index.threads.get(&thread)?.summary;
        let (was, upto) = (State::of(summary), summary.unread.unwrap_or(summary.seq));
        self.tell(thread, ThreadCommand::Read { upto }, cx);
        Some(was)
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn tell(&mut self, thread: ThreadId, command: ThreadCommand, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let now = meh_client::now_ms();
        if self.outbox.put_away(thread, &command, &self.index, now) {
            return self.send_what_waits(cx);
        }
        let asked = link.tell_thread(thread, command.clone());
        self.show_early(asked, Change::Thread { thread, command }, cx);
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn change_notifications(&mut self, change: ForNotifications, cx: &mut Context<Self>) {
        if let Some(link) = self.link.clone() {
            let asked = link.change_notifications(change.clone());
            self.show_early(asked, Change::Notifications(change), cx);
        }
    }

    pub fn see_notifications(&mut self, cx: &mut Context<Self>) {
        if notifications::news(&self.index).is_some() {
            self.change_notifications(ForNotifications::Seen, cx);
        }
    }

    pub fn try_again(&mut self, change: Change, cx: &mut Context<Self>) {
        match change {
            Change::Settings(ops) => self.change(ops, cx),
            Change::Thread { thread, command } => self.tell(thread, command, cx),
            Change::Notifications(change) => self.change_notifications(change, cx),
        }
    }

    fn show_early<T: Send + 'static>(
        &mut self,
        asked: Asked<T>,
        change: Change,
        cx: &mut Context<Self>,
    ) {
        let failed = change.didnt_happen(&self.index);
        let is_setting = matches!(change, Change::Settings(_));
        let is_reading = matches!(
            change,
            Change::Thread {
                command: ThreadCommand::Read { .. },
                ..
            } | Change::Notifications(ForNotifications::Seen)
        );
        let now = meh_client::now_ms();
        let shown = self.index.add(change.clone(), now);
        cx.notify();
        cx.spawn(async move |hub, cx| {
            let answer = asked.await;
            if is_reading && answer.is_err() {
                return;
            }
            if answer.is_ok() && shown.is_some() {
                cx.background_executor().timer(NEWS_FOLLOWS_WITHIN).await;
            }
            let _ = hub.update(cx, |hub, cx| {
                let was_there = shown.is_some_and(|it| hub.index.forget(it));
                if was_there && answer.is_ok() {
                    tracing::warn!("a change was made, but no news of it came");
                }
                if was_there && is_setting {
                    hub.follow_settings(cx);
                    hub.follow_concerns(cx);
                }
                cx.notify();
                if let Err(error) = answer
                    && (was_there || shown.is_none())
                {
                    cx.emit(HubEvent::Problem(Problem {
                        what: failed,
                        why: hub.why(&error),
                        again: Some(change),
                    }));
                }
            });
        })
        .detach();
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

    pub fn why(&self, error: &ClientError) -> String {
        match error {
            ClientError::Unreachable { .. } | ClientError::Lost => {
                format!("can't reach {}", self.gateway_name())
            }
            error => error.to_string(),
        }
    }

    pub fn answer_diagnostics(&mut self, share: bool, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.diagnostics.share = Some(share));
        self.prefs.diagnostics.apply(self.prefs.install);
        if self.status == Status::Online {
            self.follow_diagnostics(cx);
        }
    }

    fn follow_diagnostics(&mut self, cx: &mut Context<Self>) {
        let theirs = self.index.state.diagnostics.clone();
        let ours = self.prefs.diagnostics.clone();
        if theirs.share.is_some() || ours.share.is_none() {
            let install = self.index.state.install;
            self.remember(cx, |prefs| {
                (prefs.diagnostics, prefs.install) = (theirs, install);
            });
            self.index.state.apply_to_reports();
        } else if !std::mem::replace(&mut self.answered, true) {
            self.change(vec![Op::Diagnostics { diagnostics: ours }], cx);
        }
    }

    pub fn set_look(&mut self, choice: meh_desktop::prefs::Look, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.look = choice);
        look::apply(choice, cx);
    }

    pub fn set_less_motion(&mut self, less: bool, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.system_less_motion = less);
        cx.set_reduce_motion(less);
    }

    pub fn device_name(&self, device: DeviceId) -> String {
        self.index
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
        known.or_else(|| devices::system_on(&self.index, device, &setup::own_name()))
    }

    pub fn place_here(&self, device: DeviceId) -> Option<Pick> {
        if wsl::is_here() {
            return self.system_of(device).map(Pick::Wsl);
        }
        (setup::worker_here() == Some(device)).then_some(Pick::Here)
    }

    pub fn device_in(&self, place: &Pick) -> Option<DeviceId> {
        let ours = self.index.state.devices.keys().copied();
        let mut its: Vec<_> = ours
            .filter(|id| self.place_here(*id).as_ref() == Some(place))
            .collect();
        its.sort_by_key(|id| (devices::is_online(&self.index, *id), *id));
        its.pop()
    }

    pub fn gateway_name(&self) -> String {
        let Some(paired) = self.link.as_ref().map(|link| link.paired()) else {
            return "your gateway".into();
        };
        let device = self.index.state.devices.get(&paired.gateway);
        device.map_or_else(|| paired.gateway_name.clone(), |device| device.name.clone())
    }
}
