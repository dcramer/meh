use crate::{
    app_state::{AppState, Status},
    shell::Shell,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{
    client_state::Problem,
    devices::{Asked, UpdateProving},
};
use meh_desktop::{
    bundled_builds::{self, BundledBuild},
    daemon_builds::DaemonBuilds,
    updater::{Newer, Prepared, Then, UpdateError, Updater, app_follows},
};
use meh_link::{
    api::Index,
    release::{Channel, LOOK, Version},
    shared::State,
};
use meh_proto::id::DeviceId;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

const DOWNLOAD: &str = "https://meh.tools";
const STARTS_WITHIN: Duration = Duration::from_mins(5);
const RESTS: Duration = Duration::from_hours(6);

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Round,
    Checked,
    Asked,
}

struct Unprepared {
    version: Version,
    why: String,
    at: Instant,
}

impl Unprepared {
    fn rests(&self, version: Version, now: Instant) -> bool {
        self.version == version && now.duration_since(self.at) < RESTS
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    BuiltFromSource,
    Looking,
    Newest,
    Out(Version),
    ByHand(Version, &'static str),
    Getting(Version),
    Ready(Version),
    Failed(String),
}

pub struct AppUpdates {
    updater: Option<Arc<Updater>>,
    pub standing: Standing,
    pub carried: Vec<BundledBuild>,
    pub trials: UpdateProving,
    asked: BTreeMap<DeviceId, (Asked, Task<()>)>,
    prepared: Option<(Prepared, Newer)>,
    unprepared: Option<Unprepared>,
    work: Option<Task<()>>,
}

impl AppUpdates {
    pub fn new(updater: Option<Updater>) -> Self {
        let standing = if updater.is_some() {
            Standing::Looking
        } else {
            Standing::BuiltFromSource
        };
        Self {
            updater: updater.map(Arc::new),
            standing,
            carried: vec![],
            trials: UpdateProving::default(),
            asked: BTreeMap::new(),
            prepared: None,
            unprepared: None,
            work: None,
        }
    }
}

impl AppUpdates {
    pub fn is_asked(&self, id: DeviceId) -> bool {
        self.asked.contains_key(&id)
    }

    pub fn follow(&mut self, index: &Index) {
        self.asked
            .retain(|id, (asked, _)| asked.goes_on(index, *id));
        self.trials.follow(index, Instant::now());
    }
}

impl AppState {
    pub fn asked_to_start(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        let Some(asked) = Asked::to_start(&self.index, id) else {
            return;
        };
        let gives_up = cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(STARTS_WITHIN).await;
            let _ = hub.update(cx, |hub, cx| hub.didnt_start(id, cx));
        });
        self.updates.asked.insert(id, (asked, gives_up));
        cx.notify();
    }

    pub fn didnt_start(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        self.updates.asked.remove(&id);
        cx.notify();
    }

    pub fn brings_to_join(&self) -> DaemonBuilds {
        let carried = self.updates.carried.clone();
        match self.link.clone() {
            Some(link) => {
                let gateway = self.index.workers.get(&link.paired().gateway);
                let runs = gateway.map(|info| info.update.release.clone());
                DaemonBuilds::to_join(link, runs, carried, &self.folder)
            }
            None => DaemonBuilds::for_a_gateway(carried),
        }
    }

