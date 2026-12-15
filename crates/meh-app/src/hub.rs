//! What every window shares: the link to a gateway, what's known through it, and what
//! this app remembers.

use crate::{look, motion, tunnel::Tunnels};
use gpui_kit::*;
use meh_client::{
    link::{Asked, Link, Network, Told},
    prefs::{Folder, Prefs},
    setup, wsl,
};
use meh_link::{
    api::{Index, News, ThreadCommand, Why},
    client::Paired,
    keys::DeviceKey,
    shared::Op,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::Mark,
};
use std::{collections::BTreeSet, time::Duration};

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    Online,
    Offline(String),
    /// Removed, or too old. Trying again won't help.
    Refused(String),
}

pub enum HubEvent {
    /// Something didn't work, in words to show.
    Problem(String),
    /// A notification was clicked.
    Open(ThreadId),
    /// The gateway is another computer now, called this.
    Moved(String),
}

pub struct Hub {
    folder: Folder,
    pub prefs: Prefs,
    pub key: DeviceKey,
    pub device: DeviceId,
    network: Network,
    pub link: Option<Link>,
    pub index: Index,
    pub status: Status,
    pub tunnels: Tunnels,
    /// The gateway is on this computer, and is being started.
    pub starting: bool,
    /// Whether that's been tried, or wasn't needed.
    tried: bool,
    following: Option<Task<()>>,
    saving: Option<Task<()>>,
    /// Threads with a notification up, taken down once they stop waiting (NY3).
    notified: BTreeSet<ThreadId>,
}

impl EventEmitter<HubEvent> for Hub {}

struct Shared(Entity<Hub>);
impl Global for Shared {}

pub fn hub(cx: &App) -> Entity<Hub> {
    cx.global::<Shared>().0.clone()
}