    pub fn find_carried(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |hub, cx| {
            let carried = cx
                .background_executor()
                .spawn(async { bundled_builds::all() });
            let carried = carried.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.updates.carried = carried;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn keep_app_updated(&mut self, cx: &mut Context<Self>) {
        if self.updates.updater.is_none() {
            return;
        }
        cx.spawn(async move |hub, cx| {
            loop {
                let looked = hub.update(cx, |hub, cx| hub.look_for_update(Look::Round, cx));
                if looked.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    pub fn update_app(&mut self, cx: &mut Context<Self>) {
        self.look_for_update(Look::Asked, cx);
    }

    pub fn check_for_update(&mut self, cx: &mut Context<Self>) {
        self.look_for_update(Look::Checked, cx);
    }

    fn look_for_update(&mut self, look: Look, cx: &mut Context<Self>) {
        let Some(updater) = self.updates.updater.clone() else {
            return;
        };
        let is_being_looked_for = self.updates.work.is_some();
        let ready = match self.updates.standing {
            Standing::Getting(_) => return,
            Standing::Looking if look == Look::Round && is_being_looked_for => return,
            Standing::Ready(version) => Some(version),
            _ => None,
        };
        let channel = self.channel();
        if ready.is_none() && look != Look::Round {
            self.updates.standing = Standing::Looking;
            cx.notify();
        }
        let network = self.runtime();
        self.updates.work = Some(cx.spawn(async move |hub, cx| {
            let looking = updater.clone();
            let found = network
                .spawn(async move { looking.newer(channel).await })
                .await;
            let found = found.unwrap_or(Err(UpdateError::Stopped));
            if let Some(ready) = ready {
                let still_follows = hub.read_with(cx, |hub, _| hub.still_follows_whats_prepared());
                if is_still_right(ready, &found) && still_follows.unwrap_or(false) {
                    return;
                }
                let _ = hub.update(cx, |hub, _| hub.updates.prepared = None);
            }
            let automatic = hub.read_with(cx, |hub, _| !hub.prefs.no_updates);
            let gets_it = look == Look::Asked || automatic.unwrap_or(false);
            let rests = |version| {
                let why = hub.read_with(cx, |hub, _| {
                    let last = hub.updates.unprepared.as_ref();
                    let rests = last.filter(|it| it.rests(version, Instant::now()));
                    rests.map(|it| it.why.clone())
                });
                why.ok().flatten().filter(|_| look == Look::Round)
            };
            let standing = match &found {
                Err(error) => Standing::Failed(error.to_string()),
                Ok(None) => Standing::Newest,
                Ok(Some(Newer { version, .. })) => match updater.by_hand() {
                    Some(why) => Standing::ByHand(*version, why),
                    None if gets_it => match rests(*version) {
                        Some(why) => Standing::Failed(why),
                        None => Standing::Getting(*version),
                    },
                    None => Standing::Out(*version),
                },
            };
            let getting = match (&standing, found) {
                (Standing::Getting(_), Ok(newer)) => newer,
                _ => None,
            };
            let _ = hub.update(cx, |hub, cx| hub.update_stands(standing, cx));
            let Some(newer) = getting else {
                return;
            };
            let version = newer.version;
            let prepared = network.spawn(async move { updater.prepare(newer).await });
            let prepared = prepared.await.unwrap_or(Err(UpdateError::Stopped));
            let _ = hub.update(cx, |hub, cx| match prepared {
                Ok(prepared) => {
                    hub.updates.unprepared = None;
                    hub.updates.prepared = Some((prepared, newer));
                    hub.update_stands(Standing::Ready(version), cx);
                    if hub.channel() != channel {
                        hub.look_for_update(Look::Checked, cx);
                    }
                }
                Err(error) => {
                    let why = error.to_string();
                    hub.updates.unprepared = Some(Unprepared {
                        version,
                        why: why.clone(),
                        at: Instant::now(),
                    });
                    hub.update_stands(Standing::Failed(why), cx);
                }
            });
        }));
    }

    fn update_stands(&mut self, standing: Standing, cx: &mut Context<Self>) {
        if self.updates.standing == standing {
            return;
        }
        if let Standing::Failed(why) = &standing {
            tracing::warn!("exception.message" = why, "couldn't update the app");
        }
        self.updates.standing = standing;
        cx.notify();
    }

    pub fn follow_automatic_updates(&mut self, cx: &mut Context<Self>) {
        if self.is_mock() {
            return;
        }
        let State {
            no_updates: off,
            channel,
            ..
        } = self.index.state;
        let turned_on = self.prefs.no_updates && !off;
        let switched = channel.is_some() && self.prefs.channel != channel;
        self.remember(cx, |prefs| {
            prefs.no_updates = off;
            prefs.channel = channel.or(prefs.channel);
        });
        let gets_it = turned_on && matches!(self.updates.standing, Standing::Out(_));
        if gets_it || switched {
            self.look_for_update(Look::Checked, cx);
        }
    }

    pub fn channel(&self) -> Channel {
        self.prefs.channel.unwrap_or(Channel::built_for())
    }

    fn still_follows_whats_prepared(&self) -> bool {
        let prepared = self.updates.prepared.as_ref();
        prepared.is_some_and(|(_, newer)| {
            !newer.is_nightly || app_follows(self.channel()) == Channel::Nightly
        })
    }

    fn may_start(&self, newer: Newer) -> bool {
        let says = self.index.state.channel.map(app_follows);
        !newer.is_nightly || (self.status == Status::Online && says == Some(Channel::Nightly))
    }

    fn take_prepared(&mut self) -> Option<Prepared> {
        let (_, newer) = self.updates.prepared.as_ref()?;
        self.may_start(*newer)
            .then(|| self.updates.prepared.take())?
            .map(|(prepared, _)| prepared)
    }

    pub fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        let Some(prepared) = self.take_prepared() else {
            return;
        };
        let program = self
            .updates
            .updater
            .as_ref()
            .map(|it| it.program().to_owned());
        let opens_by_itself = prepared.opens_by_itself();
        self.save(cx);
        let swapped = cx.background_spawn(async move { prepared.swap_in(Then::OpenAgain) });
        cx.spawn(async move |hub, cx| {
            let swapped = swapped.await;
            let _ = hub.update(cx, |hub, cx| match swapped {
                Ok(()) if opens_by_itself => cx.quit(),
                Ok(()) => {
                    if let Some(program) = program.filter(|_| cfg!(target_os = "linux")) {
                        cx.set_restart_path(program);
                    }
                    cx.restart();
                }
                Err(error) => {
                    let (what, why) = ("Couldn't update meh", error.to_string());
                    hub.update_stands(Standing::Failed(format!("{what}: {why}")), cx);
                    hub.has_a_problem(Problem::once(what, why), cx);
                }
            });
        })
        .detach();
    }

    pub fn update_while_quitting(&mut self) {
        if self.is_mock() {
            return;
        }
        let Some(prepared) = self.take_prepared() else {
            return;
        };
        let swapping = std::thread::spawn(move || prepared.swap_in(Then::Quit));
        if let Ok(Err(error)) = swapping.join() {
            tracing::warn!("exception.message" = %error, "couldn't update the app");
        }
    }
}

fn is_still_right(ready: Version, found: &Result<Option<Newer>, UpdateError>) -> bool {
    let offered = found.as_ref().ok();
    offered.is_none_or(|offered| offered.is_some_and(|it| it.version == ready))
}

impl Standing {
    fn words(&self) -> String {
        match self {
            Self::BuiltFromSource => "You built this one, so updating it is on you.".into(),
            Self::Looking => "Checking for updates.".into(),
            Self::Newest => "This is the newest version.".into(),
            Self::Out(version) => format!("{} is out.", version.title()),
            Self::ByHand(version, why) => format!("{} is out. {why}.", version.title()),
            Self::Getting(version) => format!("Downloading {}.", version.name()),
            Self::Ready(version) => format!("{} is ready.", version.title()),
            Self::Failed(why) => sentence(&format!("couldn't update: {why}")),
        }
    }
}

impl Shell {
    pub fn app_update(&self, cx: &mut Context<Self>) -> (Option<String>, Option<Stateful<Div>>) {
        self.app_update_with("Restart to update", Weight::Plain, cx)
    }

    fn app_update_with(
        &self,
        restart: &'static str,
        weight: Weight,
        cx: &mut Context<Self>,
    ) -> (Option<String>, Option<Stateful<Div>>) {
        let standing = self.hub.read(cx).updates.standing.clone();
        let is_news = !matches!(
            standing,
            Standing::BuiltFromSource | Standing::Looking | Standing::Newest
        );
        let words = is_news.then(|| standing.words());
        let button = match standing {
            Standing::Ready(_) => Some(restart),
            Standing::Out(_) => Some("Update"),
            Standing::ByHand(..) => Some("Download it"),
            Standing::Failed(_) => Some("Try again"),
            _ => None,
        };
        let button = button.map(|name| {
            ui::button("app-update", name, weight, cx).on_click(cx.listener(
                move |shell, _, _, cx| match standing {
                    Standing::ByHand(..) => cx.open_url(DOWNLOAD),
                    Standing::Ready(_) => shell.hub.update(cx, AppState::restart_to_update),
                    _ => shell.hub.update(cx, AppState::update_app),
                },
            ))
        });
        (words, button)
    }

    pub fn render_app_update(&self, cx: &mut Context<Self>) -> AnyElement {
        let (_, button) = self.app_update_with("Update meh", Weight::Main, cx);
        let words = self.hub.read(cx).updates.standing.words();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .w_full()
            .child(div().min_w_0().child(words))
            .children(button)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Instant, LOOK, Newer, RESTS, Unprepared, UpdateError, Version, is_still_right};

    #[test]
    fn a_version_thats_withdrawn_isnt_started() {
        let ready = Version::new(0, 4, 2);
        let newer = |version| {
            Ok(Some(Newer {
                version,
                is_nightly: false,
            }))
        };
        assert!(is_still_right(ready, &newer(ready)));
        assert!(is_still_right(ready, &Err(UpdateError::Stopped)));
        assert!(!is_still_right(ready, &Ok(None)));
        assert!(!is_still_right(ready, &newer(Version::new(0, 4, 3))));
    }

    #[test]
    fn one_that_failed_isnt_downloaded_at_every_look() {
        let at = Instant::now();
        let version = Version::new(0, 4, 2);
        let failed = Unprepared {
            version,
            why: "couldn't unpack it".to_owned(),
            at,
        };
        assert!(failed.rests(version, at + LOOK));
        assert!(!failed.rests(version, at + RESTS));
        assert!(!failed.rests(Version::new(0, 4, 3), at + LOOK));
    }
}