impl Hub {
    pub fn start(cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let folder = Folder::usual();
        let mut prefs = folder.load()?;
        let key = folder.key()?;
        let device = *prefs
            .device
            .get_or_insert_with(|| DeviceId::new(meh_client::now_ms()));
        folder.save(&prefs)?;
        let network = Network::start()?;
        let tunnels = Tunnels::new(network.handle());
        let hub = cx.new(|_| Self {
            folder,
            prefs,
            key,
            device,
            network,
            link: None,
            index: Index::default(),
            status: Status::Connecting,
            tunnels,
            starting: false,
            tried: false,
            following: None,
            saving: None,
            notified: BTreeSet::new(),
        });
        cx.set_global(Shared(hub.clone()));
        let clicked = hub.downgrade();
        cx.on_system_notification_response(move |response, cx| {
            let Ok(thread) = response.tag.parse() else {
                return;
            };
            let _ = clicked.update(cx, |_, cx| cx.emit(HubEvent::Open(thread)));
        });
        hub.update(cx, |hub, cx| {
            if let Some(paired) = hub.prefs.paired.clone() {
                hub.connect(paired, cx);
            }
        });
        Ok(hub)
    }

    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.network.handle()
    }

    /// Why nothing can be sent just now.
    pub fn cut_off(&self) -> Option<String> {
        let name = self.gateway_name();
        (self.status != Status::Online)
            .then(|| format!("Can't reach {name}. Your message stays here until you send it."))
    }

    /// Remember something. Written a moment later, so dragging an edge isn't a hundred
    /// writes.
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
            cx.emit(HubEvent::Problem(format!(
                "Couldn't save this window's settings: {error}"
            )));
        }
    }

    /// Who to pair as.
    pub fn renew(&mut self) -> std::io::Result<(DeviceId, DeviceKey)> {
        (self.device, self.key) = self.folder.renew(&mut self.prefs)?;
        Ok((self.device, self.key.clone()))
    }

    /// The WSL system the gateway is in, if this app set it up in one.
    fn in_wsl(&self, gateway: DeviceId) -> Option<&wsl::InWsl> {
        let wsl = self.prefs.wsl.as_ref();
        wsl.filter(|wsl| wsl.gateway == gateway)
    }

    /// Use this gateway, from now on.
    pub fn pair(&mut self, paired: Paired, cx: &mut Context<Self>) {
        self.prefs.paired = Some(paired.clone());
        self.save(cx);
        self.connect(paired, cx);
    }

    pub fn unpair(&mut self, cx: &mut Context<Self>) {
        (self.prefs.paired, self.prefs.wsl) = (None, None);
        self.prefs.thread = None;
        self.save(cx);
        (self.link, self.following) = (None, None);
        self.index = Index::default();
        cx.notify();
    }

    fn connect(&mut self, mut paired: Paired, cx: &mut Context<Self>) {
        self.status = Status::Connecting;
        // Whatever network this computer is on, it can always reach itself.
        let in_wsl = self.in_wsl(paired.gateway).cloned();
        let here = in_wsl.as_ref().map(wsl::InWsl::address);
        if let Some(address) = here.or_else(|| setup::address_here(paired.gateway)) {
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
        if let Some(wsl) = in_wsl {
            // Not only when it can't be reached: WSL would stop once nobody uses it.
            self.tried = true;
            self.starting(cx, move || wsl::keep(&wsl.system));
        }
        cx.notify();
    }

    pub fn keep_tunnels(&mut self) {
        self.tunnels.keep(&self.prefs.tunnels, self.link.as_ref());
    }

    fn told(&mut self, told: Told, cx: &mut Context<Self>) {
        match told {
            Told::News(News::Alert { thread, why, text }) => self.alert(thread, why, &text, cx),
            Told::News(news) => {
                self.status = Status::Online;
                self.tried = true;
                meh_client::apply(&mut self.index, news);
                self.learn_addresses(cx);
                self.clear_answered(cx);
            }
            Told::Offline(_) if self.starting => {}
            Told::Offline(why) => {
                self.status = Status::Offline(why);
                self.start_here(cx);
            }
            Told::Refused(why) => self.status = Status::Refused(why),
            Told::Moved(paired) => {
                let name = paired.gateway_name.clone();
                self.pair(*paired, cx);
                cx.emit(HubEvent::Moved(name));
            }
        }
        cx.notify();
    }

    /// Gateways move: another network, another address.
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

    /// Without a service to do it, a gateway on this computer isn't running after a
    /// restart. Opening the app is asking for it. Only once: you may stop it yourself.
    fn start_here(&mut self, cx: &mut Context<Self>) {
        let gateway = self.link.as_ref().map(|link| link.paired().gateway);
        let here = gateway.and_then(setup::address_here).is_some();
        if std::mem::replace(&mut self.tried, true) || !here {
            return;
        }
        self.starting(cx, setup::start_here);
    }

    /// The gateway is being started, so not reaching it yet is no news.
    fn starting(
        &mut self,
        cx: &mut Context<Self>,
        start: impl FnOnce() -> Result<(), setup::LocalError> + Send + 'static,
    ) {
        (self.starting, self.status) = (true, Status::Connecting);
        let started = cx.background_spawn(async move { start() });
        cx.spawn(async move |hub, cx| {
            let started = started.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.starting = false;
                if let (Err(error), Status::Connecting) = (started, &hub.status) {
                    hub.status = Status::Offline(error.to_string());
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One notification per question, carrying the question (NY3).
    fn alert(&mut self, thread: ThreadId, why: Why, text: &str, cx: &mut Context<Self>) {
        let wanted = match why {
            Why::NeedsYou => self.prefs.notify.needs_you,
            Why::Failed => self.prefs.notify.failed,
            Why::Finished => self.prefs.notify.finished,
        };
        // Not about what you're already looking at.
        let looking = cx.active_window().is_some() && self.prefs.thread == Some(thread);
        if !wanted || looking {
            return;
        }
        let Some((project, title)) = meh_client::path(&self.index, thread) else {
            return;
        };
        cx.show_system_notification(SystemNotification {
            tag: thread.to_string().into(),
            title: format!("{title} ({project})").into(),
            body: text.to_owned().into(),
            actions: vec![],
        });
        if why == Why::NeedsYou {
            self.notified.insert(thread);
        }
    }

    fn clear_answered(&mut self, cx: &mut Context<Self>) {
        let waits = |thread: &ThreadId| {
            self.index
                .threads
                .get(thread)
                .is_some_and(|t| t.summary.mark() == Mark::NeedsYou)
        };
        let (still, answered) = self.notified.iter().copied().partition(waits);
        self.notified = still;
        let answered: BTreeSet<ThreadId> = answered;
        for thread in answered {
            cx.dismiss_system_notification(&thread.to_string()).detach();
        }
    }

    /// Change something shared. It shows once the gateway has it, which is right away.
    pub fn change(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) {
        if let Some(asked) = self.link.as_ref().map(|link| link.change(ops)) {
            self.report(asked, cx);
        }
    }

    pub fn tell(&mut self, thread: ThreadId, command: ThreadCommand, cx: &mut Context<Self>) {
        if let Some(asked) = self
            .link
            .as_ref()
            .map(|link| link.tell_thread(thread, command))
        {
            self.report(asked, cx);
        }
    }

    /// Only what went wrong matters: the rest shows up in the index.
    pub fn report<T: Send + 'static>(&self, asked: Asked<T>, cx: &mut Context<Self>) {
        cx.spawn(async move |hub, cx| {
            if let Err(error) = asked.await {
                let _ = hub.update(cx, |_, cx| cx.emit(HubEvent::Problem(error.to_string())));
            }
        })
        .detach();
    }

    pub fn set_look(&mut self, choice: meh_client::prefs::Look, cx: &mut Context<Self>) {
        self.remember(cx, |prefs| prefs.look = choice);
        look::apply(choice, cx);
    }

    /// Change how much moves: your choice, or what the system asks for.
    pub fn set_motion(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Prefs)) {
        self.remember(cx, change);
        motion::apply(&self.prefs, cx);
    }

    pub fn device_name(&self, device: DeviceId) -> String {
        self.index
            .state
            .devices
            .get(&device)
            .map_or_else(|| "a removed device".into(), |d| d.name.clone())
    }

    /// The gateway's name. It's the one technical word people meet (P6).
    pub fn gateway_name(&self) -> String {
        let Some(paired) = self.link.as_ref().map(|link| link.paired()) else {
            return "your gateway".into();
        };
        // It may have been renamed since.
        let device = self.index.state.devices.get(&paired.gateway);
        device.map_or_else(|| paired.gateway_name.clone(), |device| device.name.clone())
    }
}
